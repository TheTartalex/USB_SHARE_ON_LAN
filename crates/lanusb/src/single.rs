//! Una sola copia per utente di un processo (l'agente con l'icona e le
//! notifiche): mutex con nome su Windows, file bloccato altrove.

/// Tenuta finché il processo vive.
pub struct Instance {
    #[cfg(windows)]
    handle: isize,
    #[cfg(unix)]
    _file: std::fs::File,
}

#[cfg(windows)]
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: maniglia del mutex creata in `acquire`.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.handle as _);
        }
    }
}

/// La prende se nessun altro processo dell'utente la tiene.
pub fn acquire(name: &str) -> Option<Instance> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let w: Vec<u16> = format!("Local\\LanUSB-{name}").encode_utf16().chain([0]).collect();
        // SAFETY: nome terminato da zero; la maniglia si chiude in Drop.
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, w.as_ptr());
            if h.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return None;
            }
            Some(Instance { handle: h as isize })
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let dir = crate::gui::user_dir();
        let _ = std::fs::create_dir_all(&dir);
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join(format!("{name}.lock"))).ok()?;
        // SAFETY: descrittore valido del file appena aperto.
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        (r == 0).then_some(Instance { _file: f })
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = name;
        None
    }
}

/// C'è già un processo che la tiene?
pub fn running(name: &str) -> bool {
    acquire(name).is_none()
}

#[cfg(test)]
mod tests {
    #[test]
    fn second_copy_is_refused() {
        let name = format!("prova-{}", std::process::id());
        let a = super::acquire(&name).expect("prima copia");
        assert!(super::running(&name));
        drop(a);
        assert!(!super::running(&name));
    }
}
