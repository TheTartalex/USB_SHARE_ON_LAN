//! **Aggiornamenti automatici.**
//!
//! * Il **principale** controlla le versioni pubblicate su GitHub (release
//!   create dal ramo `main`), scarica i pacchetti di tutti i sistemi,
//!   controlla l'impronta SHA-256 e si aggiorna: da solo (quando nessuno
//!   sta usando i dispositivi) oppure dopo un clic su "Aggiorna",
//!   secondo le impostazioni.
//! * Le **postazioni** seguono il principale: appena vedono che il
//!   principale ha una versione diversa dalla loro, scaricano il pacchetto
//!   **dal principale** (in rete locale, senza bisogno di internet né del
//!   token di GitHub) e si installano la stessa versione; la app aperta si
//!   riavvia da sola.
//!
//! Il repository è privato: serve un token di GitHub **in sola lettura**
//! salvato solo sul principale (mai inviato alle postazioni né mostrato
//! dalle API).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const DEFAULT_REPO: &str = "TheTartalex/LanUSB";
/// Nome del repository fino alla 0.4.2. GitHub reindirizza al nuovo, ma chi
/// ha salvato le impostazioni degli aggiornamenti ce l'ha ancora scritto.
pub const OLD_REPO: &str = "TheTartalex/USB_SHARE_ON_LAN";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().trim_start_matches(['v', 'V']);
        let core = s.split(['-', '+']).next()?;
        let mut it = core.split('.').map(|p| p.parse::<u32>());
        let v = Version(it.next()?.ok()?, it.next().unwrap_or(Ok(0)).ok()?, it.next().unwrap_or(Ok(0)).ok()?);
        it.next().is_none().then_some(v)
    }

    /// Versione di questo LanUSB.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("versione del pacchetto")
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum UpdateMode {
    /// Scarica, installa e riavvia da solo (quando i dispositivi sono liberi).
    #[default]
    Automatic,
    /// Scarica e chiede: finestra "Aggiornamento disponibile · Aggiorna ora".
    Ask,
}

/// Impostazioni degli aggiornamenti, sul principale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    pub enabled: bool,
    pub mode: UpdateMode,
    pub check_every_hours: u32,
    /// "proprietario/repository" su GitHub.
    pub repo: String,
    /// Token di GitHub in sola lettura: serve solo finché il repository è
    /// privato (con il repository pubblico si lascia vuoto). Mai restituito
    /// dalle API: si può solo scrivere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Aggiorna solo quando nessuna postazione sta usando un dispositivo.
    pub only_when_idle: bool,
    /// Accetta anche le versioni di prova (pre-release).
    pub prereleases: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { enabled: true, mode: UpdateMode::Automatic, check_every_hours: 6, repo: DEFAULT_REPO.into(), token: None, only_when_idle: true, prereleases: false }
    }
}

impl UpdateSettings {
    /// Copia senza il token (per le API).
    pub fn redacted(&self) -> (Self, bool) {
        (Self { token: None, ..self.clone() }, self.token.as_ref().is_some_and(|t| !t.is_empty()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    /// Indirizzo API dell'allegato (scaricabile con il token e
    /// `Accept: application/octet-stream`).
    pub api_url: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub version: Version,
    pub tag: String,
    pub notes: String,
    pub prerelease: bool,
    pub assets: Vec<Asset>,
}

/// Legge l'elenco delle release di GitHub (`GET /repos/{repo}/releases`)
/// e restituisce la più recente valida.
pub fn latest_release(json: &str, prereleases: bool) -> Option<ReleaseInfo> {
    all_releases(json, prereleases).into_iter().max_by_key(|r| r.version)
}

/// Tutte le release valide (non bozze).
pub fn all_releases(json: &str, prereleases: bool) -> Vec<ReleaseInfo> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return vec![] };
    let list = match v {
        serde_json::Value::Array(a) => a,
        one @ serde_json::Value::Object(_) => vec![one],
        _ => return vec![],
    };
    list.iter()
        .filter_map(|r| {
            if r["draft"].as_bool().unwrap_or(false) {
                return None;
            }
            let pre = r["prerelease"].as_bool().unwrap_or(false);
            if pre && !prereleases {
                return None;
            }
            let tag = r["tag_name"].as_str()?.to_string();
            let assets = r["assets"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| Some(Asset { name: x["name"].as_str()?.into(), api_url: x["url"].as_str()?.into(), size: x["size"].as_u64().unwrap_or(0) }))
                        .collect()
                })
                .unwrap_or_default();
            Some(ReleaseInfo { version: Version::parse(&tag)?, notes: r["body"].as_str().unwrap_or("").into(), prerelease: pre, tag, assets })
        })
        .collect()
}

/// Pacchetto per un sistema. Nomi prodotti dalla CI:
/// `LanUSB-Setup-<ver>-x64.exe` / `-arm64.exe`, `lanusb_<ver>_amd64.deb` /
/// `_arm64.deb` / `_armhf.deb`, `LanUSB-<ver>-macos.pkg`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageTarget {
    WindowsX64,
    DebianAmd64,
    DebianArm64,
    MacOs,
    /// Windows su ARM (driver ARM64).
    WindowsArm64,
    /// Debian / Raspberry Pi OS a 32 bit.
    DebianArmhf,
}

impl PackageTarget {
    pub const ALL: [PackageTarget; 6] = [PackageTarget::WindowsX64, PackageTarget::WindowsArm64, PackageTarget::DebianAmd64, PackageTarget::DebianArm64, PackageTarget::DebianArmhf, PackageTarget::MacOs];

    /// Il pacchetto per questo PC: conta l'architettura del sistema, non
    /// quella del programma (un LanUSB x64 emulato su Windows ARM passa al
    /// pacchetto arm64, con i driver giusti).
    pub fn current() -> Option<Self> {
        Self::for_system(std::env::consts::OS, &native_arch())
    }

    pub fn for_system(os: &str, arch: &str) -> Option<Self> {
        match (os, arch) {
            ("windows", "x86_64") => Some(Self::WindowsX64),
            ("windows", "aarch64") => Some(Self::WindowsArm64),
            ("linux", "x86_64") => Some(Self::DebianAmd64),
            ("linux", "aarch64") => Some(Self::DebianArm64),
            ("linux", "arm") => Some(Self::DebianArmhf),
            ("macos", _) => Some(Self::MacOs),
            _ => None,
        }
    }

    pub fn asset_name(&self, v: Version) -> String {
        match self {
            Self::WindowsX64 => format!("LanUSB-Setup-{v}-x64.exe"),
            Self::WindowsArm64 => format!("LanUSB-Setup-{v}-arm64.exe"),
            Self::DebianArmhf => format!("lanusb_{v}_armhf.deb"),
            Self::DebianAmd64 => format!("lanusb_{v}_amd64.deb"),
            Self::DebianArm64 => format!("lanusb_{v}_arm64.deb"),
            Self::MacOs => format!("LanUSB-{v}-macos.pkg"),
        }
    }

    /// Comando per installare il pacchetto senza domande. Va lanciato
    /// **fuori** dal servizio LanUSB, che l'installazione ferma e riavvia.
    pub fn install_command(&self, package: &str) -> (String, Vec<String>) {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        match self {
            // NSIS: /S senza finestre, /UPDATE tiene ruolo e impostazioni.
            Self::WindowsX64 | Self::WindowsArm64 => (package.to_string(), s(&["/S", "/UPDATE"])),
            // systemd-run: l'installazione gira fuori dal servizio che riavvia.
            Self::DebianAmd64 | Self::DebianArm64 | Self::DebianArmhf => (
                "systemd-run".into(),
                s(&["--unit", "lanusb-update", "--collect", "--no-block", "--setenv=DEBIAN_FRONTEND=noninteractive", "apt-get", "install", "-y", "--allow-downgrades", package]),
            ),
            Self::MacOs => ("launchctl".into(), s(&["submit", "-l", "local.lanusb.update", "--", "/usr/sbin/installer", "-pkg", package, "-target", "/"])),
        }
    }
}

/// Architettura del sistema (nomi di Rust: x86_64, aarch64, arm).
/// Su Windows la legge dal registro, che non cambia con l'emulazione.
pub fn native_arch() -> String {
    #[cfg(windows)]
    {
        let key = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
        if let Ok(v) = key.and_then(|k| k.get_value::<String, _>("PROCESSOR_ARCHITECTURE")) {
            match v.to_ascii_uppercase().as_str() {
                "ARM64" => return "aarch64".into(),
                "AMD64" => return "x86_64".into(),
                _ => {}
            }
        }
    }
    std::env::consts::ARCH.into()
}

/// `SHA256SUMS.txt` (formato di `sha256sum`).
pub fn parse_sha256sums(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let h = it.next()?;
            let n = it.next()?.trim_start_matches('*');
            (h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| (n.to_string(), h.to_ascii_lowercase()))
        })
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Cosa fare con una versione trovata sul principale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerDecision {
    UpToDate,
    Disabled,
    /// Da scaricare (e installare o proporre secondo la modalità).
    Download(ReleaseInfo),
}

pub fn server_decision(settings: &UpdateSettings, current: Version, latest: Option<ReleaseInfo>) -> ServerDecision {
    if !settings.enabled {
        return ServerDecision::Disabled;
    }
    match latest {
        Some(r) if r.version > current => ServerDecision::Download(r),
        _ => ServerDecision::UpToDate,
    }
}

/// La postazione deve allinearsi al principale? Sì se la versione è
/// diversa (anche più vecchia: conta che siano uguali), a meno che non
/// abbia appena provato quella versione senza riuscirci.
pub fn client_should_follow(own: Version, server: Version, failed_recently: Option<Version>) -> bool {
    own != server && failed_recently != Some(server)
}

/// Stato degli aggiornamenti, per le API e le postazioni.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateStatus {
    pub current: Option<Version>,
    pub latest: Option<Version>,
    pub notes: String,
    /// Pacchetti della versione del principale (`current`), per le
    /// postazioni: nome e impronta.
    pub packages: BTreeMap<PackageTarget, (String, String)>,
    /// In attesa del clic su "Aggiorna" (modalità "chiedi").
    pub waiting_for_user: bool,
    pub installing: bool,
    pub last_check: Option<String>,
    pub last_error: Option<String>,
    pub settings: Option<UpdateSettings>,
    pub token_set: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASES: &str = r#"[
      {"tag_name":"v0.3.0-rc1","prerelease":true,"draft":false,"body":"prova","assets":[]},
      {"tag_name":"v0.2.1","prerelease":false,"draft":false,"body":"Correzioni","assets":[
        {"name":"LanUSB-Setup-0.2.1-x64.exe","url":"https://api.github.com/repos/o/r/releases/assets/1","size":9000000},
        {"name":"SHA256SUMS.txt","url":"https://api.github.com/repos/o/r/releases/assets/2","size":300}]},
      {"tag_name":"v0.2.0","prerelease":false,"draft":false,"body":"","assets":[]},
      {"tag_name":"v9.9.9","prerelease":false,"draft":true,"body":"","assets":[]}
    ]"#;

    #[test]
    fn versions_and_releases() {
        assert_eq!(Version::parse("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("0.4"), Some(Version(0, 4, 0)));
        assert_eq!(Version::parse("1.2.3-rc1"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("abc"), None);
        assert!(Version(0, 10, 0) > Version(0, 9, 9));
        let r = latest_release(RELEASES, false).unwrap();
        assert_eq!(r.version, Version(0, 2, 1));
        assert_eq!(r.assets.len(), 2);
        assert_eq!(latest_release(RELEASES, true).unwrap().version, Version(0, 3, 0));
        assert_eq!(PackageTarget::WindowsX64.asset_name(r.version), "LanUSB-Setup-0.2.1-x64.exe");
        assert_eq!(PackageTarget::WindowsArm64.asset_name(r.version), "LanUSB-Setup-0.2.1-arm64.exe");
        assert_eq!(PackageTarget::DebianArmhf.asset_name(r.version), "lanusb_0.2.1_armhf.deb");
        assert_eq!(PackageTarget::for_system("windows", "aarch64"), Some(PackageTarget::WindowsArm64));
        assert_eq!(PackageTarget::for_system("linux", "arm"), Some(PackageTarget::DebianArmhf));
        assert_eq!(PackageTarget::for_system("linux", "aarch64"), Some(PackageTarget::DebianArm64));
    }

    #[test]
    fn decisions() {
        let s = UpdateSettings::default();
        let r = latest_release(RELEASES, false);
        assert!(matches!(server_decision(&s, Version(0, 2, 0), r.clone()), ServerDecision::Download(_)));
        assert_eq!(server_decision(&s, Version(0, 2, 1), r.clone()), ServerDecision::UpToDate);
        assert_eq!(server_decision(&UpdateSettings { enabled: false, ..s.clone() }, Version(0, 1, 0), r), ServerDecision::Disabled);
        assert!(client_should_follow(Version(0, 2, 0), Version(0, 2, 1), None));
        assert!(client_should_follow(Version(0, 3, 0), Version(0, 2, 1), None), "anche all'indietro");
        assert!(!client_should_follow(Version(0, 2, 1), Version(0, 2, 1), None));
        assert!(!client_should_follow(Version(0, 2, 0), Version(0, 2, 1), Some(Version(0, 2, 1))));
        let (red, has) = UpdateSettings { token: Some("github_pat_x".into()), ..s }.redacted();
        assert!(has && red.token.is_none());
        assert!(!serde_json::to_string(&red).unwrap().contains("token"));
    }

    #[test]
    fn checksums_and_commands() {
        let sums = parse_sha256sums(&format!("{}  LanUSB-Setup-0.2.1-x64.exe\n{} *lanusb_0.2.1_amd64.deb\nrumore\n", "a".repeat(64), "B".repeat(64)));
        assert_eq!(sums["LanUSB-Setup-0.2.1-x64.exe"], "a".repeat(64));
        assert_eq!(sums["lanusb_0.2.1_amd64.deb"], "b".repeat(64));
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let (p, a) = PackageTarget::DebianAmd64.install_command("/var/lib/lanusb/updates/lanusb_0.2.1_amd64.deb");
        assert_eq!(p, "systemd-run");
        assert!(a.contains(&"--allow-downgrades".to_string()));
        let (p, a) = PackageTarget::WindowsX64.install_command(r"C:\ProgramData\LanUSB\updates\LanUSB-Setup-0.2.1-x64.exe");
        assert!(p.ends_with(".exe") && a == ["/S", "/UPDATE"]);
    }
}
