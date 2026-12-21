//! Server Linux (Debian 13 e derivate) con il supporto USB/IP del kernel.
//!
//! Requisiti: `apt install usbip`, moduli `usbip-host` (e `vhci-hcd` per il
//! lato client), demone `usbipd` attivo. L'installer/servizio LanUSB li
//! prepara; `lanusb doctor` li verifica.

use super::{run, BackendError, HostBackend, Result};
use crate::model::{UsbDeviceInfo, UsbInterface};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct LinuxHostBackend {
    sysfs_usb: PathBuf,
    usbip_exe: String,
    /// Ultimo ripristino di ogni dispositivo bloccato in errore.
    recovered: Mutex<HashMap<String, Instant>>,
}

/// `usbip_status`: il ripristino USB dopo un collegamento caduto non è
/// riuscito. Il kernel rifiuta ogni collegamento finché non si rifà
/// unbind + bind.
const STATUS_ERROR: &str = "3";
/// Tra un ripristino e l'altro dello stesso dispositivo.
const RECOVER_EVERY: Duration = Duration::from_secs(10);

impl Default for LinuxHostBackend {
    fn default() -> Self {
        Self::with_sysfs("/sys/bus/usb")
    }
}

impl LinuxHostBackend {
    /// Per i test: radice alternativa al posto di `/sys/bus/usb`.
    pub fn with_sysfs(root: impl Into<PathBuf>) -> Self {
        Self { sysfs_usb: root.into(), usbip_exe: "usbip".into(), recovered: Mutex::default() }
    }
}

impl HostBackend for LinuxHostBackend {
    fn name(&self) -> &'static str {
        "linux-usbip"
    }

    fn list(&self) -> Result<Vec<UsbDeviceInfo>> {
        let devices_dir = self.sysfs_usb.join("devices");
        let mut out = Vec::new();
        for entry in fs::read_dir(&devices_dir)? {
            let entry = entry?;
            let busid = entry.file_name().to_string_lossy().into_owned();
            if !is_device_busid(&busid) {
                continue;
            }
            let dir = entry.path();
            // Gli hub non si condividono.
            let device_class = read_hex_u8(&dir.join("bDeviceClass"));
            if device_class == Some(0x09) {
                continue;
            }
            let interfaces = interfaces(&dir, &busid);
            let interface_classes = interfaces.iter().map(|i| i.class).collect();
            let manufacturer = read_trim(&dir.join("manufacturer"));
            let product = read_trim(&dir.join("product"));
            let (vid, pid) = (read_hex_u16(&dir.join("idVendor")), read_hex_u16(&dir.join("idProduct")));
            // Senza stringhe di prodotto: il nome dall'elenco usb.ids.
            let ids = vid.zip(pid).and_then(|(v, p)| crate::usbids::display_name(v, p));
            let description = match (manufacturer.clone(), product.clone()) {
                (Some(m), Some(p)) => format!("{m} {p}"),
                (None, Some(p)) => ids.unwrap_or(p),
                (Some(m), None) => ids.unwrap_or(m),
                (None, None) => ids.unwrap_or_else(|| crate::tr!(format!("Dispositivo USB {busid}"), format!("USB device {busid}"))),
            };
            let driver = fs::read_link(dir.join("driver")).ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            let shared = driver.as_deref() == Some("usbip-host");
            let status = read_trim(&self.sysfs_usb.join("drivers/usbip-host").join(&busid).join("usbip_status"));
            // usbip_status: 1 = disponibile, 2 = in uso da remoto.
            let attached = shared && status.as_deref() == Some("2");
            out.push(UsbDeviceInfo {
                busid,
                vid,
                pid,
                serial: read_trim(&dir.join("serial")),
                description,
                device_class,
                interface_classes,
                os_class: None,
                shared,
                // Il kernel non espone l'indirizzo della postazione: basta
                // sapere che è collegato.
                attached_client: attached.then(|| "remoto".to_string()),
                interfaces,
                manufacturer,
                product,
            });
        }
        out.sort_by(|a, b| a.busid.cmp(&b.busid));
        Ok(out)
    }

    fn share(&self, busid: &str) -> Result<()> {
        run(&self.usbip_exe, &["bind", "-b", busid]).map(drop)
    }

    fn unshare(&self, busid: &str) -> Result<()> {
        run(&self.usbip_exe, &["unbind", "-b", busid]).map(drop)
    }

    fn keep_awake(&self, busid: &str) -> Result<bool> {
        keep_awake_at(&self.sysfs_usb.join("devices").join(busid))
    }

    fn recover(&self) -> Vec<(String, Result<()>)> {
        let Ok(rd) = fs::read_dir(self.sysfs_usb.join("drivers/usbip-host")) else { return vec![] };
        let stuck: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter(|e| read_trim(&e.path().join("usbip_status")).as_deref() == Some(STATUS_ERROR))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|b| is_device_busid(b))
            .collect();
        let mut last = self.recovered.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut out = Vec::new();
        for busid in stuck {
            if last.get(&busid).is_some_and(|t| t.elapsed() < RECOVER_EVERY) {
                continue;
            }
            last.insert(busid.clone(), Instant::now());
            let r = self.disconnect(&busid);
            out.push((busid, r));
        }
        out
    }

    fn disconnect(&self, busid: &str) -> Result<()> {
        // Ricollegare il driver chiude la connessione remota e lascia il
        // dispositivo di nuovo condiviso.
        self.unshare(busid)?;
        self.share(busid).map_err(|e| match e {
            BackendError::Failed { stderr, .. } => BackendError::Failed { cmd: format!("usbip bind -b {busid}"), code: None, stderr },
            other => other,
        })
    }
}

/// `power/control` = "on": il kernel non sospende più il dispositivo
/// (lo fa anche usbanywhere-ctl per i lavori lunghi di laser e stampanti).
pub fn keep_awake_at(dev_dir: &Path) -> Result<bool> {
    let p = dev_dir.join("power/control");
    if read_trim(&p).as_deref() == Some("on") {
        return Ok(false);
    }
    fs::write(&p, "on")?;
    Ok(true)
}

/// Cosa ha scritto il kernel sull'USB negli ultimi due minuti (server
/// USB/IP, reset, video): dice perché un collegamento è caduto. Vuoto se il
/// registro di sistema non si può leggere.
pub fn kernel_notes(busid: &str) -> Vec<String> {
    super::run_limited("journalctl", &["-k", "--since", "-2min", "--no-pager", "-o", "cat", "-n", "400"], 5).map(|o| usb_lines(&o, busid)).unwrap_or_default()
}

/// Le ultime righe che riguardano `busid` o i moduli USB/IP.
fn usb_lines(log: &str, busid: &str) -> Vec<String> {
    let mine = |l: &str| {
        l.contains("usbip")
            || l.match_indices(busid).any(|(i, _)| {
                let after = l[i + busid.len()..].chars().next();
                let before = l[..i].chars().next_back();
                !before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-') && !after.is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '-')
            })
    };
    let v: Vec<String> = log.lines().map(str::trim).filter(|l| mine(l)).map(|l| l.chars().take(200).collect()).collect();
    v[v.len().saturating_sub(12)..].to_vec()
}

/// Velocità del collegamento USB in Mbit/s (480 = USB 2, 5000 = USB 3).
pub fn usb_speed(busid: &str) -> Option<u32> {
    read_trim(&Path::new("/sys/bus/usb/devices").join(busid).join("speed"))?.parse().ok()
}

/// "1-4", "2-1.3" sì; "usb1", "1-4:1.0" no.
fn is_device_busid(name: &str) -> bool {
    let Some((bus, port)) = name.split_once('-') else { return false };
    !bus.is_empty() && bus.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() && port.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Interfacce "1-4:1.0", "1-4:1.1"... con classe, sottoclasse, protocollo
/// e driver del kernel (link `driver`).
fn interfaces(dir: &Path, busid: &str) -> Vec<UsbInterface> {
    let Ok(rd) = fs::read_dir(dir) else { return vec![] };
    let prefix = format!("{busid}:");
    let mut v: Vec<(String, UsbInterface)> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(&prefix))
        .filter_map(|e| {
            let p = e.path();
            let class = read_hex_u8(&p.join("bInterfaceClass"))?;
            let iface = UsbInterface {
                number: read_hex_u8(&p.join("bInterfaceNumber")).unwrap_or(0),
                class,
                subclass: read_hex_u8(&p.join("bInterfaceSubClass")).unwrap_or(0),
                protocol: read_hex_u8(&p.join("bInterfaceProtocol")).unwrap_or(0),
                driver: fs::read_link(p.join("driver")).ok().and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned())),
            };
            Some((e.file_name().to_string_lossy().into_owned(), iface))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, i)| i).collect()
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn read_hex_u16(p: &Path) -> Option<u16> {
    read_trim(p).and_then(|s| u16::from_str_radix(&s, 16).ok())
}

fn read_hex_u8(p: &Path) -> Option<u8> {
    read_trim(p).and_then(|s| u8::from_str_radix(&s, 16).ok())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn write(p: &Path, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    #[test]
    fn reads_sysfs_tree() {
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        let d = r.join("devices/1-4");
        write(&d.join("idVendor"), "04b8\n");
        write(&d.join("idProduct"), "012c\n");
        write(&d.join("manufacturer"), "EPSON\n");
        write(&d.join("product"), "Perfection V700\n");
        write(&d.join("bDeviceClass"), "ff\n");
        write(&d.join("1-4:1.0/bInterfaceClass"), "ff\n");
        let w = r.join("devices/2-1.3");
        write(&w.join("idVendor"), "046d\n");
        write(&w.join("idProduct"), "085e\n");
        write(&w.join("product"), "HD Webcam\n");
        write(&w.join("serial"), "ABC123\n");
        write(&w.join("bDeviceClass"), "ef\n");
        write(&w.join("2-1.3:1.0/bInterfaceClass"), "0e\n");
        write(&w.join("2-1.3:1.2/bInterfaceClass"), "01\n");
        let hub = r.join("devices/1-1");
        write(&hub.join("bDeviceClass"), "09\n");
        fs::create_dir_all(r.join("devices/usb1")).unwrap();
        // 2-1.3 è condiviso e in uso da remoto.
        fs::create_dir_all(r.join("drivers/usbip-host/2-1.3")).unwrap();
        write(&r.join("drivers/usbip-host/2-1.3/usbip_status"), "2\n");
        symlink(r.join("drivers/usbip-host"), w.join("driver")).unwrap();

        let devs = LinuxHostBackend::with_sysfs(r).list().unwrap();
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].busid, "1-4");
        assert_eq!(devs[0].description, "EPSON Perfection V700");
        assert_eq!(devs[0].interface_classes, vec![0xff]);
        assert!(!devs[0].shared);
        assert_eq!(devs[1].busid, "2-1.3");
        assert_eq!(devs[1].interface_classes, vec![0x0e, 0x01]);
        assert!(devs[1].shared);
        assert!(devs[1].attached_client.is_some());
        assert_eq!(devs[1].serial.as_deref(), Some("ABC123"));
    }

    #[test]
    fn keep_awake_writes_power_control() {
        let root = tempfile::tempdir().unwrap();
        let b = LinuxHostBackend::with_sysfs(root.path());
        let ctl = root.path().join("devices/1-2/power/control");
        write(&ctl, "auto\n");
        assert!(b.keep_awake("1-2").unwrap());
        assert_eq!(fs::read_to_string(&ctl).unwrap(), "on");
        assert!(!b.keep_awake("1-2").unwrap(), "già sveglio");
    }

    #[test]
    fn stuck_device_is_bound_again() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let r = root.path();
        write(&r.join("drivers/usbip-host/2-3/usbip_status"), "3\n");
        write(&r.join("drivers/usbip-host/1-4/usbip_status"), "1\n");
        write(&r.join("drivers/usbip-host/1-5/usbip_status"), "2\n");
        let (exe, log) = (r.join("usbip"), r.join("chiamate"));
        write(&exe, &format!("#!/bin/sh\necho \"$@\" >> {}\n", log.display()));
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let mut b = LinuxHostBackend::with_sysfs(r);
        b.usbip_exe = exe.to_string_lossy().into_owned();
        let done = b.recover();
        assert_eq!(done.len(), 1);
        assert!(done[0].0 == "2-3" && done[0].1.is_ok());
        assert_eq!(fs::read_to_string(&log).unwrap(), "unbind -b 2-3\nbind -b 2-3\n");
        // Subito dopo non si insiste.
        assert!(b.recover().is_empty());
    }

    #[test]
    fn kernel_lines_of_the_device() {
        let log = "usb 2-3: reset SuperSpeed USB device number 4\nusb 2-3.1: altro\nusb 12-3: altro\nusbip-host 2-3: stub up\nr8169 enp3s0: link up\nusbip_host: vendor syscall\nuvcvideo 2-3:1.1: Failed\n";
        assert_eq!(usb_lines(log, "2-3"), ["usb 2-3: reset SuperSpeed USB device number 4", "usbip-host 2-3: stub up", "usbip_host: vendor syscall", "uvcvideo 2-3:1.1: Failed"]);
    }

    #[test]
    fn busid_filter() {
        assert!(is_device_busid("1-4"));
        assert!(is_device_busid("2-1.3"));
        assert!(!is_device_busid("usb1"));
        assert!(!is_device_busid("1-4:1.0"));
    }
}
