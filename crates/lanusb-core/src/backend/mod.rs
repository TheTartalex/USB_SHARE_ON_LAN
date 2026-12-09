//! Comandi USB/IP.
//!
//! * Server Windows: [`usbipd::UsbipdBackend`] (usbipd-win).
//! * Server Linux / Debian 13: [`linux::LinuxHostBackend`] (modulo kernel
//!   `usbip-host`, pacchetto Debian `usbip`).
//! * Client Windows (usbip-win2) e Linux: [`client::UsbipClient`], stessa
//!   riga di comando `usbip attach/port/detach`.
//! * [`mock::MockBackend`]: dispositivi finti per prove e sviluppo GUI.

pub mod client;
pub mod linux;
pub mod mock;
pub mod usbipd;

use crate::model::UsbDeviceInfo;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("comando `{cmd}` non trovato o non eseguibile: {source}")]
    Spawn { cmd: String, source: std::io::Error },
    #[error("comando `{cmd}` fallito (codice {code:?}): {stderr}")]
    Failed { cmd: String, code: Option<i32>, stderr: String },
    #[error("risposta non comprensibile da `{cmd}`: {detail}")]
    Parse { cmd: String, detail: String },
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("dispositivo {0} non trovato")]
    NotFound(String),
    /// Programma necessario assente: il messaggio dice già cosa fare.
    #[error("{0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, BackendError>;

/// Lato server: elenca i dispositivi e li esporta via USB/IP.
pub trait HostBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn list(&self) -> Result<Vec<UsbDeviceInfo>>;
    /// Rende il dispositivo collegabile da remoto. Finché nessuno si collega,
    /// resta utilizzabile sul server.
    fn share(&self, busid: &str) -> Result<()>;
    fn unshare(&self, busid: &str) -> Result<()>;
    /// Scollega la postazione remota collegata al dispositivo, se c'è.
    fn disconnect(&self, busid: &str) -> Result<()>;
}

/// Esegue un comando esterno e ne restituisce lo standard output.
pub(crate) fn run(program: &str, args: &[&str]) -> Result<String> {
    let cmd = format!("{program} {}", args.join(" "));
    let mut c = Command::new(program);
    c.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    let out = c.output().map_err(|source| BackendError::Spawn { cmd: cmd.clone(), source })?;
    if !out.status.success() {
        return Err(BackendError::Failed {
            cmd,
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
