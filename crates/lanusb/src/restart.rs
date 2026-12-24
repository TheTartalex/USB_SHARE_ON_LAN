//! **Riavvio di un dispositivo USB** (dalla 0.4.4): come staccare e
//! riattaccare il cavo, ma da qualunque PC. Per stampanti, scanner e webcam
//! che si sono incantati e che un ricollegamento rimette in piedi.
//!
//! * Linux: si spegne la porta dell'hub, se l'hub lo sa fare; altrimenti si
//!   toglie e si ridà il permesso al dispositivo: il kernel lo dimentica e
//!   lo riconosce da capo.
//! * Windows: disattiva e riattiva dal gestore dei dispositivi. La
//!   disattivazione vale solo fino al riavvio: anche se andasse storto a
//!   metà, il dispositivo non resta spento per sempre.

use crate::storage::Ident;
use lanusb_core::tr;

/// Quanto resta «staccato».
#[cfg(any(target_os = "linux", windows))]
const OFF: std::time::Duration = std::time::Duration::from_millis(1500);

/// Riavvia il dispositivo di questo PC. Dice come ci è riuscito.
pub fn restart(id: &Ident) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    {
        linux(std::path::Path::new("/sys/bus/usb/devices"), id.busid.as_deref().unwrap_or_default(), OFF)
    }
    #[cfg(windows)]
    {
        win::restart(id)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = id;
        Err(tr!("su questo sistema non si può: stacca e riattacca il cavo", "not possible on this system: unplug the cable and plug it back in").into())
    }
}

#[cfg(target_os = "linux")]
fn linux(base: &std::path::Path, busid: &str, off: std::time::Duration) -> Result<String, String> {
    // «1-4», «2-1.3»: mai «usb1» (tutto il bus) né un percorso.
    let ok = busid.split_once('-').is_some_and(|(b, p)| !b.is_empty() && !p.is_empty() && b.bytes().all(|c| c.is_ascii_digit()) && p.bytes().all(|c| c.is_ascii_digit() || c == b'.'));
    let dev = base.join(busid);
    if !ok || !dev.exists() {
        return Err(tr!("dispositivo non trovato: è collegato al server?", "device not found: is it plugged into the server?").into());
    }
    // Il collegamento alla porta sparisce con il dispositivo: si segue prima.
    if let Ok(port) = std::fs::canonicalize(dev.join("port")) {
        let sw = port.join("disable");
        if std::fs::read_to_string(&sw).is_ok_and(|v| v.trim() == "0") && std::fs::write(&sw, "1").is_ok() {
            std::thread::sleep(off);
            for n in 0..5 {
                if std::fs::write(&sw, "0").is_ok() {
                    return Ok(tr!("porta spenta e riaccesa", "port turned off and on again").into());
                }
                std::thread::sleep(off * (n + 1) / 3);
            }
            return Err(tr!("la porta non si è riaccesa: stacca e riattacca il cavo", "the port did not turn back on: unplug the cable and plug it back in").into());
        }
    }
    let auth = dev.join("authorized");
    std::fs::write(&auth, "0").map_err(|e| tr!(format!("il server non ha il permesso di riavviarlo ({e}): va eseguito come servizio di sistema"), format!("the server is not allowed to restart it ({e}): it must run as a system service")))?;
    std::thread::sleep(off);
    std::fs::write(&auth, "1").map_err(|e| tr!(format!("spento ma non riacceso ({e}): stacca e riattacca il cavo"), format!("turned off but not back on ({e}): unplug the cable and plug it back in")))?;
    Ok(tr!("dispositivo riconosciuto da capo", "device detected afresh").into())
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_Disable_DevNode, CM_Enable_DevNode, CM_Locate_DevNodeW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS};

    /// Senza finestre: se serve il riavvio di Windows lo dice con un errore.
    const UI_NOT_OK: u32 = 4;

    pub fn restart(id: &Ident) -> Result<String, String> {
        let all = crate::storage::instances(id);
        let instance = match all.as_slice() {
            [one] => one,
            [] => return Err(tr!("dispositivo non trovato: è collegato al server?", "device not found: is it plugged into the server?").into()),
            _ => return Err(tr!("ci sono più dispositivi uguali e senza numero di serie: non si sa quale riavviare", "there are several identical devices without a serial number: cannot tell which one to restart").into()),
        };
        let w: Vec<u16> = instance.encode_utf16().chain([0]).collect();
        let mut dn = 0u32;
        // SAFETY: stringa terminata da zero, `dn` di chi chiama.
        if unsafe { CM_Locate_DevNodeW(&mut dn, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
            return Err(tr!("dispositivo non trovato", "device not found").into());
        }
        // SAFETY: `dn` valido appena ottenuto; niente CM_DISABLE_PERSIST.
        let r = unsafe { CM_Disable_DevNode(dn, UI_NOT_OK) };
        if r != CR_SUCCESS {
            return Err(tr!(format!("Windows non lo lascia riavviare (codice {r}): un programma lo sta usando, o LanUSB non gira come servizio"), format!("Windows does not allow restarting it (code {r}): a program is using it, or LanUSB does not run as a service")));
        }
        std::thread::sleep(OFF);
        for n in 1..=5 {
            // SAFETY: come sopra.
            if unsafe { CM_Enable_DevNode(dn, 0) } == CR_SUCCESS {
                return Ok(tr!("dispositivo spento e riacceso", "device turned off and on again").into());
            }
            std::thread::sleep(OFF * n / 2);
        }
        Err(tr!("spento ma non riacceso: stacca e riattacca il cavo", "turned off but not back on: unplug the cable and plug it back in").into())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn port_first_then_authorization() {
        let d = tempfile::tempdir().unwrap();
        let (base, now) = (d.path(), std::time::Duration::from_millis(1));
        let dev = base.join("1-4");
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join("authorized"), "1").unwrap();
        assert!(linux(base, "1-4", now).is_ok());
        assert_eq!(std::fs::read_to_string(dev.join("authorized")).unwrap(), "1");
        // Hub che sa spegnere la porta: il permesso non si tocca.
        let port = base.join("usb1-port4");
        std::fs::create_dir_all(&port).unwrap();
        std::fs::write(port.join("disable"), "0\n").unwrap();
        std::os::unix::fs::symlink(&port, dev.join("port")).unwrap();
        std::fs::write(dev.join("authorized"), "prima").unwrap();
        assert!(linux(base, "1-4", now).is_ok());
        assert_eq!(std::fs::read_to_string(port.join("disable")).unwrap(), "0");
        assert_eq!(std::fs::read_to_string(dev.join("authorized")).unwrap(), "prima");
        for bad in ["", "usb1", "1-", "../1-4", "1-4/..", "9-9"] {
            assert!(linux(base, bad, now).is_err(), "{bad}");
        }
    }
}
