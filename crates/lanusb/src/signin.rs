//! «Apri la finestra di LanUSB all'accesso»: scelta di ogni utente, spenta di
//! serie. L'agente riparte anche dopo un aggiornamento o un cambio di
//! impostazioni: la finestra si apre solo la prima volta di ogni accesso.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Saved {
    on: bool,
    /// L'accesso in cui la finestra si è già aperta (o la scelta è stata fatta).
    seen: String,
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("signin.json")
}

fn load() -> Saved {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save(s: &Saved) -> std::io::Result<()> {
    std::fs::create_dir_all(crate::gui::user_dir())?;
    lanusb_core::fsutil::write_atomic(&file(), &serde_json::to_vec(s)?)
}

/// Scelta attuale; `None` dove non si sa riconoscere un accesso nuovo.
pub fn chosen() -> Option<bool> {
    current().map(|_| load().on)
}

pub fn choose(on: bool) -> std::io::Result<()> {
    save(&Saved { on, seen: current().unwrap_or_default() })
}

/// L'agente è partito: è il momento di aprire la finestra?
pub fn due() -> bool {
    let Some(now) = current() else { return false };
    match next(load(), &now) {
        // Non si riesce a ricordarlo: meglio niente che una finestra a ogni
        // riavvio dell'agente.
        Some(s) => save(&s).is_ok(),
        None => false,
    }
}

fn next(s: Saved, now: &str) -> Option<Saved> {
    (s.on && s.seen != now).then(|| Saved { on: true, seen: now.into() })
}

/// Cosa distingue questo accesso dagli altri. Non l'ora di accensione: con
/// l'avvio rapido di Windows spegnere e riaccendere non la cambia.
#[cfg(windows)]
pub(crate) fn current() -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    // SAFETY: strutture della dimensione indicata; la maniglia si chiude sempre.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut st: TOKEN_STATISTICS = std::mem::zeroed();
        let mut len = 0;
        let ok = GetTokenInformation(token, TokenStatistics, &mut st as *mut _ as *mut _, std::mem::size_of::<TOKEN_STATISTICS>() as u32, &mut len) != 0;
        CloseHandle(token);
        ok.then(|| format!("{:x}-{:x}", st.AuthenticationId.HighPart, st.AuthenticationId.LowPart))
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn current() -> Option<String> {
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").ok()?;
    Some(boot.trim().to_string())
}

#[cfg(not(any(windows, target_os = "linux")))]
pub(crate) fn current() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_once_per_sign_in_and_only_if_chosen() {
        let s = |on, seen: &str| Saved { on, seen: seen.into() };
        assert_eq!(next(s(false, ""), "a"), None);
        assert_eq!(next(s(true, "a"), "a"), None, "agente riavviato: la finestra c'è già stata");
        assert_eq!(next(s(true, "a"), "b"), Some(s(true, "b")));
    }
}
