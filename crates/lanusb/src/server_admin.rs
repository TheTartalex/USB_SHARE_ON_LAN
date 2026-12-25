//! Impostazioni del server (pagina «Server» della GUI sul server): porte,
//! servizi offerti, proxy, log e backup/ripristino dei dati.
//!
//! Stanno in `server-settings.json` nella cartella dei dati; quelle di rete
//! valgono dal prossimo avvio del servizio.

use lanusb_core::system_changes::NetPorts;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "server-settings.json";

/// Da dove si accettano i collegamenti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listen {
    /// Qualsiasi rete (anche fuori dalla rete locale).
    All,
    /// Rete locale, Tailscale e VPN indicate (filtro del firewall).
    #[default]
    Lan,
    /// Solo questo PC (prove).
    Local,
}

/// Proxy per uscire su internet (aggiornamenti).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Upstream {
    #[default]
    System,
    None,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBackup {
    #[default]
    Off,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ports {
    pub control: u16,
    pub tunnel: u16,
    pub internet: u16,
    pub discovery: u16,
    /// Pagina per telefoni e tablet in HTTPS (dalla 0.4).
    pub portal: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Self { control: lanusb_core::CONTROL_PORT, tunnel: lanusb_core::TUNNEL_PORT, internet: lanusb_core::INTERNET_PORT, discovery: lanusb_core::DISCOVERY_PORT, portal: lanusb_core::PORTAL_PORT }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Services {
    /// Risposte alla ricerca in rete dei client.
    pub discovery: bool,
    /// Tunnel USB/IP cifrato.
    pub tunnel: bool,
    /// USB/IP diretto (3240) aperto alla rete.
    pub direct_usbip: bool,
    /// Scanner in rete senza driver (eSCL / AirScan).
    pub escl: bool,
    /// Dischi come unità di rete.
    pub webdav: bool,
    /// Risposte compresse.
    pub compression: bool,
    /// Pagina per telefoni e tablet (dalla 0.4).
    pub portal: bool,
}

impl Default for Services {
    fn default() -> Self {
        Self { discovery: true, tunnel: true, direct_usbip: false, escl: true, webdav: true, compression: true, portal: true }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    /// Nome mostrato ai client (vuoto = nome del PC).
    pub name: String,
    pub listen: Listen,
    pub ports: Ports,
    pub services: Services,
    pub upstream: Upstream,
    /// `host:porta` del proxy con `upstream = manual`.
    pub upstream_addr: String,
    pub log_days: u32,
    /// "info" o "debug".
    pub log_level: String,
    pub auto_backup: AutoBackup,
    /// I client abbinati aprono le impostazioni dei dispositivi e creano il
    /// pacchetto dei log (dalla 0.4.3). Vale subito.
    pub clients_manage: bool,
    /// Schermo virtuale per i programmi nascosti (dalla 0.4.10, Windows).
    /// Spento: Windows non lo vede più. Vale subito.
    pub virtual_screen: bool,
    /// Avvisi ad altri programmi (dalla 0.4.4). Valgono subito.
    pub hooks: Vec<crate::hooks::Hook>,
    /// Ultimo backup automatico (data locale).
    pub last_backup: Option<String>,
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: String::new(),
            listen: Listen::Lan,
            ports: Ports::default(),
            services: Services::default(),
            upstream: Upstream::System,
            upstream_addr: String::new(),
            log_days: 10,
            log_level: "info".into(),
            auto_backup: AutoBackup::Off,
            clients_manage: true,
            virtual_screen: true,
            hooks: Vec::new(),
            last_backup: None,
        }
    }
}

/// Backup automatici tenuti.
pub const KEEP_BACKUPS: usize = 5;

pub fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(FILE)
}

impl ServerSettings {
    pub fn load(data_dir: &Path) -> Self {
        std::fs::read(path(data_dir)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Quelle della cartella dei dati di sistema.
    pub fn system() -> Self {
        Self::load(&crate::config::data_dir())
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        lanusb_core::fsutil::write_atomic(&path(data_dir), &serde_json::to_vec_pretty(self)?)
    }

    /// Indirizzo su cui ascolta il servizio.
    pub fn bind(&self) -> String {
        let ip = if self.listen == Listen::Local { "127.0.0.1" } else { "0.0.0.0" };
        format!("{ip}:{}", self.ports.control)
    }

    pub fn net_ports(&self) -> NetPorts {
        NetPorts {
            control: self.ports.control,
            tunnel: self.ports.tunnel,
            internet: self.ports.internet,
            discovery: self.ports.discovery,
            portal: if self.services.portal { self.ports.portal } else { 0 },
            any_network: self.listen == Listen::All,
            direct_usbip: self.services.direct_usbip || !self.services.tunnel,
        }
    }

    /// Filtro del file di log del servizio.
    pub fn log_filter(&self) -> &'static str {
        if self.log_level == "debug" {
            "info,lanusb=debug,lanusb_core=debug"
        } else {
            "warn,lanusb=info,lanusb_core=info"
        }
    }

    /// Proxy di uscita per i programmi del servizio (reqwest legge le
    /// variabili d'ambiente). Da chiamare all'avvio, prima dei thread.
    pub fn apply_upstream_env(&self) {
        match self.upstream {
            Upstream::System => {}
            Upstream::None => std::env::set_var("NO_PROXY", "*"),
            Upstream::Manual if !self.upstream_addr.trim().is_empty() => {
                let a = self.upstream_addr.trim();
                let url = if a.contains("://") { a.to_string() } else { format!("http://{a}") };
                std::env::set_var("HTTP_PROXY", &url);
                std::env::set_var("HTTPS_PROXY", &url);
                std::env::set_var("NO_PROXY", "localhost,127.0.0.1,::1");
            }
            Upstream::Manual => {}
        }
    }

    /// Controlla i valori arrivati dalla GUI.
    pub fn validate(&self) -> Result<(), String> {
        let p = [self.ports.control, self.ports.tunnel, self.ports.internet, self.ports.discovery, self.ports.portal];
        if p.iter().any(|&x| x < 1024) {
            return Err(lanusb_core::tr!("le porte vanno da 1024 a 65535", "ports go from 1024 to 65535").into());
        }
        let tcp = [self.ports.control, self.ports.tunnel, self.ports.internet, self.ports.portal];
        let dup = (0..tcp.len()).any(|i| tcp[i + 1..].contains(&tcp[i]));
        if dup || tcp.contains(&lanusb_core::USBIP_PORT) {
            return Err(lanusb_core::tr!("ogni porta TCP deve essere diversa dalle altre (e dalla 3240)", "each TCP port must differ from the others (and from 3240)").into());
        }
        if self.ports.discovery == lanusb_core::DISCOVERY_REPLY_PORT {
            return Err(lanusb_core::tr!("la 7342 serve alle risposte della ricerca: scegline un'altra", "7342 is used by search replies: pick another one").into());
        }
        if !(1..=365).contains(&self.log_days) {
            return Err(lanusb_core::tr!("i log si tengono da 1 a 365 giorni", "logs are kept 1 to 365 days").into());
        }
        if self.upstream == Upstream::Manual && !valid_host_port(self.upstream_addr.trim()) {
            return Err(lanusb_core::tr!("indirizzo del proxy: host:porta", "proxy address: host:port").into());
        }
        if self.name.chars().count() > 64 || self.name.chars().any(char::is_control) {
            return Err(lanusb_core::tr!("nome non valido", "invalid name").into());
        }
        if self.hooks.len() > crate::hooks::MAX_HOOKS {
            return Err(lanusb_core::tr!("troppi avvisi", "too many alerts").into());
        }
        self.hooks.iter().try_for_each(crate::hooks::Hook::validate)?;
        Ok(())
    }

    /// Cambia qualcosa che vale solo dopo il riavvio del servizio.
    pub fn needs_restart(&self, old: &Self) -> bool {
        self.name != old.name || self.listen != old.listen || self.ports != old.ports || self.services != old.services || self.upstream != old.upstream || self.upstream_addr != old.upstream_addr || self.log_level != old.log_level
    }
}

fn valid_host_port(s: &str) -> bool {
    let s = s.strip_prefix("http://").unwrap_or(s);
    match s.rsplit_once(':') {
        Some((h, p)) => !h.is_empty() && !h.contains(char::is_whitespace) && p.parse::<u16>().is_ok_and(|p| p > 0),
        None => false,
    }
}

/// Porta di controllo del servizio di questo PC (per GUI, riga di comando
/// e supervisore).
pub fn local_control_port() -> u16 {
    ServerSettings::system().ports.control
}

/// Rimette a posto il firewall con porte e reti scelte (servizio, come
/// amministratore). Niente se LanUSB non è installato.
pub fn apply_firewall() -> Vec<String> {
    use lanusb_core::system_changes as sc;
    let c = crate::config::InstallConfig::load();
    let Some(role) = c.role.clone() else { return vec![] };
    let net = ServerSettings::system().net_ports();
    let mut journal = sc::Journal::load(&crate::config::data_dir());
    #[cfg(windows)]
    {
        let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)) else { return vec![] };
        let inst = sc::WinInstall { dir, role, keep_awake: c.keep_awake, vpn_networks: c.vpn_networks.clone(), net };
        sc::windows_firewall(&sc::RealSys, &inst, &mut journal)
    }
    #[cfg(target_os = "linux")]
    {
        sc::linux_firewall(&sc::RealSys, &role, &net, &mut journal)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (role, net, &mut journal);
        vec![]
    }
}

/// Indirizzo Tailscale di questo PC, se attivo.
pub fn tailscale_ip() -> Option<String> {
    let ifs = if_addrs::get_if_addrs().ok()?;
    ifs.into_iter().find_map(|i| match i.addr {
        if_addrs::IfAddr::V4(a) if a.ip.octets()[0] == 100 && (64..128).contains(&a.ip.octets()[1]) => Some(a.ip.to_string()),
        _ => None,
    })
}

// ------------------------------------------------------------ backup

/// Parti che si possono salvare e i file (o cartelle, con `/` finale)
/// della cartella dei dati che le compongono.
pub const PARTS: &[(&str, &[&str])] = &[
    ("devices", &["devices.json", "immagini/"]),
    ("clients", &["clients.json", "servers.json", "portal-devices.json", "portal/", "cartelli.json", "tablet.json", "negozio.json", "lanchoice.json", "wifi-clienti.json"]),
    ("identity", &["identity.json"]),
    ("programs", &["programmi.json", "icons/"]),
    ("state", &["rete.json", "jobs/"]),
    ("server", &[FILE, "config.json"]),
];

const MAGIC: &[u8; 8] = b"LANUSBBK";
const FORMAT: u8 = 1;
const PBKDF2_ROUNDS: u32 = 200_000;
/// Un backup non supera questa misura (immagini e icone comprese).
pub const MAX_BACKUP: usize = 256 << 20;

#[derive(Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u8,
    pub server: String,
    pub id: String,
    pub version: String,
    pub created: String,
    pub parts: Vec<String>,
}

/// File di una parte: (nome nel backup, percorso sul disco).
fn part_files(data_dir: &Path, part: &str) -> Vec<(String, PathBuf)> {
    let Some((_, items)) = PARTS.iter().find(|(p, _)| *p == part) else { return vec![] };
    let mut out = Vec::new();
    for item in *items {
        // config.json sta altrove su Linux (/etc/lanusb).
        let full = if *item == "config.json" { crate::config::config_path() } else { data_dir.join(item.trim_end_matches('/')) };
        if let Some(dir) = item.strip_suffix('/') {
            walk(&full, dir, &mut out);
        } else if full.is_file() {
            out.push((item.to_string(), full));
        }
    }
    out
}

fn walk(dir: &Path, prefix: &str, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if p.is_dir() {
            walk(&p, &format!("{prefix}/{name}"), out);
        } else if p.is_file() {
            out.push((format!("{prefix}/{name}"), p));
        }
    }
}

/// Crea il backup delle parti indicate (cifrato se c'è la password).
pub fn make_backup(data_dir: &Path, parts: &[String], password: Option<&str>, manifest: Manifest) -> anyhow::Result<Vec<u8>> {
    let mut payload = Vec::new();
    let mut put = |name: &str, data: &[u8]| {
        payload.extend_from_slice(&(name.len() as u16).to_le_bytes());
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(&(data.len() as u64).to_le_bytes());
        payload.extend_from_slice(data);
    };
    put("manifest.json", &serde_json::to_vec_pretty(&manifest)?);
    for part in parts {
        for (name, p) in part_files(data_dir, part) {
            if let Ok(data) = std::fs::read(&p) {
                put(&name, &data);
            }
        }
    }
    anyhow::ensure!(payload.len() <= MAX_BACKUP, lanusb_core::tr!("backup troppo grande", "backup too large"));
    // Con la somma di controllo: un file rovinato si riconosce anche senza password.
    let mut z = zstd::bulk::Compressor::new(3)?;
    z.include_checksum(true)?;
    let packed = z.compress(&payload)?;
    let mut out = MAGIC.to_vec();
    out.push(FORMAT);
    match password.filter(|p| !p.is_empty()) {
        None => {
            out.push(0);
            out.extend_from_slice(&packed);
        }
        Some(pw) => {
            use ring::rand::SecureRandom;
            let rng = ring::rand::SystemRandom::new();
            let mut salt = [0u8; 16];
            let mut nonce = [0u8; 12];
            rng.fill(&mut salt).map_err(|_| anyhow::anyhow!("rng"))?;
            rng.fill(&mut nonce).map_err(|_| anyhow::anyhow!("rng"))?;
            let key = derive(pw, &salt, PBKDF2_ROUNDS)?;
            let mut data = packed;
            key.seal_in_place_append_tag(ring::aead::Nonce::assume_unique_for_key(nonce), ring::aead::Aad::from(MAGIC), &mut data).map_err(|_| anyhow::anyhow!(lanusb_core::tr!("cifratura non riuscita", "encryption failed")))?;
            out.push(1);
            out.extend_from_slice(&salt);
            out.extend_from_slice(&PBKDF2_ROUNDS.to_le_bytes());
            out.extend_from_slice(&nonce);
            out.extend_from_slice(&data);
        }
    }
    Ok(out)
}

fn derive(pw: &str, salt: &[u8], rounds: u32) -> anyhow::Result<ring::aead::LessSafeKey> {
    let mut key = [0u8; 32];
    let rounds = std::num::NonZeroU32::new(rounds).ok_or_else(|| anyhow::anyhow!("rounds"))?;
    ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA256, rounds, salt, pw.as_bytes(), &mut key);
    let k = ring::aead::UnboundKey::new(&ring::aead::CHACHA20_POLY1305, &key).map_err(|_| anyhow::anyhow!("chiave"))?;
    Ok(ring::aead::LessSafeKey::new(k))
}

/// File di un backup: nome e contenuto.
pub type Entries = Vec<(String, Vec<u8>)>;

/// Legge un backup: manifesto e file.
pub fn read_backup(bytes: &[u8], password: Option<&str>) -> anyhow::Result<(Manifest, Entries)> {
    use anyhow::Context;
    let bad = || anyhow::anyhow!(lanusb_core::tr!("non è un backup di LanUSB", "not a LanUSB backup"));
    if bytes.len() < 10 || &bytes[..8] != MAGIC {
        return Err(bad());
    }
    anyhow::ensure!(bytes[8] == FORMAT, lanusb_core::tr!("backup di una versione più nuova di LanUSB", "backup from a newer LanUSB version"));
    let packed = match bytes[9] {
        0 => bytes[10..].to_vec(),
        1 => {
            let pw = password.filter(|p| !p.is_empty()).ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("il backup è cifrato: serve la password", "the backup is encrypted: the password is needed")))?;
            let h = &bytes[10..];
            anyhow::ensure!(h.len() > 16 + 4 + 12 + 16, bad());
            let (salt, rest) = h.split_at(16);
            let rounds = u32::from_le_bytes(rest[..4].try_into()?);
            anyhow::ensure!((1_000..=10_000_000).contains(&rounds), bad());
            let nonce: [u8; 12] = rest[4..16].try_into()?;
            let mut data = rest[16..].to_vec();
            let key = derive(pw, salt, rounds)?;
            let plain = key
                .open_in_place(ring::aead::Nonce::assume_unique_for_key(nonce), ring::aead::Aad::from(MAGIC), &mut data)
                .map_err(|_| anyhow::anyhow!(lanusb_core::tr!("password sbagliata o file rovinato", "wrong password or damaged file")))?;
            plain.to_vec()
        }
        _ => return Err(bad()),
    };
    let payload = zstd::bulk::decompress(&packed, MAX_BACKUP).context(lanusb_core::tr!("backup rovinato", "damaged backup"))?;
    let mut entries = Vec::new();
    let mut i = 0usize;
    while i < payload.len() {
        let take = |i: &mut usize, n: usize| -> anyhow::Result<&[u8]> {
            let s = payload.get(*i..*i + n).ok_or_else(bad)?;
            *i += n;
            Ok(s)
        };
        let nl = u16::from_le_bytes(take(&mut i, 2)?.try_into()?) as usize;
        let name = String::from_utf8(take(&mut i, nl)?.to_vec()).map_err(|_| bad())?;
        let dl = u64::from_le_bytes(take(&mut i, 8)?.try_into()?) as usize;
        let data = take(&mut i, dl)?.to_vec();
        entries.push((name, data));
    }
    let Some(pos) = entries.iter().position(|(n, _)| n == "manifest.json") else { return Err(bad()) };
    let (_, m) = entries.remove(pos);
    let manifest: Manifest = serde_json::from_slice(&m).map_err(|_| bad())?;
    Ok((manifest, entries))
}

/// Nome di file del backup accettato al ripristino (parte e percorso).
fn allowed(name: &str) -> Option<&'static str> {
    if name.contains("..") || name.contains('\\') || name.starts_with('/') || name.contains(':') {
        return None;
    }
    PARTS.iter().find_map(|(part, items)| {
        items.iter().any(|it| match it.strip_suffix('/') {
            Some(dir) => name.strip_prefix(dir).is_some_and(|r| r.starts_with('/') && r.len() > 1),
            None => name == *it,
        })
        .then_some(*part)
    })
}

/// Rimette i file del backup nella cartella dei dati. Le cartelle delle
/// parti presenti vengono svuotate prima. Restituisce le parti ripristinate.
pub fn restore(data_dir: &Path, bytes: &[u8], password: Option<&str>) -> anyhow::Result<Vec<String>> {
    let (manifest, entries) = read_backup(bytes, password)?;
    let mut parts: Vec<&str> = Vec::new();
    for (name, _) in &entries {
        let part = allowed(name).ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!(format!("file non previsto nel backup: {name}"), format!("unexpected file in the backup: {name}"))))?;
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    // Cartelle delle parti ripristinate: via il contenuto di prima.
    for part in &parts {
        if let Some((_, items)) = PARTS.iter().find(|(p, _)| p == part) {
            for dir in items.iter().filter_map(|i| i.strip_suffix('/')) {
                let _ = std::fs::remove_dir_all(data_dir.join(dir));
            }
        }
    }
    for (name, data) in &entries {
        let dest = if name == "config.json" { crate::config::config_path() } else { data_dir.join(name) };
        lanusb_core::fsutil::write_atomic(&dest, data)?;
    }
    tracing::info!("ripristino dal backup di «{}» del {}: {}", manifest.server, manifest.created, parts.join(", "));
    Ok(parts.into_iter().map(String::from).collect())
}

/// Backup automatico se è il momento. Restituisce il file creato.
pub fn auto_backup_due(data_dir: &Path, manifest: impl FnOnce() -> Manifest) -> Option<PathBuf> {
    let mut s = ServerSettings::load(data_dir);
    let every = match s.auto_backup {
        AutoBackup::Off => return None,
        AutoBackup::Daily => 24 * 3600,
        AutoBackup::Weekly => 7 * 24 * 3600,
    };
    let dir = data_dir.join("backups");
    let newest = std::fs::read_dir(&dir).ok()?.flatten().filter_map(|e| e.metadata().ok()?.modified().ok()).max();
    let fresh = newest.and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() < every);
    if fresh {
        return None;
    }
    let file = save_backup(data_dir, manifest())?;
    s.last_backup = Some(crate::logfile::local_now()[..16].to_string());
    let _ = s.save(data_dir);
    tracing::info!("backup automatico: {}", file.display());
    Some(file)
}

/// Un backup completo nella cartella dei backup del server.
pub fn save_backup(data_dir: &Path, manifest: Manifest) -> Option<PathBuf> {
    let dir = data_dir.join("backups");
    std::fs::create_dir_all(&dir).ok()?;
    let all: Vec<String> = PARTS.iter().map(|(p, _)| p.to_string()).collect();
    let data = make_backup(data_dir, &all, None, manifest).inspect_err(|e| tracing::warn!("backup automatico non riuscito: {e:#}")).ok()?;
    let stamp = crate::logfile::local_now().replace([':', ' '], "-");
    let file = dir.join(format!("{}.lanusb-backup", &stamp[..stamp.len().min(19)]));
    if let Err(e) = lanusb_core::fsutil::write_atomic(&file, &data) {
        tracing::warn!("backup automatico non scritto: {e}");
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600));
    }
    // Solo gli ultimi KEEP_BACKUPS.
    let mut list: Vec<PathBuf> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "lanusb-backup")).collect();
    list.sort();
    while list.len() > KEEP_BACKUPS {
        let _ = std::fs::remove_file(list.remove(0));
    }
    Some(file)
}

/// Esempio di nomi accettati (per i test).
#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        Manifest { format: FORMAT, server: "PROVA".into(), id: "abc".into(), version: "0.0.0".into(), created: "oggi".into(), parts: vec![] }
    }

    #[test]
    fn backup_roundtrip_with_password() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("devices.json"), b"{\"a\":1}").unwrap();
        std::fs::create_dir_all(src.path().join("immagini")).unwrap();
        std::fs::write(src.path().join("immagini/x.png"), b"png").unwrap();
        std::fs::write(src.path().join("clients.json"), b"[]").unwrap();
        let parts = vec!["devices".to_string()];
        let b = make_backup(src.path(), &parts, Some("segreta"), manifest()).unwrap();
        assert!(read_backup(&b, None).is_err());
        assert!(read_backup(&b, Some("sbagliata")).is_err());
        let dst = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dst.path().join("immagini")).unwrap();
        std::fs::write(dst.path().join("immagini/vecchia.png"), b"old").unwrap();
        let got = restore(dst.path(), &b, Some("segreta")).unwrap();
        assert_eq!(got, vec!["devices"]);
        assert_eq!(std::fs::read(dst.path().join("devices.json")).unwrap(), b"{\"a\":1}");
        assert_eq!(std::fs::read(dst.path().join("immagini/x.png")).unwrap(), b"png");
        assert!(!dst.path().join("immagini/vecchia.png").exists());
        assert!(!dst.path().join("clients.json").exists(), "solo le parti scelte");
    }

    /// Il PC del negozio si rompe: su uno nuovo torna tutto, file per file.
    #[test]
    fn a_new_server_gets_everything_back() {
        let src = tempfile::tempdir().unwrap();
        // Le impostazioni del server no: su Linux una sta in /etc.
        let parts = || PARTS.iter().filter(|p| p.0 != "server");
        let files: Vec<&str> = parts().flat_map(|p| p.1).copied().collect();
        for f in &files {
            let p = src.path().join(if let Some(d) = f.strip_suffix('/') { format!("{d}/prova.json") } else { (*f).to_string() });
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, format!("{{\"era\":\"{f}\"}}")).unwrap();
        }
        let all: Vec<String> = parts().map(|p| p.0.to_string()).collect();
        for pw in [None, Some("segreta")] {
            let b = make_backup(src.path(), &all, pw, manifest()).unwrap();
            // Rovinato in un punto qualsiasi: si rifiuta, non si ripristina a metà.
            let dst = tempfile::tempdir().unwrap();
            for at in [60, b.len() / 2, b.len() - 1] {
                let mut bad = b.clone();
                bad[at] ^= 0x55;
                assert!(restore(dst.path(), &bad, pw).is_err(), "{pw:?} {at}");
                assert_eq!(std::fs::read_dir(dst.path()).unwrap().count(), 0);
            }
            restore(dst.path(), &b, pw).unwrap();
            for f in &files {
                let n = if let Some(d) = f.strip_suffix('/') { format!("{d}/prova.json") } else { (*f).to_string() };
                assert_eq!(std::fs::read(dst.path().join(&n)).unwrap(), std::fs::read(src.path().join(&n)).unwrap(), "{n}");
            }
        }
    }

    #[test]
    fn backup_plain_and_names() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("identity.json"), b"id").unwrap();
        let b = make_backup(src.path(), &["identity".into()], None, manifest()).unwrap();
        let (m, e) = read_backup(&b, None).unwrap();
        assert_eq!(m.server, "PROVA");
        assert_eq!(e, vec![("identity.json".to_string(), b"id".to_vec())]);
        assert_eq!(allowed("immagini/a.png"), Some("devices"));
        assert_eq!(allowed("immagini/../identity.json"), None);
        assert_eq!(allowed("altro.json"), None);
        assert_eq!(allowed("immagini/"), None);
    }

    #[test]
    fn settings_validation() {
        let mut s = ServerSettings::default();
        assert!(s.validate().is_ok());
        s.ports.tunnel = s.ports.control;
        assert!(s.validate().is_err());
        s = ServerSettings { upstream: Upstream::Manual, upstream_addr: "proxy:8080".into(), ..Default::default() };
        assert!(s.validate().is_ok());
        s.upstream_addr = "proxy".into();
        assert!(s.validate().is_err());
        let d = ServerSettings::default();
        assert_eq!(d.bind(), "0.0.0.0:7340");
        assert!(!d.net_ports().direct_usbip && !d.net_ports().any_network);
    }
}
