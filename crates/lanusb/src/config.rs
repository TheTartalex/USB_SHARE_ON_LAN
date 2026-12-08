//! Configurazione dell'installazione (ruolo del PC e principali da
//! seguire), scritta dall'installer e letta da servizio e agente.

use lanusb_core::system_changes::Role;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstallConfig {
    /// Principale, postazione o entrambi (None = non installato: riga di comando).
    pub role: Option<Role>,
    /// Principali a cui questa postazione è collegata.
    pub servers: Vec<String>,
    /// Principale: niente sospensione quando è collegato alla corrente.
    pub keep_awake: bool,
}

/// Cartella dei dati di sistema (impostazioni dei dispositivi, registro
/// delle modifiche, aggiornamenti scaricati).
pub fn data_dir() -> PathBuf {
    if cfg!(windows) {
        let base = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
        return base.join("LanUSB");
    }
    if cfg!(target_os = "macos") {
        return PathBuf::from("/Library/Application Support/LanUSB");
    }
    let system = PathBuf::from("/var/lib/lanusb");
    if std::fs::create_dir_all(&system).is_ok() {
        return system;
    }
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/lanusb")).unwrap_or_else(|| PathBuf::from("lanusb-data"))
}

/// File di configurazione (leggibile da tutti gli utenti, scrivibile solo
/// dagli amministratori).
pub fn config_path() -> PathBuf {
    if cfg!(windows) || cfg!(target_os = "macos") {
        data_dir().join("config.json")
    } else {
        PathBuf::from("/etc/lanusb/config.json")
    }
}

impl InstallConfig {
    pub fn load() -> Self {
        std::fs::read(config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = config_path();
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, serde_json::to_vec_pretty(self)?)
    }
}
