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
    /// Reti VPN da cui accettare i collegamenti oltre a rete locale e
    /// Tailscale (WireGuard e simili), es. "10.8.0.0/24".
    pub vpn_networks: Vec<String>,
    /// Cosa parte da solo all'accensione e all'accesso (None = quello che
    /// il ruolo prevede).
    pub autostart: Option<AutoStart>,
}

/// Avvio automatico: della postazione (all'accesso dell'utente: icone,
/// avvisi), del principale (all'accensione: condivisione dei dispositivi),
/// di entrambi o di nessuno.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoStart {
    None,
    Client,
    Server,
    Both,
}

impl AutoStart {
    pub fn client(self) -> bool {
        matches!(self, AutoStart::Client | AutoStart::Both)
    }
    pub fn server(self) -> bool {
        matches!(self, AutoStart::Server | AutoStart::Both)
    }
    pub fn from_flags(client: bool, server: bool) -> Self {
        match (client, server) {
            (true, true) => AutoStart::Both,
            (true, false) => AutoStart::Client,
            (false, true) => AutoStart::Server,
            (false, false) => AutoStart::None,
        }
    }
}

/// Ruolo che serve per avviare `a` su un PC installato con `role`: si allarga
/// (il server diventa anche client, e viceversa), non si restringe mai.
pub fn widened(role: &Role, a: AutoStart) -> Role {
    match (role.client() || a.client(), role.server() || a.server()) {
        (true, true) => Role::Both,
        (false, true) => Role::Server,
        _ => Role::Client,
    }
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
    /// Avvio automatico scelto (o quello del ruolo).
    pub fn autostart(&self) -> AutoStart {
        self.autostart.unwrap_or_else(|| {
            let r = self.role.clone();
            AutoStart::from_flags(r.as_ref().is_some_and(Role::client), r.as_ref().is_some_and(Role::server))
        })
    }

    /// Il principale parte da solo.
    pub fn starts_server(&self) -> bool {
        self.role.as_ref().is_some_and(Role::server) && self.autostart().server()
    }

    /// La postazione parte da sola all'accesso.
    pub fn starts_client(&self) -> bool {
        self.role.as_ref().is_some_and(Role::client) && self.autostart().client()
    }

    pub fn load() -> Self {
        std::fs::read(config_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        lanusb_core::fsutil::write_atomic(&config_path(), &serde_json::to_vec_pretty(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choosing_the_other_side_widens_the_role() {
        assert_eq!(widened(&Role::Server, AutoStart::Both), Role::Both);
        assert_eq!(widened(&Role::Client, AutoStart::Server), Role::Both);
        assert_eq!(widened(&Role::Server, AutoStart::Server), Role::Server);
        assert_eq!(widened(&Role::Client, AutoStart::None), Role::Client);
        assert_eq!(widened(&Role::Both, AutoStart::Client), Role::Both, "non si toglie mai niente");
    }

    #[test]
    fn autostart_follows_role_unless_chosen() {
        let mut c = InstallConfig { role: Some(Role::Both), ..Default::default() };
        assert!(c.starts_server() && c.starts_client());
        c.autostart = Some(AutoStart::Client);
        assert!(!c.starts_server() && c.starts_client());
        c.role = Some(Role::Server);
        assert!(!c.starts_client(), "senza ruolo client non c'è niente da avviare");
        c.autostart = Some(AutoStart::None);
        assert!(!c.starts_server());
        let old: InstallConfig = serde_json::from_str(r#"{"role":"client","servers":[],"keep_awake":false}"#).unwrap();
        assert_eq!(old.autostart(), AutoStart::Client);
        let s = serde_json::to_string(&InstallConfig { autostart: Some(AutoStart::Both), ..Default::default() }).unwrap();
        assert!(s.contains(r#""autostart":"both""#), "{s}");
    }
}
