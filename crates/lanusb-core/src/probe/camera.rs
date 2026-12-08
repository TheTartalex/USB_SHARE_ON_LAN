//! Webcam in uso (Windows 10/11).
//!
//! Windows registra l'uso della fotocamera per ogni programma in
//! `...\CapabilityAccessManager\ConsentStore\webcam`: un programma con
//! `LastUsedTimeStop = 0` e `LastUsedTimeStart > 0` la sta usando adesso.
//! Si leggono tutti gli utenti (`HKEY_USERS`), così funziona anche dal
//! servizio che gira come SYSTEM.
//!
//! Nota: il dato dice che *una* webcam è in uso, non quale. Per un
//! dispositivo webcam collegato in USB dedicata è comunque l'indizio giusto.

use super::{ActivityProbe, ProbeSample};

#[derive(Default)]
pub struct CameraInUseProbe;

impl ActivityProbe for CameraInUseProbe {
    fn sample(&mut self) -> ProbeSample {
        if camera_in_use() {
            ProbeSample { busy: Some("video attivo".into()), active: true }
        } else {
            ProbeSample::default()
        }
    }
}

#[cfg(windows)]
fn camera_in_use() -> bool {
    use winreg::enums::HKEY_USERS;
    use winreg::RegKey;

    const PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\webcam";

    fn key_in_use(k: &RegKey) -> bool {
        let start: u64 = k.get_value("LastUsedTimeStart").unwrap_or(0);
        let stop: u64 = k.get_value("LastUsedTimeStop").unwrap_or(1);
        start > 0 && stop == 0
    }

    fn scan(root: &RegKey) -> bool {
        root.enum_keys().flatten().any(|name| {
            let Ok(sub) = root.open_subkey(&name) else { return false };
            if name.eq_ignore_ascii_case("NonPackaged") {
                scan(&sub)
            } else {
                key_in_use(&sub)
            }
        })
    }

    let users = RegKey::predef(HKEY_USERS);
    users.enum_keys().flatten().any(|sid| users.open_subkey(format!(r"{sid}\{PATH}")).map(|k| scan(&k)).unwrap_or(false))
}

#[cfg(not(windows))]
fn camera_in_use() -> bool {
    // Linux: una webcam è in uso se qualche processo ha aperto /dev/videoN.
    let Ok(procs) = std::fs::read_dir("/proc") else { return false };
    procs.flatten().any(|p| {
        std::fs::read_dir(p.path().join("fd"))
            .map(|fds| fds.flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|t| t.to_string_lossy().starts_with("/dev/video"))))
            .unwrap_or(false)
    })
}
