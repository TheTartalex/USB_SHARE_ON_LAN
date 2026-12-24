//! Stampanti 3D, laser e CNC: dopo il collegamento la scheda compare come
//! porta seriale (COM5 su Windows, /dev/ttyUSB0 su Linux). La si cerca e
//! la si mostra, così si sa subito quale scegliere in LightBurn,
//! PrusaSlicer, OctoPrint o Cura.

use std::time::Duration;

/// Porte seriali di questo PC che appartengono al dispositivo `vid:pid`
/// (Windows: «COM5»; Linux: «/dev/ttyUSB0 (/dev/serial/by-id/...)»).
/// Aspetta fino a `wait` che Windows o il kernel le creino.
pub fn find_ports(vid: u16, pid: u16, wait: Duration) -> Vec<String> {
    let until = std::time::Instant::now() + wait;
    loop {
        let found = ports_now(vid, pid);
        if !found.is_empty() || std::time::Instant::now() >= until {
            return found;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}

/// Porte del dispositivo collegato a questo PC (il server), senza i nomi
/// alternativi. Su Linux solo quelle della sua presa; su Windows, con più
/// schede uguali, sono tutte e si sceglie.
pub fn ports_here(vid: u16, pid: u16, busid: &str) -> Vec<String> {
    #[cfg(target_os = "linux")]
    let v = ports_at(std::path::Path::new("/sys/class/tty"), std::path::Path::new("/dev/serial/by-id"), vid, pid, Some(busid));
    #[cfg(not(target_os = "linux"))]
    let v = {
        let _ = busid;
        ports_now(vid, pid)
    };
    v.into_iter().map(|p| p.split(" (").next().unwrap_or_default().to_string()).collect()
}

#[cfg(windows)]
fn ports_now(vid: u16, pid: u16) -> Vec<String> {
    use std::os::windows::process::CommandExt;
    // FTDI usa «FTDIBUS\VID_0403+PID_6001», gli altri «USB\VID_1A86&PID_7523».
    let script = format!(
        "{}Get-CimInstance Win32_PnPEntity -Filter \"PNPClass='Ports'\" | Where-Object {{ $_.PNPDeviceID -match 'VID_{vid:04X}[&+]PID_{pid:04X}' }} | ForEach-Object {{ $_.Name }}",
        "try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch {}; "
    );
    let Ok(out) = std::process::Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(0x0800_0000).output() else {
        return Vec::new();
    };
    lanusb_core::text::decode(&out.stdout).lines().filter_map(com_name).collect()
}

/// «USB-SERIAL CH340 (COM5)» → «COM5».
#[cfg_attr(not(windows), allow(dead_code))]
fn com_name(line: &str) -> Option<String> {
    let start = line.rfind("(COM")? + 1;
    let end = start + line[start..].find(')')?;
    Some(line[start..end].to_string())
}

#[cfg(target_os = "linux")]
fn ports_now(vid: u16, pid: u16) -> Vec<String> {
    ports_in(std::path::Path::new("/sys/class/tty"), std::path::Path::new("/dev/serial/by-id"), vid, pid)
}

/// `/sys/class/tty/<tty>/device` porta all'interfaccia USB; il dispositivo
/// (con `idVendor`/`idProduct`) è una delle cartelle sopra.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn ports_in(class_tty: &std::path::Path, by_id: &std::path::Path, vid: u16, pid: u16) -> Vec<String> {
    ports_at(class_tty, by_id, vid, pid, None)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn ports_at(class_tty: &std::path::Path, by_id: &std::path::Path, vid: u16, pid: u16, busid: Option<&str>) -> Vec<String> {
    let read_hex = |p: std::path::PathBuf| std::fs::read_to_string(p).ok().and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(class_tty) else { return out };
    let aliases: Vec<(std::path::PathBuf, std::path::PathBuf)> = std::fs::read_dir(by_id)
        .map(|r| r.filter_map(|e| e.ok()).filter_map(|e| Some((e.path(), std::fs::canonicalize(e.path()).ok()?))).collect())
        .unwrap_or_default();
    let mut names: Vec<String> = rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for name in names {
        let Ok(dev) = std::fs::canonicalize(class_tty.join(&name).join("device")) else { continue };
        let usb = dev.ancestors().find(|d| d.join("idVendor").is_file());
        let Some(usb) = usb else { continue };
        if read_hex(usb.join("idVendor")) != Some(vid) || read_hex(usb.join("idProduct")) != Some(pid) {
            continue;
        }
        if busid.is_some_and(|b| usb.file_name().is_none_or(|n| n != b)) {
            continue;
        }
        let node = std::path::Path::new("/dev").join(&name);
        let alias = aliases.iter().find(|(_, target)| target.file_name() == node.file_name()).map(|(a, _)| a.display().to_string());
        out.push(match alias {
            Some(a) => format!("{} ({a})", node.display()),
            None => node.display().to_string(),
        });
    }
    out
}

#[cfg(not(any(windows, target_os = "linux")))]
fn ports_now(_vid: u16, _pid: u16) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_from_name() {
        assert_eq!(com_name("USB-SERIAL CH340 (COM5)").as_deref(), Some("COM5"));
        assert_eq!(com_name("Dispositivo seriale USB (COM12)").as_deref(), Some("COM12"));
        assert_eq!(com_name("Porta di comunicazione"), None);
    }

    #[cfg(unix)]
    #[test]
    fn tty_of_device() {
        use std::os::unix::fs::symlink;
        let t = tempfile::tempdir().unwrap();
        let usb = t.path().join("devices/vhci_hcd.0/usb3/3-1");
        let iface = usb.join("3-1:1.0");
        std::fs::create_dir_all(iface.join("ttyUSB0")).unwrap();
        std::fs::write(usb.join("idVendor"), "1a86\n").unwrap();
        std::fs::write(usb.join("idProduct"), "7523\n").unwrap();
        let class = t.path().join("class/tty");
        std::fs::create_dir_all(class.join("ttyUSB0")).unwrap();
        std::fs::create_dir_all(class.join("ttyS0")).unwrap();
        symlink(iface.join("ttyUSB0"), class.join("ttyUSB0/device")).unwrap();
        let by_id = t.path().join("by-id");
        std::fs::create_dir_all(&by_id).unwrap();
        // Il collegamento by-id punta a /dev/ttyUSB0: qui basta il nome.
        let fake_dev = t.path().join("dev");
        std::fs::create_dir_all(&fake_dev).unwrap();
        std::fs::write(fake_dev.join("ttyUSB0"), "").unwrap();
        symlink(fake_dev.join("ttyUSB0"), by_id.join("usb-1a86_USB_Serial-if00-port0")).unwrap();
        let found = ports_in(&class, &by_id, 0x1a86, 0x7523);
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("/dev/ttyUSB0 ("), "{found:?}");
        assert!(found[0].contains("usb-1a86_USB_Serial-if00-port0"));
        assert!(ports_in(&class, &by_id, 0x0403, 0x6001).is_empty());
        assert_eq!(ports_at(&class, &by_id, 0x1a86, 0x7523, Some("3-1")).len(), 1);
        assert!(ports_at(&class, &by_id, 0x1a86, 0x7523, Some("1-1")).is_empty(), "un'altra scheda uguale");
    }
}
