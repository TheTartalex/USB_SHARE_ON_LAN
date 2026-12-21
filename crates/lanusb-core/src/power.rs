//! **Risparmio energetico** sul principale: finché c'è almeno un
//! dispositivo condiviso il PC non va in sospensione, e i dispositivi USB
//! condivisi non vengono spenti per risparmiare energia.
//!
//! Sono blocchi **temporanei**, tenuti dal servizio LanUSB: se il servizio
//! si ferma (o nessun dispositivo è più condiviso) il sistema torna da solo
//! al comportamento normale, senza lasciare impostazioni cambiate.
//!
//! * Windows: `SetThreadExecutionState` (il PC resta acceso, lo schermo
//!   può spegnersi). Le impostazioni permanenti (sospensione selettiva USB,
//!   "consenti di spegnere il dispositivo" su hub USB e schede di rete)
//!   le cambia l'installazione, annotandole: vedi `system_changes`.
//! * Debian: `systemd-inhibit` (sospensione e inattività) e
//!   `power/control = on` sui dispositivi USB condivisi (valore di prima
//!   rimesso quando non sono più condivisi).
//! * macOS: `caffeinate`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Blocco della sospensione, attivo finché esiste.
pub struct KeepAwake {
    #[cfg(not(windows))]
    child: Option<std::process::Child>,
    #[cfg(windows)]
    thread: Option<(std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>)>,
}

impl KeepAwake {
    pub fn acquire(reason: &str) -> std::io::Result<Self> {
        #[cfg(windows)]
        {
            let _ = reason;
            // Lo stato vale per il thread che lo chiede: un thread dedicato
            // lo tiene finché non lo si rilascia.
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let h = std::thread::spawn(move || {
                use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_AWAYMODE_REQUIRED, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_AWAYMODE_REQUIRED) };
                let _ = rx.recv();
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            });
            Ok(Self { thread: Some((tx, h)) })
        }
        #[cfg(target_os = "macos")]
        {
            let _ = reason;
            let child = std::process::Command::new("caffeinate").args(["-s", "-i", "-w", &std::process::id().to_string()]).spawn()?;
            Ok(Self { child: Some(child) })
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let child = std::process::Command::new("systemd-inhibit")
                .args(["--what=sleep:idle", "--who=LanUSB", &format!("--why={reason}"), "--mode=block", "sleep", "infinity"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()?;
            Ok(Self { child: Some(child) })
        }
    }
}

impl Drop for KeepAwake {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some((tx, h)) = self.thread.take() {
            let _ = tx.send(());
            let _ = h.join();
        }
        #[cfg(not(windows))]
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Tiene acceso il PC finché `needed` è vero (chiamato a ogni giro del
/// servizio).
#[derive(Default)]
pub struct SleepGuard {
    held: Option<KeepAwake>,
}

impl SleepGuard {
    pub fn update(&mut self, needed: bool) {
        match (needed, self.held.is_some()) {
            (true, false) => match KeepAwake::acquire("dispositivi USB condivisi in rete") {
                Ok(k) => {
                    tracing::info!("dispositivi condivisi: sospensione del PC bloccata");
                    self.held = Some(k);
                }
                Err(e) => tracing::warn!("non riesco a bloccare la sospensione: {e}"),
            },
            (false, true) => {
                self.held = None;
                tracing::info!("nessun dispositivo condiviso: sospensione di nuovo permessa");
            }
            _ => {}
        }
    }

    pub fn active(&self) -> bool {
        self.held.is_some()
    }
}

/// Debian: tiene accesi (niente sospensione automatica USB) i dispositivi
/// condivisi, e rimette il valore di prima quando smettono di esserlo.
pub struct UsbAutosuspend {
    sysfs: PathBuf,
    /// busid → valore di `power/control` prima di LanUSB.
    saved: HashMap<String, String>,
}

impl Default for UsbAutosuspend {
    fn default() -> Self {
        Self::with_root(Path::new("/sys/bus/usb/devices"))
    }
}

impl UsbAutosuspend {
    pub fn with_root(sysfs: &Path) -> Self {
        Self { sysfs: sysfs.to_path_buf(), saved: HashMap::new() }
    }

    /// Allinea allo stato attuale: `shared` = busid condivisi adesso.
    pub fn update(&mut self, shared: &[String]) {
        if !cfg!(target_os = "linux") && self.sysfs == Path::new("/sys/bus/usb/devices") {
            return;
        }
        for busid in shared {
            // Si ricontrolla ogni volta: un dispositivo che si reimposta o si
            // ricollega alla stessa porta riparte con la sospensione accesa.
            let ctl = self.sysfs.join(busid).join("power/control");
            if let Ok(prev) = std::fs::read_to_string(&ctl) {
                let prev = prev.trim().to_string();
                if prev != "on" && std::fs::write(&ctl, "on").is_err() {
                    continue;
                }
                self.saved.entry(busid.clone()).or_insert(prev);
            }
        }
        let gone: Vec<String> = self.saved.keys().filter(|b| !shared.contains(b)).cloned().collect();
        for busid in gone {
            if let Some(prev) = self.saved.remove(&busid) {
                let _ = std::fs::write(self.sysfs.join(&busid).join("power/control"), prev);
            }
        }
    }

    /// Rimette tutto com'era (arresto del servizio).
    pub fn restore_all(&mut self) {
        self.update(&[]);
    }
}

impl Drop for UsbAutosuspend {
    fn drop(&mut self) {
        self.restore_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_autosuspend_is_restored() {
        let root = tempfile::tempdir().unwrap();
        for (b, v) in [("1-2", "auto\n"), ("1-3", "on\n")] {
            std::fs::create_dir_all(root.path().join(b).join("power")).unwrap();
            std::fs::write(root.path().join(b).join("power/control"), v).unwrap();
        }
        let read = |b: &str| std::fs::read_to_string(root.path().join(b).join("power/control")).unwrap();
        let mut u = UsbAutosuspend::with_root(root.path());
        u.update(&["1-2".into(), "1-3".into(), "9-9".into()]);
        assert_eq!(read("1-2"), "on");
        assert_eq!(read("1-3"), "on\n", "già acceso: non toccato");
        // Reimpostato dal kernel: si rimette «on», il valore di prima resta.
        std::fs::write(root.path().join("1-2/power/control"), "auto\n").unwrap();
        u.update(&["1-2".into(), "1-3".into()]);
        assert_eq!(read("1-2"), "on");
        u.update(&["1-3".into()]);
        assert_eq!(read("1-2"), "auto", "valore di prima");
        u.update(&["1-2".into()]);
        drop(u);
        assert_eq!(read("1-2"), "auto");
    }

    #[test]
    fn sleep_guard_toggles() {
        let mut g = SleepGuard::default();
        g.update(false);
        assert!(!g.active());
        // Su sistemi senza systemd-inhibit/caffeinate l'acquisizione può
        // fallire: in quel caso resta inattivo, senza errori.
        g.update(true);
        g.update(false);
        assert!(!g.active());
    }
}
