//! **Modifiche al sistema** fatte dall'installazione, con lo stato di
//! prima, per rimettere tutto com'era alla disinstallazione.
//!
//! Ogni modifica (regola del firewall, eccezione dell'antivirus, attività
//! pianificata, valore del registro, impostazione di risparmio energetico,
//! programma o driver installato) viene **annotata prima di farla** nel
//! registro delle modifiche (`install-journal.json` nella cartella dati), con
//! il valore che c'era prima. Alla disinstallazione si annullano in ordine
//! inverso: il sistema torna allo stato precedente, non "di fabbrica" (se
//! una regola o un valore c'era già prima di LanUSB, resta com'era).
//!
//! Cose che LanUSB **non tocca mai**: SmartScreen, il Controllo account
//! utente, gli aggiornamenti di Windows, le impostazioni generali del
//! firewall e dell'antivirus (solo regole ed eccezioni con il suo nome).

use crate::backend::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Esecutore di comandi di sistema (finto nei test).
pub trait Sys {
    fn run(&self, program: &str, args: &[&str]) -> Result<String>;

    fn powershell(&self, script: &str) -> Result<String> {
        self.run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
    }

    /// Come `run`, con un limite di tempo in secondi.
    fn run_limited(&self, program: &str, args: &[&str], _secs: u64) -> Result<String> {
        self.run(program, args)
    }

    /// Come `run_limited`, con codici di uscita che non sono errori.
    fn run_codes(&self, program: &str, args: &[&str], secs: u64, _fine: &[i32]) -> Result<String> {
        self.run_limited(program, args, secs)
    }
}

pub struct RealSys;

impl Sys for RealSys {
    fn run(&self, program: &str, args: &[&str]) -> Result<String> {
        crate::backend::run(program, args)
    }
    fn run_limited(&self, program: &str, args: &[&str], secs: u64) -> Result<String> {
        crate::backend::run_limited(program, args, secs)
    }
    fn run_codes(&self, program: &str, args: &[&str], secs: u64, fine: &[i32]) -> Result<String> {
        crate::backend::run_limited_codes(program, args, &[], secs, fine)
    }
}

/// Stringa PowerShell tra apici singoli.
pub fn ps_quote(s: &str) -> String {
    crate::text::ps_quote(s)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Server,
    Client,
    Both,
}

impl Role {
    pub fn server(&self) -> bool {
        matches!(self, Role::Server | Role::Both)
    }
    pub fn client(&self) -> bool {
        matches!(self, Role::Client | Role::Both)
    }
}

/// Valore del registro di Windows (come lo scrive `reg add`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegData {
    /// REG_SZ, REG_DWORD, REG_EXPAND_SZ, REG_MULTI_SZ, REG_QWORD, REG_BINARY.
    pub kind: String,
    pub data: String,
}

/// Una modifica fatta al sistema, con ciò che serve per annullarla.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum Change {
    /// Windows: regola del firewall creata da LanUSB.
    FirewallRule { name: String },
    /// Windows Defender: eccezione aggiunta (non c'era prima).
    DefenderExclusion { process: String },
    /// Windows Defender: programma ammesso nelle cartelle controllate
    /// (protezione ransomware), aggiunto da LanUSB.
    ControlledFolderApp { app: String },
    /// Windows: attività pianificata creata (`\LanUSB\...`).
    ScheduledTask { path: String, name: String },
    /// Windows: valore del registro scritto; `previous` = None se non c'era.
    RegistryValue { key: String, name: String, previous: Option<RegData> },
    /// Windows: impostazione di risparmio energetico (schema attivo), valori
    /// di prima in corrente alternata e a batteria.
    PowerSetting { subgroup: String, setting: String, previous_ac: u32, previous_dc: u32 },
    /// Windows: "Consenti al computer di spegnere il dispositivo per
    /// risparmiare energia" tolto (hub USB, schede di rete); prima era attivo.
    DevicePowerSaving { instance: String },
    /// Programma installato da LanUSB (non c'era prima): winget.
    WingetPackage { id: String },
    /// Programma installato da LanUSB dall'installer incluso (senza rete):
    /// si toglie con il suo disinstallatore, trovato dal nome in
    /// «Programmi e funzionalità».
    Program { name: String },
    /// Pacchetto driver aggiunto (`oemNN.inf`).
    DriverPackage { published_name: String },
    /// Dispositivo software creato (es. schermo virtuale `Root\MttVDD`).
    DeviceNode { hardware_id: String },
    /// Windows: certificato aggiunto agli editori attendibili (firma di un
    /// driver incluso, perché si installi senza domande).
    TrustedPublisher { thumbprint: String },
    /// Windows: certificato aggiunto alle «Persone attendibili» del computer
    /// (firma del pacchetto del menu di Windows 11, creato con LanUSB).
    TrustedPeople { thumbprint: String },
    /// Windows: pacchetto registrato (menu breve di Windows 11), per tutti
    /// gli utenti che l'hanno ricevuto.
    AppxPackage { name: String },
    /// File creato da LanUSB (es. impostazioni dello schermo virtuale): si
    /// cancella, e con lui la cartella se resta vuota.
    CreatedFile { path: PathBuf },
    /// Debian: regola di ufw aggiunta.
    UfwRule { rule: String },
    /// Debian: porta aperta in firewalld.
    FirewalldPort { port: String },
    /// Debian / macOS: servizio abilitato.
    SystemdUnit { name: String },
    LaunchdJob { plist: PathBuf },
    /// Debian, «solo server»: servizio non necessario spento. `user` = dei
    /// programmi delle sessioni degli utenti (bloccato per tutti); `masked` =
    /// bloccato (non lo riavvia nessuno), altrimenti tolto dall'avvio.
    ServiceOff { name: String, user: bool, masked: bool, was_enabled: bool, was_active: bool },
    /// Debian, «solo server» senza desktop: avvio predefinito di prima.
    DefaultTarget { previous: String },
}

impl Change {
    pub fn describe_it(&self) -> String {
        match self {
            Change::FirewallRule { name } => crate::tr!(format!("regola del firewall «{name}»"), format!("firewall rule “{name}”")),
            Change::DefenderExclusion { process } => crate::tr!(format!("eccezione di Microsoft Defender per {process}"), format!("Microsoft Defender exclusion for {process}")),
            Change::ControlledFolderApp { app } => crate::tr!(format!("{app} ammesso nelle cartelle protette dal ransomware"), format!("{app} allowed in ransomware-protected folders")),
            Change::ScheduledTask { path, name } => crate::tr!(format!("attività pianificata {path}{name}"), format!("scheduled task {path}{name}")),
            Change::RegistryValue { key, name, previous } => match previous {
                Some(p) => crate::tr!(format!("registro {key}\\{name} (prima: {})", p.data), format!("registry {key}\\{name} (before: {})", p.data)),
                None => crate::tr!(format!("registro {key}\\{name} (nuovo)"), format!("registry {key}\\{name} (new)")),
            },
            Change::PowerSetting { setting, previous_ac, .. } => crate::tr!(format!("risparmio energetico {setting} (prima: {previous_ac} s)"), format!("power saving {setting} (before: {previous_ac} s)")),
            Change::DevicePowerSaving { instance } => crate::tr!(format!("risparmio energetico del dispositivo {instance}"), format!("power saving of device {instance}")),
            Change::WingetPackage { id } => crate::tr!(format!("programma {id}"), format!("program {id}")),
            Change::Program { name } => crate::tr!(format!("programma {name}"), format!("program {name}")),
            Change::DriverPackage { published_name } => format!("driver {published_name}"),
            Change::DeviceNode { hardware_id } => crate::tr!(format!("dispositivo {hardware_id}"), format!("device {hardware_id}")),
            Change::TrustedPublisher { thumbprint } => crate::tr!(format!("editore attendibile {thumbprint}"), format!("trusted publisher {thumbprint}")),
            Change::TrustedPeople { thumbprint } => crate::tr!(format!("certificato del menu di Windows 11 {thumbprint}"), format!("Windows 11 menu certificate {thumbprint}")),
            Change::AppxPackage { name } => crate::tr!(format!("pacchetto {name} (menu di Windows 11)"), format!("package {name} (Windows 11 menu)")),
            Change::CreatedFile { path } => crate::tr!(format!("file {}", path.display()), format!("file {}", path.display())),
            Change::UfwRule { rule } => crate::tr!(format!("regola ufw «{rule}»"), format!("ufw rule “{rule}”")),
            Change::FirewalldPort { port } => crate::tr!(format!("porta firewalld {port}"), format!("firewalld port {port}")),
            Change::SystemdUnit { name } => crate::tr!(format!("servizio {name}"), format!("service {name}")),
            Change::LaunchdJob { plist } => crate::tr!(format!("servizio {}", plist.display()), format!("service {}", plist.display())),
            Change::ServiceOff { name, .. } => crate::tr!(format!("servizio {name} spento (solo server)"), format!("service {name} off (server only)")),
            Change::DefaultTarget { previous } => crate::tr!(format!("avvio senza desktop (prima: {previous})"), format!("start-up without desktop (before: {previous})")),
        }
    }

    /// Fatta da «solo server» (si annulla con `server-only off`).
    pub fn is_server_only(&self) -> bool {
        matches!(self, Change::ServiceOff { .. } | Change::DefaultTarget { .. })
    }

    /// Annulla la modifica.
    pub fn revert(&self, sys: &dyn Sys) -> Result<()> {
        match self {
            Change::FirewallRule { name } => sys.run("netsh", &["advfirewall", "firewall", "delete", "rule", &format!("name={name}")]).map(drop),
            Change::DefenderExclusion { process } => sys.powershell(&format!("Remove-MpPreference -ExclusionProcess {}", ps_quote(process))).map(drop),
            Change::ControlledFolderApp { app } => sys.powershell(&format!("Remove-MpPreference -ControlledFolderAccessAllowedApplications {}", ps_quote(app))).map(drop),
            Change::ScheduledTask { path, name } => sys
                .powershell(&format!(
                    "Unregister-ScheduledTask -TaskPath {} -TaskName {} -Confirm:$false -ErrorAction SilentlyContinue; $s = New-Object -ComObject Schedule.Service; $s.Connect(); try {{ $s.GetFolder('\\').DeleteFolder({}, 0) }} catch {{}}; \
                     if (Get-ScheduledTask -TaskPath {} -TaskName {} -ErrorAction SilentlyContinue) {{ exit 1 }} else {{ exit 0 }}",
                    ps_quote(path),
                    ps_quote(name),
                    ps_quote(path.trim_matches('\\')),
                    ps_quote(path),
                    ps_quote(name)
                ))
                .map(drop),
            Change::RegistryValue { key, name, previous } => match previous {
                Some(p) => sys.run("reg", &["add", key, "/v", name, "/t", &p.kind, "/d", &p.data, "/f"]).map(drop),
                None => sys.run("reg", &["delete", key, "/v", name, "/f"]).map(drop),
            },
            Change::PowerSetting { subgroup, setting, previous_ac, previous_dc } => {
                sys.run("powercfg", &["/setacvalueindex", "SCHEME_CURRENT", subgroup, setting, &previous_ac.to_string()])?;
                sys.run("powercfg", &["/setdcvalueindex", "SCHEME_CURRENT", subgroup, setting, &previous_dc.to_string()])?;
                sys.run("powercfg", &["/setactive", "SCHEME_CURRENT"]).map(drop)
            }
            Change::DevicePowerSaving { instance } => sys
                .powershell(&format!(
                    "Get-CimInstance -Namespace root\\wmi -ClassName MSPower_DeviceEnable | Where-Object {{ $_.InstanceName -eq {} }} | Set-CimInstance -Property @{{Enable=$true}}",
                    ps_quote(instance)
                ))
                .map(drop),
            Change::WingetPackage { id } => sys
                .run("winget", &["uninstall", "--id", id, "--exact", "--silent", "--accept-source-agreements", "--disable-interactivity"])
                .map(drop),
            Change::Program { name } => sys.powershell(&uninstall_program_script(name)).map(drop),
            Change::DriverPackage { published_name } => sys.run("pnputil", &["/delete-driver", published_name, "/uninstall", "/force"]).map(drop),
            Change::DeviceNode { hardware_id } => sys
                .powershell(&format!(
                    "Get-PnpDevice | Where-Object {{ $_.HardwareID -contains {} }} | ForEach-Object {{ pnputil /remove-device $_.InstanceId | Out-Null }}",
                    ps_quote(hardware_id)
                ))
                .map(drop),
            Change::TrustedPublisher { thumbprint } => sys
                .powershell(&format!("Get-ChildItem Cert:\\LocalMachine\\TrustedPublisher | Where-Object {{ $_.Thumbprint -eq {} }} | Remove-Item", ps_quote(thumbprint)))
                .map(drop),
            Change::TrustedPeople { thumbprint } => sys
                .powershell(&format!("Get-ChildItem Cert:\\LocalMachine\\TrustedPeople | Where-Object {{ $_.Thumbprint -eq {} }} | Remove-Item", ps_quote(thumbprint)))
                .map(drop),
            Change::AppxPackage { name } => sys
                .powershell(&format!(
                    "Get-AppxPackage -AllUsers -Name {n} | Remove-AppxPackage -AllUsers; if (Get-AppxPackage -AllUsers -Name {n}) {{ exit 1 }} else {{ exit 0 }}",
                    n = ps_quote(name)
                ))
                .map(drop),
            Change::CreatedFile { path } => {
                let _ = std::fs::remove_file(path);
                if let Some(d) = path.parent() {
                    let _ = std::fs::remove_dir(d);
                }
                Ok(())
            }
            Change::UfwRule { rule } => {
                let mut args = vec!["--force", "delete"];
                args.extend(rule.split_whitespace());
                sys.run("ufw", &args).map(drop)
            }
            Change::FirewalldPort { port } => {
                sys.run("firewall-cmd", &["--permanent", &format!("--remove-port={port}")])?;
                sys.run("firewall-cmd", &["--reload"]).map(drop)
            }
            Change::SystemdUnit { name } => {
                // Fermarlo può fallire (systemd non attivo): conta togliere l'avvio automatico.
                let _ = sys.run("systemctl", &["stop", name]);
                sys.run("systemctl", &["disable", name]).map(drop)
            }
            Change::LaunchdJob { plist } => {
                let p = plist.to_string_lossy();
                let _ = sys.run("launchctl", &["bootout", "system", &p]);
                std::fs::remove_file(plist).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).map_err(Into::into)
            }
            Change::ServiceOff { name, user: true, .. } => sys.run("systemctl", &["--global", "unmask", name]).map(drop),
            Change::ServiceOff { name, masked, was_enabled, was_active, .. } => {
                if *masked {
                    sys.run("systemctl", &["unmask", name])?;
                } else if *was_enabled {
                    sys.run("systemctl", &["enable", name])?;
                }
                if *was_active {
                    // Riavviarlo adesso può fallire (systemd non attivo): conta lo sblocco.
                    let _ = sys.run("systemctl", &["start", name]);
                }
                Ok(())
            }
            Change::DefaultTarget { previous } => sys.run("systemctl", &["set-default", previous]).map(drop),
        }
    }
}

/// Registro delle modifiche, salvato ad ogni voce (se l'installazione si
/// interrompe, quello che è stato fatto si può comunque annullare).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Journal {
    pub changes: Vec<Change>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl Journal {
    pub fn path_in(data_dir: &Path) -> PathBuf {
        data_dir.join("install-journal.json")
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = Self::path_in(data_dir);
        let mut j: Journal = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        j.path = Some(path);
        j
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn record(&mut self, c: Change) {
        if !self.changes.contains(&c) {
            self.changes.push(c);
        }
        self.save();
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            // Serve per ripristinare il sistema: mai a metà.
            if let Err(e) = crate::fsutil::write_atomic(p, &serde_json::to_vec_pretty(self).unwrap_or_default()) {
                tracing::warn!("registro delle modifiche non salvato ({}): {e}", p.display());
            }
        }
    }

    /// Annulla tutto in ordine inverso. Le voci che non si riescono ad
    /// annullare restano nel registro (si riprova alla prossima occasione)
    /// e vengono restituite con l'errore.
    pub fn revert_all(&mut self, sys: &dyn Sys) -> Vec<(Change, String)> {
        let mut failed = Vec::new();
        while let Some(c) = self.changes.pop() {
            if let Err(e) = c.revert(sys) {
                failed.push((c, e.to_string()));
            }
        }
        failed.reverse();
        self.changes = failed.iter().map(|(c, _)| c.clone()).collect();
        self.save();
        failed
    }

    /// Annulla, in ordine inverso, solo le voci scelte; le altre restano.
    pub fn revert_where(&mut self, sys: &dyn Sys, pick: impl Fn(&Change) -> bool) -> Vec<(Change, String)> {
        let mut failed = Vec::new();
        let mut kept = Vec::new();
        while let Some(c) = self.changes.pop() {
            if !pick(&c) {
                kept.push(c);
            } else if let Err(e) = c.revert(sys) {
                failed.push((c.clone(), e.to_string()));
                kept.push(c);
            }
        }
        kept.reverse();
        failed.reverse();
        self.changes = kept;
        self.save();
        failed
    }
}

// ------------------------------------------------------------ Windows

/// Percorsi dell'installazione su Windows.
#[derive(Debug, Clone)]
pub struct WinInstall {
    /// `C:\Program Files\LanUSB`.
    pub dir: PathBuf,
    pub role: Role,
    /// Principale: niente sospensione né ibernazione con l'alimentazione.
    pub keep_awake: bool,
    /// Reti VPN in più da cui accettare i collegamenti (WireGuard o altre),
    /// es. "10.8.0.0/24". Tailscale è già compresa.
    pub vpn_networks: Vec<String>,
    /// Porte e reti scelte nelle impostazioni del server.
    pub net: NetPorts,
}

/// Porte del server e da dove accettarle (pagina «Server» della GUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetPorts {
    pub control: u16,
    pub tunnel: u16,
    pub internet: u16,
    pub discovery: u16,
    /// Pagina per telefoni e tablet in HTTPS (0 = spenta).
    pub portal: u16,
    /// Da qualsiasi rete, non solo da rete locale, Tailscale e VPN.
    pub any_network: bool,
    /// USB/IP diretto (3240) aperto alla rete, senza tunnel cifrato.
    pub direct_usbip: bool,
}

impl Default for NetPorts {
    fn default() -> Self {
        Self { control: crate::CONTROL_PORT, tunnel: crate::TUNNEL_PORT, internet: crate::INTERNET_PORT, discovery: crate::DISCOVERY_PORT, portal: crate::PORTAL_PORT, any_network: false, direct_usbip: false }
    }
}

/// Indirizzi Tailscale (IPv4 CGNAT e IPv6): raggiungibili solo dai PC della
/// stessa rete Tailscale, accettati sempre come la rete locale.
/// Reti private (RFC 1918, link-local, IPv6 locali): mai raggiungibili da internet.
pub const PRIVATE_NETWORKS: &[&str] = &["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "fe80::/10", "fc00::/7"];

pub const TAILSCALE_NETWORKS: &[&str] = &["100.64.0.0/10", "fd7a:115c:a1e0::/48"];

/// Rete scritta come indirizzo o indirizzo/prefisso (IPv4 o IPv6).
pub fn valid_network(n: &str) -> bool {
    let (addr, prefix) = n.split_once('/').unwrap_or((n, ""));
    let Ok(ip) = addr.parse::<std::net::IpAddr>() else { return false };
    prefix.is_empty() || prefix.parse::<u8>().is_ok_and(|p| p <= if ip.is_ipv4() { 32 } else { 128 })
}

/// `remoteip=` delle regole del firewall: rete locale, Tailscale e le reti
/// VPN indicate.
pub fn firewall_remote(vpn_networks: &[String]) -> String {
    // «localsubnet» copre solo la sottorete della scheda: le reti private
    // (anche con più sottoreti instradate tra loro) contano come locali.
    let mut v = vec!["localsubnet".to_string()];
    v.extend(PRIVATE_NETWORKS.iter().map(|s| s.to_string()));
    v.extend(TAILSCALE_NETWORKS.iter().map(|s| s.to_string()));
    v.extend(vpn_networks.iter().map(|n| n.trim().to_string()).filter(|n| valid_network(n)));
    format!("remoteip={}", v.join(","))
}

impl WinInstall {
    pub fn exe(&self) -> String {
        self.file("lanusb.exe")
    }
    /// Variante senza finestra del terminale (attività e icone).
    pub fn exe_windowless(&self) -> String {
        self.file("lanusbw.exe")
    }

    /// Percorso Windows (separatore `\` anche quando il codice gira altrove).
    fn file(&self, name: &str) -> String {
        format!("{}\\{name}", self.dir.to_string_lossy().trim_end_matches(['\\', '/']))
    }
}

pub const FIREWALL_RULE: &str = "LanUSB";
/// Regola per la variante senza finestra (servizio e agente).
pub const FIREWALL_RULE_SERVICE: &str = "LanUSB servizio";
/// Regole per porte (valgono qualunque sia il programma che ascolta).
pub const FIREWALL_RULE_TCP: &str = "LanUSB porte TCP";
pub const FIREWALL_RULE_UDP: &str = "LanUSB porte UDP";
/// Principale: la porta USB/IP (3240) non si raggiunge dalla rete, solo dal
/// tunnel cifrato di LanUSB (che arriva da 127.0.0.1, non filtrato).
pub const FIREWALL_RULE_BLOCK_USBIP: &str = "LanUSB USB-IP solo tunnel";
pub const TASK_PATH: &str = "\\LanUSB\\";
/// Sottogruppo e impostazioni di sospensione/ibernazione (alias di powercfg).
pub const POWER_SUB_SLEEP: &str = "SUB_SLEEP";
pub const POWER_STANDBY: &str = "STANDBYIDLE";
pub const POWER_HIBERNATE: &str = "HIBERNATEIDLE";
/// Sospensione selettiva USB (sottogruppo e impostazione, GUID di Windows).
pub const POWER_SUB_USB: &str = "2a737441-1930-4402-8d77-b2bebba308a3";
pub const POWER_USB_SELECTIVE_SUSPEND: &str = "48e6b7a6-50f5-4782-a5d4-53bb8f07e226";

/// Toglie "Consenti al computer di spegnere il dispositivo" su hub e
/// dispositivi USB e sulle schede di rete fisiche; stampa quelli cambiati.
pub const DEVICE_POWER_SCRIPT: &str = r#"
$net = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | ForEach-Object { $_.PnPDeviceID.ToUpper() })
foreach ($d in Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue) {
  $id = $d.InstanceName.ToUpper()
  $isNet = $false
  foreach ($n in $net) { if ($n -and $id.StartsWith($n)) { $isNet = $true } }
  if ($d.Enable -and ($id.StartsWith('USB') -or $isNet)) {
    Set-CimInstance -InputObject $d -Property @{Enable=$false}
    $d.InstanceName
  }
}
"#;

/// Prerequisiti di terze parti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prereq {
    pub winget_id: &'static str,
    /// Parte del nome in "Programmi e funzionalità" per capire se c'è già.
    pub installed_name: &'static str,
    /// Installazione per tutto il PC (programmi "portatili" come ffmpeg:
    /// così il servizio di sistema li trova).
    pub machine_scope: bool,
    /// Installer incluso nel pacchetto di LanUSB (cartella `deps`), per
    /// installare senza Internet.
    pub bundled: Option<&'static str>,
}

/// Server USB/IP (principale).
pub const USBIPD_WIN: Prereq = Prereq { winget_id: "dorssel.usbipd-win", installed_name: "usbipd-win", machine_scope: false, bundled: Some("usbipd-win.msi") };
/// Client USB/IP (postazioni).
pub const USBIP_WIN2: Prereq = Prereq { winget_id: "vadimgrn.usbip-win2", installed_name: "usbip-win2", machine_scope: false, bundled: Some("usbip-win2.exe") };
/// Cattura video (webcam AutoShare, App remota) sul principale. Il
/// pacchetto di LanUSB lo include già (`ffmpeg.exe` accanto al programma).
pub const FFMPEG: Prereq = Prereq { winget_id: "Gyan.FFmpeg", installed_name: "ffmpeg", machine_scope: true, bundled: None };

/// Voce di «Programmi e funzionalità» che contiene `name`.
fn arp_lookup(name: &str) -> String {
    let cond = arp_patterns(name).iter().map(|p| format!("$_.DisplayName -like {}", ps_quote(p))).collect::<Vec<_>>().join(" -or ");
    format!(
        "$e = Get-ItemProperty HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*, HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\* -ErrorAction SilentlyContinue | Where-Object {{ {cond} }} | Select-Object -First 1"
    )
}

/// Come compare il programma in «Programmi e funzionalità». usbip-win2 si
/// chiama «USBip» (versione nel nome), da non confondere con usbipd-win.
fn arp_patterns(name: &str) -> Vec<String> {
    if name == USBIP_WIN2.installed_name {
        vec!["USBip".into(), "USBip *".into(), "*usbip-win2*".into()]
    } else {
        vec![format!("*{name}*")]
    }
}

/// `name` è tra i programmi installati (`display_names`: un nome per riga).
fn arp_installed(display_names: &str, name: &str) -> bool {
    display_names.lines().map(|l| l.trim().to_lowercase()).any(|l| {
        if name == USBIP_WIN2.installed_name {
            l == "usbip" || l.starts_with("usbip ") || l.contains("usbip-win2")
        } else {
            l.contains(&name.to_lowercase())
        }
    })
}

/// Parametri del client WebDAV di Windows (unità di rete).
pub const WEBCLIENT_PARAMS: &str = r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters";

/// Cartella dei programmi di Windows (`C:\Program Files`).
fn program_files() -> PathBuf {
    std::env::var_os("ProgramW6432").or_else(|| std::env::var_os("ProgramFiles")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"))
}

/// `usbip.exe` di usbip-win2: dalla versione 0.9.7.7 non è più nel PATH e
/// sta sempre in `C:\Program Files\USBip`.
pub fn usbip_win2_exe() -> PathBuf {
    let p = program_files().join("USBip").join("usbip.exe");
    if p.is_file() {
        return p;
    }
    // Installazioni vecchie con l'opzione «aggiungi al PATH».
    if let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            let c = d.join("usbip.exe");
            if c.is_file() {
                return c;
            }
        }
    }
    p
}

/// Disinstallazione silenziosa di un programma installato da LanUSB:
/// MSI con msiexec, gli altri con il loro disinstallatore. Per Inno Setup
/// (`unins000.exe`) sempre con i nostri parametri: la sua
/// QuietUninstallString (/SILENT) non toglie le finestre di messaggio e il
/// disinstallatore di usbip-win2 restava fermo fino al limite di 5 minuti.
fn uninstall_program_script(name: &str) -> String {
    format!(
        "{}\nif (-not $e) {{ exit 0 }}\n\
$log = Join-Path $env:TEMP ('lanusb-uninstall-' + ($e.DisplayName -replace '[^A-Za-z0-9]', '') + '.log')\n\
if ($e.PSChildName -match '^\\{{.*\\}}$' -and \"$($e.UninstallString)\" -match 'msiexec') {{ $p = Start-Process msiexec.exe -ArgumentList \"/x $($e.PSChildName) /qn /norestart /l* `\"$log`\"\" -PassThru }} \
else {{ $u = if (\"$($e.UninstallString)\" -notmatch 'unins\\d*\\.exe' -and $e.QuietUninstallString) {{ $e.QuietUninstallString }} else {{ \"$($e.UninstallString) /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG=`\"$log`\"\" }}; $p = Start-Process cmd.exe -ArgumentList \"/c `\"$u`\"\" -PassThru }}\n\
$null = $p.Handle # senza, ExitCode può restare vuoto\n\
# Mai fermi per sempre: dopo 5 minuti il disinstallatore (e quello che ha\n\
# lanciato) si chiude, la voce resta annotata e si riprova la prossima volta.\n\
if (-not $p.WaitForExit(300000)) {{ taskkill.exe /T /F /PID $p.Id | Out-Null; Get-Process -Name '_unins*', 'unins0*' -ErrorAction SilentlyContinue | Stop-Process -Force; throw \"nessuna risposta dopo 5 minuti (registro: $log)\" }}\n\
# Inno Setup: unins000.exe può finire prima della sua copia _unins.tmp.\n\
Get-Process -Name '_unins*' -ErrorAction SilentlyContinue | Wait-Process -Timeout 300 -ErrorAction SilentlyContinue\n\
$left = Get-Process -Name '_unins*' -ErrorAction SilentlyContinue; if ($left) {{ $left | Stop-Process -Force; throw \"nessuna risposta dopo 5 minuti (registro: $log)\" }}\n\
if ($p.ExitCode -notin 0, 3010, 1605) {{ throw \"uscita $($p.ExitCode) (registro: $log)\" }}",
        arp_lookup(name)
    )
}

/// Installa un prerequisito: dall'installer incluso in `deps_dir` se c'è
/// (senza Internet), altrimenti con winget. Annotato per toglierlo alla
/// disinstallazione.
pub fn install_prereq(sys: &dyn Sys, deps_dir: &Path, p: &Prereq) -> Result<Option<Change>> {
    if let Some(file) = p.bundled.map(|f| deps_dir.join(f)).filter(|f| f.is_file()) {
        let path = file.to_string_lossy().to_string();
        // Registro dell'installazione: se qualcosa va storto, il motivo
        // finisce nel messaggio (e nella Diagnostica).
        let log = std::env::temp_dir().join(format!("lanusb-{}.log", p.installed_name));
        let _ = std::fs::remove_file(&log);
        let r = if path.to_ascii_lowercase().ends_with(".msi") {
            sys.run("msiexec", &["/i", &path, "/qn", "/norestart", "/l*", &log.to_string_lossy()])
        } else {
            // Inno Setup (usbip-win2): senza l'icona «USBip» sul desktop.
            sys.run(&path, &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/SP-", "/MERGETASKS=!desktopicon", &format!("/LOG={}", log.display())])
        };
        match r {
            // 3010: installato, serve un riavvio.
            Err(crate::backend::BackendError::Failed { code: Some(3010), .. }) | Ok(_) => {}
            Err(crate::backend::BackendError::Failed { cmd, code, stderr }) => {
                let why = install_log_reason(&std::fs::read_to_string(&log).unwrap_or_default());
                // Installer che finisce il lavoro e poi si chiude male (visto
                // con usbip-win2 su Windows arm64: 0xC0000374 dopo «Need to
                // restart Windows? Yes»): il programma c'è, va annotato così
                // la disinstallazione lo toglie.
                if present_after_failure(sys, p) {
                    tracing::warn!("{}: l'installer è uscito con {code:?} ma il programma risulta installato; lo tengo ({why})", p.installed_name);
                    return Ok(Some(Change::Program { name: p.installed_name.into() }));
                }
                return Err(crate::backend::BackendError::Failed { cmd, code, stderr: [stderr, why].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join(" · ") });
            }
            Err(e) => return Err(e),
        }
        // usbip-win2: l'installer può uscire senza errori e senza installare.
        if p.installed_name == USBIP_WIN2.installed_name && cfg!(windows) && !cfg!(test) && !usbip_win2_exe().is_file() {
            let why = install_log_reason(&std::fs::read_to_string(&log).unwrap_or_default());
            return Err(crate::backend::BackendError::Failed {
                cmd: path,
                code: None,
                stderr: crate::tr!(format!("usbip-win2 non risulta installato ({}) {why}", usbip_win2_exe().display()), format!("usbip-win2 does not look installed ({}) {why}", usbip_win2_exe().display())),
            });
        }
        return Ok(Some(Change::Program { name: p.installed_name.into() }));
    }
    let mut args = vec!["install", "--id", p.winget_id, "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"];
    if p.machine_scope {
        args.extend(["--scope", "machine"]);
    }
    sys.run("winget", &args).map(|_| Some(Change::WingetPackage { id: p.winget_id.into() }))
}

/// Dopo un errore dell'installer: il programma risulta installato lo stesso?
fn present_after_failure(sys: &dyn Sys, p: &Prereq) -> bool {
    if p.installed_name == USBIP_WIN2.installed_name && cfg!(windows) && !cfg!(test) {
        return usbip_win2_exe().is_file();
    }
    sys.powershell(&format!("{}; if ($e) {{ 'presente' }}", arp_lookup(p.installed_name))).is_ok_and(|o| o.contains("presente"))
}

/// Le righe utili del registro di un'installazione (Inno Setup o MSI).
pub fn install_log_reason(log: &str) -> String {
    let keys = ["does not support", "error", "errore", "failed", "abort", "requires", "restart", "riavvi", "test-sign", "testsigning"];
    let mut lines: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && keys.iter().any(|k| l.to_lowercase().contains(k)))
        .collect();
    lines.dedup();
    let n = lines.len();
    lines[n.saturating_sub(4)..].join(" | ")
}

/// Valore "Indice impostazione corrente" di `powercfg /query`: gli ultimi
/// due esadecimali sono corrente alternata e batteria (vale in ogni lingua).
pub fn parse_powercfg_query(out: &str) -> Option<(u32, u32)> {
    let vals: Vec<u32> = out
        .lines()
        .filter_map(|l| {
            let (_, v) = l.rsplit_once(':')?;
            let v = v.trim().strip_prefix("0x")?;
            u32::from_str_radix(v, 16).ok()
        })
        .collect();
    let n = vals.len();
    (n >= 2).then(|| (vals[n - 2], vals[n - 1]))
}

/// Valore da `reg query KEY /v NAME`.
pub fn parse_reg_query(out: &str, name: &str) -> Option<RegData> {
    for line in out.lines() {
        let t = line.trim();
        let Some(rest) = t.strip_prefix(name) else { continue };
        let mut parts = rest.split_whitespace();
        let kind = parts.next()?;
        if !kind.starts_with("REG_") {
            continue;
        }
        let after_kind = rest.trim_start().strip_prefix(kind)?.trim();
        return Some(RegData { kind: kind.into(), data: after_kind.into() });
    }
    None
}

/// Nome pubblicato del driver dall'output di `pnputil /add-driver` (in
/// qualunque lingua: si cerca `oemNN.inf`).
pub fn parse_published_name(out: &str) -> Option<String> {
    out.split(|c: char| c.is_whitespace() || c == ':')
        .find(|w| {
            let w = w.to_ascii_lowercase();
            w.starts_with("oem") && w.ends_with(".inf") && w[3..w.len() - 4].chars().all(|c| c.is_ascii_digit()) && w.len() > 7
        })
        .map(str::to_string)
}

/// Esegue un'operazione e la annota solo se riuscita.
fn step(journal: &mut Journal, log: &mut Vec<String>, what: &str, r: Result<Option<Change>>) {
    match r {
        Ok(Some(c)) => {
            log.push(format!("✓ {}", c.describe_it()));
            journal.record(c);
        }
        Ok(None) => log.push(crate::tr!(format!("· {what}: già a posto"), format!("· {what}: already fine"))),
        Err(e) => log.push(format!("✗ {what}: {e}")),
    }
}

/// PowerShell: gli utenti del PC possono avviare l'attività (non fermarla né
/// cambiarla). Serve alla finestra di LanUSB per riaccendere il server di
/// questo PC se si è fermato, senza chiedere i permessi di amministratore.
pub fn task_users_can_start(path: &str, name: &str) -> String {
    format!(
        "try {{ $ts = New-Object -ComObject Schedule.Service; $ts.Connect(); $k = $ts.GetFolder({}).GetTask({}); $sd = $k.GetSecurityDescriptor(4); if ($sd -notlike '*(A;;GRGX;;;AU)*') {{ $k.SetSecurityDescriptor($sd + '(A;;GRGX;;;AU)', 0) }} }} catch {{}}",
        ps_quote(path.trim_end_matches('\\')),
        ps_quote(name)
    )
}

/// Firewall di Windows, ripetibile: lo chiama il setup e il servizio a ogni
/// avvio (le regole possono sparire o essere bloccate dopo l'installazione).
///
/// - una regola per ciascun programma LanUSB (riga di comando e servizio
///   senza finestra), con il percorso giusto anche dopo un cambio di cartella;
/// - una regola per porte (7340 e 7343 TCP, 7341-7342 UDP), che vale anche
///   se il programma che ascolta cambia nome o percorso;
/// - via le regole di BLOCCO che Windows crea per i nostri programmi quando
///   qualcuno risponde «Annulla» alla sua richiesta: valgono più di quelle
///   che permettono e chiudevano tutto senza avvisi;
/// - principale: USB/IP diretto (3240) chiuso dalla rete.
///
/// Valgono per ogni tipo di rete (nei laboratori la rete è spesso
/// «pubblica») ma solo dalla rete locale, da Tailscale e dalle reti VPN
/// indicate (--vpn-network).
pub fn windows_firewall(sys: &dyn Sys, inst: &WinInstall, journal: &mut Journal) -> Vec<String> {
    let mut log = Vec::new();
    let net = inst.net;
    let remote = if net.any_network { "remoteip=any".to_string() } else { firewall_remote(&inst.vpn_networks) };
    let exists = |rule: &str| sys.run("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={rule}")]).is_ok();
    for (rule, program) in [(FIREWALL_RULE, inst.exe()), (FIREWALL_RULE_SERVICE, inst.exe_windowless())] {
        let r = if exists(rule) {
            // Regola di prima: si aggiornano programma, reti e profili.
            let _ = sys.run("netsh", &["advfirewall", "firewall", "set", "rule", &format!("name={rule}"), "new", &format!("program={program}"), "enable=yes", "action=allow", "profile=any", &remote]);
            Ok(None)
        } else {
            sys.run("netsh", &["advfirewall", "firewall", "add", "rule", &format!("name={rule}"), "dir=in", "action=allow", &format!("program={program}"), "enable=yes", "profile=any", &remote])
                .map(|_| Some(Change::FirewallRule { name: rule.into() }))
        };
        step(journal, &mut log, rule, r);
    }
    let mut tcp = vec![net.control.to_string()];
    let mut udp = vec![crate::DISCOVERY_REPLY_PORT.to_string()];
    if inst.role.server() {
        tcp.push(net.tunnel.to_string());
        tcp.push(net.internet.to_string());
        if net.portal != 0 {
            tcp.push(net.portal.to_string());
        }
        udp.insert(0, net.discovery.to_string());
        if net.direct_usbip {
            tcp.push(crate::USBIP_PORT.to_string());
        }
    }
    tcp.dedup();
    for (rule, proto, ports) in [(FIREWALL_RULE_TCP, "TCP", tcp.join(",")), (FIREWALL_RULE_UDP, "UDP", udp.join(","))] {
        let r = if exists(rule) {
            let _ = sys.run("netsh", &["advfirewall", "firewall", "set", "rule", &format!("name={rule}"), "new", &format!("localport={ports}"), "enable=yes", "action=allow", "profile=any", &remote]);
            Ok(None)
        } else {
            sys.run("netsh", &["advfirewall", "firewall", "add", "rule", &format!("name={rule}"), "dir=in", "action=allow", &format!("protocol={proto}"), &format!("localport={ports}"), "enable=yes", "profile=any", &remote])
                .map(|_| Some(Change::FirewallRule { name: rule.into() }))
        };
        step(journal, &mut log, rule, r);
    }
    // Blocchi creati da Windows per i nostri programmi (mai i nostri).
    let script = format!(
        "$p = @({}, {}); $n = 0; Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | Where-Object {{ $p -contains $_.Program }} | Get-NetFirewallRule -ErrorAction SilentlyContinue | \
         Where-Object {{ $_.Direction -eq 'Inbound' -and $_.Action -eq 'Block' -and $_.DisplayName -notlike 'LanUSB*' }} | ForEach-Object {{ Remove-NetFirewallRule -Name $_.Name; $n++ }}; $n",
        ps_quote(&inst.exe()),
        ps_quote(&inst.exe_windowless())
    );
    match sys.powershell(&script).map(|o| o.trim().parse::<u32>().unwrap_or(0)) {
        Ok(0) | Err(_) => {}
        Ok(n) => log.push(crate::tr!(format!("✓ tolte {n} regole del firewall che bloccavano LanUSB"), format!("✓ removed {n} firewall rules blocking LanUSB"))),
    }
    // Principale: USB/IP diretto chiuso dalla rete (una regola di blocco
    // vale più delle regole che lo permettono, come quella di usbipd-win).
    if inst.role.server() && net.direct_usbip {
        // Scelto nelle impostazioni del server: USB/IP diretto aperto.
        if exists(FIREWALL_RULE_BLOCK_USBIP) && sys.run("netsh", &["advfirewall", "firewall", "delete", "rule", &format!("name={FIREWALL_RULE_BLOCK_USBIP}")]).is_ok() {
            log.push(crate::tr!("✓ USB/IP diretto aperto alla rete (impostazioni del server)", "✓ direct USB/IP open to the network (server settings)").to_string());
        }
    } else if inst.role.server() {
        let rule = FIREWALL_RULE_BLOCK_USBIP;
        let r = if exists(rule) {
            Ok(None)
        } else {
            sys.run(
                "netsh",
                &["advfirewall", "firewall", "add", "rule", &format!("name={rule}"), "dir=in", "action=block", "protocol=TCP", &format!("localport={}", crate::USBIP_PORT), "enable=yes", "profile=any"],
            )
            .map(|_| Some(Change::FirewallRule { name: rule.into() }))
        };
        step(journal, &mut log, rule, r);
    }
    log
}

/// Configura Windows dopo la copia dei file (lo lancia l'installer).
/// Restituisce il resoconto, riga per riga.
pub fn windows_setup(sys: &dyn Sys, inst: &WinInstall, journal: &mut Journal) -> Vec<String> {
    let mut log = Vec::new();

    // Prerequisiti USB/IP: si installano solo se mancano, e solo quelli
    // installati da noi si tolgono alla disinstallazione.
    let installed = sys
        .powershell("Get-ItemProperty HKLM:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*, HKLM:\\Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\* -ErrorAction SilentlyContinue | ForEach-Object { $_.DisplayName }")
        .unwrap_or_default();
    let mut prereqs = Vec::new();
    if inst.role.server() {
        prereqs.push(USBIPD_WIN);
        // ffmpeg è già accanto al programma nei pacchetti ufficiali.
        if !inst.dir.join("ffmpeg.exe").is_file() {
            prereqs.push(FFMPEG);
        }
    }
    if inst.role.client() {
        prereqs.push(USBIP_WIN2);
        // «Collega come unità»: Windows rifiuta di default i file oltre i
        // 50 MB nelle unità WebDAV. Si alza al massimo (4 GB), annotato.
        let what = crate::tr!("unità di rete: file fino a 4 GB", "network drives: files up to 4 GB");
        let before = journal.changes.len();
        match set_registry_value(sys, journal, WEBCLIENT_PARAMS, "FileSizeLimitInBytes", &RegData { kind: "REG_DWORD".into(), data: "0xffffffff".into() }) {
            Ok(()) if journal.changes.len() > before => log.push(format!("✓ {what}")),
            Ok(()) => log.push(crate::tr!(format!("· {what}: già a posto"), format!("· {what}: already fine"))),
            Err(e) => log.push(format!("✗ {what}: {e}")),
        }
    }
    // Schermo virtuale (App remote in modalità Nascosto): sul server, se il
    // driver è incluso e non c'è già.
    if inst.role.server() {
        if let Some((inf, nefcon)) = virtual_display_files(&inst.dir) {
            let what = crate::tr!("schermo virtuale", "virtual screen");
            let has = sys.powershell(&virtual_display_state_script()).map(|o| virtual_display_ok(&o)).unwrap_or(false);
            if has {
                log.push(crate::tr!(format!("· {what}: già presente"), format!("· {what}: already present")));
            } else {
                match install_virtual_display(sys, journal, &inf, &nefcon) {
                    Ok(()) => log.push(format!("✓ {what}")),
                    Err(e) => log.push(format!("✗ {what}: {e}")),
                }
            }
        }
    }
    // Menu breve di Windows 11: «Stampa con LanUSB» sulle foto (client).
    if inst.role.client() {
        shell_menu_setup(sys, &inst.dir, journal, &mut log);
    }
    for p in prereqs {
        // usbip-win2: conta che ci sia `usbip.exe`, non la voce in «Programmi»
        // (versioni vecchie o installazioni a metà la lasciano senza il programma).
        let present = if p.installed_name == USBIP_WIN2.installed_name && cfg!(windows) && !cfg!(test) { usbip_win2_exe().is_file() } else { arp_installed(&installed, p.installed_name) };
        let r = if present { Ok(None) } else { install_prereq(sys, &inst.dir.join("deps"), &p) };
        step(journal, &mut log, p.winget_id, r);
    }
    // Icona «USBip» messa sul desktop di tutti dall'installer di usbip-win2
    // nelle versioni prima della 0.3.12: solo se l'abbiamo installato noi.
    if cfg!(windows) && journal.changes.iter().any(|c| matches!(c, Change::Program { name } if name == USBIP_WIN2.installed_name)) {
        let public = std::env::var_os("PUBLIC").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
        let lnk = public.join("Desktop").join("USBip.lnk");
        if lnk.is_file() && std::fs::remove_file(&lnk).is_ok() {
            log.push(crate::tr!("✓ tolta l'icona «USBip» dal desktop", "✓ removed the “USBip” desktop icon").to_string());
        }
    }

    log.extend(windows_firewall(sys, inst, journal));

    // Microsoft Defender: eccezione per i soli eseguibili di LanUSB (la
    // cattura delle finestre e l'input da remoto insospettiscono gli
    // antivirus). Mai cartelle intere, mai disattivazioni.
    let current = sys.powershell("(Get-MpPreference).ExclusionProcess -join \"`n\"").ok();
    for exe in [inst.exe(), inst.exe_windowless()] {
        let r = match &current {
            None => Err(crate::backend::BackendError::Parse { cmd: "Get-MpPreference".into(), detail: crate::tr!("Microsoft Defender non disponibile (altro antivirus?)", "Microsoft Defender not available (another antivirus?)").into() }),
            Some(c) if c.lines().any(|l| l.trim().eq_ignore_ascii_case(&exe)) => Ok(None),
            Some(_) => sys.powershell(&format!("Add-MpPreference -ExclusionProcess {}", ps_quote(&exe))).map(|_| Some(Change::DefenderExclusion { process: exe.clone() })),
        };
        step(journal, &mut log, crate::tr!("eccezione antivirus", "antivirus exclusion"), r);
    }
    // Protezione ransomware (accesso alle cartelle controllato): senza,
    // Windows blocca LanUSB quando scrive in Documenti, Immagini, Desktop
    // (scansioni ricevute, icone dei programmi remoti, registrazioni).
    // Solo i nostri eseguibili, nella cartella di installazione.
    if current.is_some() {
        let allowed = sys.powershell("(Get-MpPreference).ControlledFolderAccessAllowedApplications -join \"`n\"").unwrap_or_default();
        let ffmpeg = PathBuf::from(inst.file("ffmpeg.exe"));
        let mut apps = vec![inst.exe(), inst.exe_windowless()];
        if ffmpeg.is_file() || cfg!(test) {
            apps.push(ffmpeg.to_string_lossy().into_owned());
        }
        for app in apps {
            let r = if allowed.lines().any(|l| l.trim().eq_ignore_ascii_case(&app)) {
                Ok(None)
            } else {
                sys.powershell(&format!("Add-MpPreference -ControlledFolderAccessAllowedApplications {}", ps_quote(&app))).map(|_| Some(Change::ControlledFolderApp { app: app.clone() }))
            };
            step(journal, &mut log, crate::tr!("protezione ransomware: programma ammesso", "ransomware protection: app allowed"), r);
        }
    }

    // Attività pianificate: il servizio parte all'avvio del PC (principale:
    // dispositivi e aggiornamenti; postazione: allineamento della versione
    // al principale); l'agente (icone, apertura dei programmi, avvisi)
    // all'accesso dell'utente e si rilancia da solo se si chiude.
    let mut tasks: Vec<(&str, String)> = Vec::new();
    {
        tasks.push((
            "Servizio",
            format!(
                "$a = New-ScheduledTaskAction -Execute {} -Argument 'service'; $t = New-ScheduledTaskTrigger -AtStartup; $p = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest; $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -StartWhenAvailable; Register-ScheduledTask -TaskPath {} -TaskName 'Servizio' -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null; {{SD}}; Start-ScheduledTask -TaskPath {} -TaskName 'Servizio'",
                ps_quote(&inst.exe_windowless()),
                ps_quote(TASK_PATH),
                ps_quote(TASK_PATH)
            )
            .replace("{SD}", &task_users_can_start(TASK_PATH, "Servizio")),
        ));
    }
    tasks.push((
        "Agente",
        format!(
            "$a = New-ScheduledTaskAction -Execute {} -Argument 'agent'; $t = New-ScheduledTaskTrigger -AtLogOn; $t.Repetition = (New-ScheduledTaskTrigger -Once -At (Get-Date) -RepetitionInterval (New-TimeSpan -Minutes 1)).Repetition; $p = New-ScheduledTaskPrincipal -GroupId 'S-1-5-32-545' -RunLevel Limited; $s = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -RestartCount 999 -RestartInterval (New-TimeSpan -Minutes 1) -MultipleInstances IgnoreNew; Register-ScheduledTask -TaskPath {} -TaskName 'Agente' -Action $a -Trigger $t -Principal $p -Settings $s -Force | Out-Null",
            ps_quote(&inst.exe_windowless()),
            ps_quote(TASK_PATH)
        ),
    ));
    for (name, script) in tasks {
        let r = sys.powershell(&script).map(|_| Some(Change::ScheduledTask { path: TASK_PATH.into(), name: name.into() }));
        step(journal, &mut log, &crate::tr!(format!("attività {name}"), format!("task {name}")), r);
    }

    // Principale: le porte USB e le schede di rete non si spengono per
    // risparmiare energia (i dispositivi condivisi sparirebbero alle
    // postazioni). Mentre un dispositivo è condiviso il servizio blocca
    // anche la sospensione (vedi `power`); con `keep_awake` il PC non va
    // mai in sospensione né in ibernazione con l'alimentazione collegata.
    // Valori di prima annotati.
    if inst.role.server() {
        match sys.powershell(DEVICE_POWER_SCRIPT) {
            Ok(out) => {
                let changed: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
                if changed.is_empty() {
                    log.push(crate::tr!("· risparmio energetico di USB e rete: già a posto", "· power saving of USB and network: already fine").into());
                }
                for inst_name in changed {
                    step(journal, &mut log, crate::tr!("risparmio energetico", "power saving"), Ok(Some(Change::DevicePowerSaving { instance: inst_name.into() })));
                }
            }
            Err(e) => log.push(crate::tr!(format!("✗ risparmio energetico di USB e rete: {e}"), format!("✗ power saving of USB and network: {e}"))),
        }
    }
    let mut power: Vec<(&str, &str)> = Vec::new();
    if inst.role.server() {
        power.push((POWER_SUB_USB, POWER_USB_SELECTIVE_SUSPEND));
        if inst.keep_awake {
            power.push((POWER_SUB_SLEEP, POWER_STANDBY));
            power.push((POWER_SUB_SLEEP, POWER_HIBERNATE));
        }
    }
    {
        for (sub, setting) in power {
            let r = sys.run("powercfg", &["/query", "SCHEME_CURRENT", sub, setting]).and_then(|out| {
                let (ac, dc) = parse_powercfg_query(&out).ok_or_else(|| crate::backend::BackendError::Parse { cmd: "powercfg".into(), detail: out.lines().last().unwrap_or("").into() })?;
                if ac == 0 {
                    return Ok(None);
                }
                sys.run("powercfg", &["/setacvalueindex", "SCHEME_CURRENT", sub, setting, "0"])?;
                sys.run("powercfg", &["/setactive", "SCHEME_CURRENT"])?;
                Ok(Some(Change::PowerSetting { subgroup: sub.into(), setting: setting.into(), previous_ac: ac, previous_dc: dc }))
            });
            step(journal, &mut log, setting, r);
        }
    }
    log
}

/// Scrive un valore del registro annotando quello di prima.
pub fn set_registry_value(sys: &dyn Sys, journal: &mut Journal, key: &str, name: &str, new: &RegData) -> Result<()> {
    let previous = sys.run("reg", &["query", key, "/v", name]).ok().and_then(|o| parse_reg_query(&o, name));
    if previous.as_ref() == Some(new) {
        return Ok(());
    }
    sys.run("reg", &["add", key, "/v", name, "/t", &new.kind, "/d", &new.data, "/f"])?;
    journal.record(Change::RegistryValue { key: key.into(), name: name.into(), previous });
    Ok(())
}

/// Driver dello schermo virtuale (Virtual Display Driver, firmato, MIT):
/// aggiunge il pacchetto e crea il dispositivo, annotando entrambi.
/// `nefcon` è lo strumento (firmato) per creare il dispositivo software.
pub fn install_virtual_display(sys: &dyn Sys, journal: &mut Journal, inf: &Path, nefcon: &Path) -> Result<()> {
    const HWID: &str = "Root\\MttVDD";
    // Il driver è firmato (SignPath) ma non da Microsoft: se il firmatario
    // non è tra gli editori attendibili Windows chiede conferma con una
    // finestra, e senza nessuno davanti (installazione silenziosa,
    // servizio) pnputil resta fermo per sempre.
    if let Some(cat) = std::fs::read_dir(inf.parent().unwrap_or(Path::new("."))).ok().and_then(|d| {
        d.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("cat")))
    }) {
        let added = sys.powershell(&trust_signer_script(&cat))?;
        if let Some(t) = added.trim().strip_prefix("added ") {
            journal.record(Change::TrustedPublisher { thumbprint: t.trim().to_string() });
        }
    }
    let present = sys.powershell(&format!("@(Get-PnpDevice | Where-Object {{ $_.HardwareID -contains {} }}).Count", ps_quote(HWID)))?;
    // Le versioni recenti del driver leggono le impostazioni (quanti
    // schermi, risoluzioni) da C:\VirtualDisplayDriver.
    if let (Some(src), true) = (inf.parent().map(|d| d.join("vdd_settings.xml")).filter(|p| p.is_file()), cfg!(windows) && !cfg!(test)) {
        let dir = PathBuf::from(std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()) + "\\VirtualDisplayDriver");
        let dest = dir.join("vdd_settings.xml");
        // Un file di un altro programma con zero schermi: il driver parte ma
        // non compare niente. Si tiene il resto e se ne chiede uno.
        if let Some(t) = std::fs::read_to_string(&dest).ok().and_then(|t| one_virtual_monitor(&t)) {
            std::fs::write(&dest, t)?;
        }
        if !dest.is_file() {
            std::fs::create_dir_all(&dir)?;
            std::fs::copy(&src, &dest)?;
            journal.record(Change::CreatedFile { path: dest });
        }
    }
    // Prima il dispositivo, poi il driver: `pnputil /install` lo lega ai
    // dispositivi che ci sono già. Al contrario (0.3.7 e prima) il driver
    // finiva solo nell'archivio e il dispositivo creato dopo restava
    // «sconosciuto», senza schermo.
    if present.trim() == "0" {
        sys.run_limited(&nefcon.to_string_lossy(), &["--create-device-node", "--hardware-id", HWID, "--class-name", "Display", "--class-guid", "4d36e968-e325-11ce-bfc1-08002be10318"], 180)?;
        journal.record(Change::DeviceNode { hardware_id: HWID.into() });
    }
    // 259: il driver c'è già ed è aggiornato (chi ripete «Installa»); 3010 e
    // 1641: fatto, serve un riavvio. Fino alla 0.4.5 il 259 passava per un
    // errore e ci si fermava qui, senza mai dire a Windows di usare lo schermo.
    let out = sys.run_codes("pnputil", &["/add-driver", &inf.to_string_lossy(), "/install"], 180, &[259, 3010, 1641])?;
    if let Some(name) = parse_published_name(&out) {
        journal.record(Change::DriverPackage { published_name: name });
    }
    // Verifica: il dispositivo deve funzionare, altrimenti si dice perché.
    let state = sys.powershell(&virtual_display_state_script()).unwrap_or_default();
    if virtual_display_ok(&state) {
        return Ok(());
    }
    // Driver già nell'archivio ma non legato: si riprova sul dispositivo.
    let _ = sys.run_limited("pnputil", &["/scan-devices"], 120);
    let _ = sys.run_limited(&nefcon.to_string_lossy(), &["--install-driver", "--inf-path", &inf.to_string_lossy()], 180);
    // Disattivato o fermo dopo un errore: spento e riacceso.
    let _ = sys.powershell(RESTART_VIRTUAL_DISPLAY);
    let state = sys.powershell(&virtual_display_state_script()).unwrap_or_default();
    if virtual_display_ok(&state) || cfg!(test) {
        return Ok(());
    }
    Err(crate::backend::BackendError::Unavailable(crate::tr!(
        format!("il dispositivo dello schermo virtuale non funziona ({}): riavvia il PC e riprova; se resta così, in Gestione dispositivi → Schede video → «Virtual Display Driver» guarda il messaggio di errore", state.trim()),
        format!("the virtual screen device does not work ({}): restart the PC and try again; if it stays like this, see the error in Device Manager → Display adapters → “Virtual Display Driver”", state.trim())
    )))
}

/// Spegne e riaccende il dispositivo dello schermo virtuale: rilegge le
/// impostazioni e ripresenta il monitor a Windows.
pub const RESTART_VIRTUAL_DISPLAY: &str = "$d = @(Get-PnpDevice -PresentOnly | Where-Object { $_.HardwareID -contains 'Root\\MttVDD' }); \
     $d | Disable-PnpDevice -Confirm:$false -ErrorAction SilentlyContinue; Start-Sleep -Seconds 1; $d | Enable-PnpDevice -Confirm:$false -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2";

/// Spegne o riaccende lo schermo virtuale (dispositivo disattivato in
/// Gestione dispositivi) senza disinstallare niente: da spento Windows non lo
/// vede proprio. Servono i permessi di amministratore. `false`: non c'è.
pub fn set_virtual_display(sys: &dyn Sys, on: bool) -> Result<bool> {
    let verb = if on { "Enable-PnpDevice" } else { "Disable-PnpDevice" };
    let out = sys.powershell(&format!(
        "$d = @(Get-PnpDevice -PresentOnly | Where-Object {{ $_.HardwareID -contains 'Root\\MttVDD' }}); if ($d.Count -eq 0) {{ 'none' }} else {{ $d | {verb} -Confirm:$false -ErrorAction Stop; 'done' }}"
    ))?;
    Ok(out.trim() != "none")
}

/// Lo schermo virtuale l'ha installato LanUSB? Uno di un altro programma
/// (stesso driver) si lascia stare.
pub fn virtual_display_is_ours(data_dir: &Path) -> bool {
    match std::fs::read_to_string(Journal::path_in(data_dir)) {
        Ok(t) => t.contains("MttVDD"),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Impostazioni del driver con `<count>0</count>`: le stesse con uno schermo.
fn one_virtual_monitor(xml: &str) -> Option<String> {
    let (a, rest) = xml.split_once("<count>")?;
    let (n, b) = rest.split_once("</count>")?;
    (n.trim() == "0").then(|| format!("{a}<count>1</count>{b}"))
}

/// Stato del dispositivo dello schermo virtuale: «OK», «Error 28», «none».
pub fn virtual_display_state_script() -> String {
    "$d = @(Get-PnpDevice -PresentOnly | Where-Object { $_.HardwareID -contains 'Root\\MttVDD' }); \
     if ($d.Count -eq 0) { 'none' } else { $d | ForEach-Object { $p = (Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName 'DEVPKEY_Device_ProblemCode' -ErrorAction SilentlyContinue).Data; \"$($_.Status) $p\" } }"
        .to_string()
}

/// Almeno un dispositivo dello schermo virtuale funziona.
pub fn virtual_display_ok(state: &str) -> bool {
    state.lines().any(|l| l.split_whitespace().next() == Some("OK"))
}

/// Script PowerShell che aggiunge agli editori attendibili del computer chi
/// ha firmato `cat`; scrive `added <impronta>` se l'ha aggiunto.
fn trust_signer_script(cat: &Path) -> String {
    format!(
        "Add-Type -AssemblyName System.Security; $m = New-Object System.Security.Cryptography.Pkcs.SignedCms; \
         $m.Decode([System.IO.File]::ReadAllBytes({})); $c = $m.SignerInfos[0].Certificate; \
         if ($c) {{ $s = New-Object System.Security.Cryptography.X509Certificates.X509Store('TrustedPublisher','LocalMachine'); $s.Open('ReadWrite'); \
         if ($s.Certificates.Find('FindByThumbprint', $c.Thumbprint, $false).Count -eq 0) {{ $s.Add($c); 'added ' + $c.Thumbprint }}; $s.Close() }}",
        ps_quote(&cat.to_string_lossy())
    )
}

/// Nome del pacchetto del menu di Windows 11 (AppxManifest.xml).
pub const SHELL_PACKAGE: &str = "LanUSB.Menu";

/// Pacchetto e certificato del menu di Windows 11, se inclusi
/// (`shell\LanUSB-menu.msix`, `shell\LanUSB-menu.cer`, `lanusb_shell.dll`).
pub fn shell_menu_files(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let msix = dir.join("shell").join("LanUSB-menu.msix");
    let cer = dir.join("shell").join("LanUSB-menu.cer");
    (msix.is_file() && cer.is_file() && dir.join("lanusb_shell.dll").is_file()).then_some((msix, cer))
}

/// Versione del pacchetto (quattro numeri) di questa versione di LanUSB.
fn shell_package_version() -> String {
    let mut v: Vec<&str> = env!("CARGO_PKG_VERSION").split(['.', '-', '+']).take(3).collect();
    v.resize(3, "0");
    format!("{}.0", v.join("."))
}

/// Numero di build di Windows, dal registro: avviare PowerShell per saperlo
/// costava mezzo secondo a ogni avvio dell'agente.
#[cfg(windows)]
fn windows_build() -> Option<u32> {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn windows_11(sys: &dyn Sys) -> bool {
    #[cfg(all(windows, not(test)))]
    if let Some(b) = windows_build() {
        return b >= 22000;
    }
    sys.powershell("[Environment]::OSVersion.Version.Build").ok().and_then(|o| o.trim().parse::<u32>().ok()).is_some_and(|b| b >= 22000)
}

/// Registra il pacchetto per l'utente che esegue (`true` se l'ha fatto
/// adesso, `false` se c'era già in questa versione o più nuova).
fn register_shell_package(sys: &dyn Sys, msix: &Path, dir: &Path) -> Result<bool> {
    let out = sys.powershell(&format!(
        "$p = Get-AppxPackage -Name {n}; if ($p -and [version]$p.Version -ge [version]{v}) {{ 'present' }} else {{ Add-AppxPackage -Path {m} -ExternalLocation {d}; 'added' }}",
        n = ps_quote(SHELL_PACKAGE),
        v = ps_quote(&shell_package_version()),
        m = ps_quote(&msix.to_string_lossy()),
        d = ps_quote(&dir.to_string_lossy()),
    ))?;
    Ok(out.trim().ends_with("added"))
}

/// Setup: certificato del pacchetto tra le «Persone attendibili»,
/// annotato insieme al pacchetto (che ogni utente registra per sé solo se
/// sceglie «Stampa con LanUSB» nelle Impostazioni; la disinstallazione lo
/// toglie a tutti). I certificati delle versioni precedenti, annotati da
/// noi, si tolgono.
fn shell_menu_setup(sys: &dyn Sys, dir: &Path, journal: &mut Journal, log: &mut Vec<String>) {
    let Some((msix, cer)) = shell_menu_files(dir) else { return };
    let what = crate::tr!("menu di Windows 11", "Windows 11 menu");
    if !windows_11(sys) {
        log.push(crate::tr!(format!("· {what}: non serve (Windows 10)"), format!("· {what}: not needed (Windows 10)")));
        return;
    }
    let script = format!(
        "$c = New-Object System.Security.Cryptography.X509Certificates.X509Certificate2({}); \
         $s = New-Object System.Security.Cryptography.X509Certificates.X509Store('TrustedPeople','LocalMachine'); $s.Open('ReadWrite'); \
         if ($s.Certificates.Find('FindByThumbprint', $c.Thumbprint, $false).Count -eq 0) {{ $s.Add($c); 'added ' + $c.Thumbprint }} else {{ 'present ' + $c.Thumbprint }}; $s.Close()",
        ps_quote(&cer.to_string_lossy())
    );
    let current = match sys.powershell(&script) {
        Ok(out) => {
            let out = out.trim().to_string();
            if let Some(t) = out.strip_prefix("added ") {
                journal.record(Change::TrustedPeople { thumbprint: t.trim().to_string() });
            }
            out.split_whitespace().nth(1).unwrap_or_default().to_string()
        }
        Err(e) => {
            log.push(format!("✗ {what}: {e}"));
            return;
        }
    };
    let _ = msix;
    journal.record(Change::AppxPackage { name: SHELL_PACKAGE.into() });
    log.push(crate::tr!(format!("✓ {what} (si attiva per ogni utente dalle Impostazioni)"), format!("✓ {what} (each user turns it on in Settings)")));
    let old: Vec<Change> = journal.changes.iter().filter(|c| matches!(c, Change::TrustedPeople { thumbprint } if !thumbprint.eq_ignore_ascii_case(&current))).cloned().collect();
    for c in old {
        if c.revert(sys).is_ok() {
            journal.changes.retain(|x| x != &c);
        }
    }
    journal.save();
}

/// Il menu di Windows 11 si può usare qui: file inclusi e Windows 11.
pub fn shell_menu_available(sys: &dyn Sys, dir: &Path) -> bool {
    shell_menu_files(dir).is_some() && windows_11(sys)
}

/// Menu di Windows 11 per l'utente che ha aperto la sessione (l'agente lo
/// chiama all'accesso): il setup lo registra solo per chi installa.
/// Non chiede permessi da amministratore: il certificato c'è già.
pub fn register_shell_menu_for_user(sys: &dyn Sys, dir: &Path) -> Result<bool> {
    let Some((msix, _)) = shell_menu_files(dir) else { return Ok(false) };
    if !windows_11(sys) {
        return Ok(false);
    }
    register_shell_package(sys, &msix, dir)
}

/// Toglie il menu di Windows 11 per l'utente della sessione (nessun
/// permesso da amministratore).
pub fn unregister_shell_menu_for_user(sys: &dyn Sys) -> Result<()> {
    if !windows_11(sys) {
        return Ok(());
    }
    sys.powershell(&format!("Get-AppxPackage -Name {n} | Remove-AppxPackage", n = ps_quote(SHELL_PACKAGE))).map(drop)
}

/// File del driver dello schermo virtuale incluso in LanUSB (cartella `vdd`).
pub fn virtual_display_files(dir: &Path) -> Option<(PathBuf, PathBuf)> {
    let vdd = dir.join("vdd");
    let inf = std::fs::read_dir(&vdd).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("inf")))?;
    let nefcon = vdd.join("nefconc.exe");
    nefcon.is_file().then_some((inf, nefcon))
}

// ------------------------------------------------------------ Debian

/// Porte di LanUSB nel firewall di Linux (solo se ufw o firewalld sono
/// attivi: Debian di base non ne ha).
pub fn linux_firewall(sys: &dyn Sys, role: &Role, net: &NetPorts, journal: &mut Journal) -> Vec<String> {
    let mut log = Vec::new();
    // Firewall: solo se ufw o firewalld sono attivi (Debian di base non ne ha).
    let ufw_active = sys.run("ufw", &["status"]).map(|o| o.to_lowercase().contains("active") && !o.to_lowercase().contains("inactive")).unwrap_or(false);
    let firewalld_active = sys.run("firewall-cmd", &["--state"]).map(|o| o.trim() == "running").unwrap_or(false);
    let mut ports = vec![format!("{}/tcp", net.control)];
    if role.server() {
        // USB/IP solo dal tunnel cifrato: la 3240 resta chiusa (salvo
        // scelta diversa nelle impostazioni del server).
        ports.push(format!("{}/tcp", net.tunnel));
        // Internet del server per le postazioni (AutoShare Wi‑Fi).
        ports.push(format!("{}/tcp", net.internet));
        if net.portal != 0 {
            ports.push(format!("{}/tcp", net.portal));
        }
        ports.push(format!("{}/udp", net.discovery));
        if net.direct_usbip {
            ports.push(format!("{}/tcp", crate::USBIP_PORT));
        }
    }
    if role.client() {
        // Risposte alla ricerca dei principali.
        ports.push(format!("{}/udp", crate::DISCOVERY_REPLY_PORT));
    }
    for port in ports {
        if ufw_active {
            let rule = format!("allow {port}");
            let r = sys.run("ufw", &["allow", &port, "comment", "LanUSB"]).map(|_| Some(Change::UfwRule { rule }));
            step(journal, &mut log, &port, r);
        } else if firewalld_active {
            let r = sys
                .run("firewall-cmd", &["--permanent", &format!("--add-port={port}")])
                .and_then(|_| sys.run("firewall-cmd", &["--reload"]))
                .map(|_| Some(Change::FirewalldPort { port: port.clone() }));
            step(journal, &mut log, &port, r);
        }
    }
    log
}

/// Configura Debian dopo l'installazione del pacchetto (`postinst`).
pub fn linux_setup(sys: &dyn Sys, role: &Role, net: &NetPorts, journal: &mut Journal) -> Vec<String> {
    let mut log = linux_firewall(sys, role, net, journal);
    // Servizio LanUSB (principale: dispositivi e aggiornamenti; postazione:
    // allineamento della versione) e demone USB/IP del kernel (principale).
    let mut units = vec!["lanusb.service"];
    if role.server() {
        units.insert(0, "lanusb-usbipd.service");
    }
    for u in units {
        // Prima l'avvio automatico (annotato), poi l'avvio adesso: se systemd
        // non è attivo il secondo fallisce ma il primo va comunque annullato.
        let r = sys.run("systemctl", &["enable", u]).map(|_| Some(Change::SystemdUnit { name: u.into() }));
        step(journal, &mut log, u, r);
        // «restart»: se il ruolo è cambiato, il servizio riparte con quello nuovo.
        if let Err(e) = sys.run("systemctl", &["restart", u]) {
            log.push(crate::tr!(format!("· {u}: si avvierà al prossimo avvio ({e})"), format!("· {u}: will start at the next boot ({e})")));
        }
    }
    log
}

// ------------------------------------------------------------ solo server

/// Servizi di Debian che su un PC usato solo come server LanUSB consumano
/// processore, memoria o disco senza servire: aggiornamenti dei programmi
/// in background (non quelli di sicurezza), firmware, modem, ricerca di
/// stampanti in rete, indicizzazione dei file e simili. Si bloccano solo
/// se ci sono; restano stampa (CUPS), rete, Bluetooth, accesso remoto e
/// aggiornamenti di sicurezza.
pub const SERVER_ONLY_SYSTEM: &[&str] = &[
    "packagekit.service",
    "fwupd.service",
    "fwupd-refresh.timer",
    "ModemManager.service",
    "cups-browsed.service",
    "geoclue.service",
    "kerneloops.service",
    "whoopsie.service",
    "apport.service",
    "motion.service",
    "man-db.timer",
    "plocate-updatedb.timer",
    "mlocate.timer",
    "e2scrub_all.timer",
];

/// Programmi delle sessioni degli utenti (desktop GNOME): indicizzazione
/// dei file (Tracker, LocalSearch) e calendario/rubrica di Evolution.
pub const SERVER_ONLY_USER: &[&str] = &[
    "localsearch-3.service",
    "localsearch-control-3.service",
    "localsearch-writeback-3.service",
    "tracker-miner-fs-3.service",
    "tracker-miner-fs-control-3.service",
    "tracker-extract-3.service",
    "tracker-writeback-3.service",
    "tracker-miner-rss-3.service",
    "evolution-source-registry.service",
    "evolution-calendar-factory.service",
    "evolution-addressbook-factory.service",
];

/// `systemctl show -p ...`: «Chiave=valore» per riga.
fn unit_props(sys: &dyn Sys, name: &str) -> std::collections::HashMap<String, String> {
    let out = sys.run("systemctl", &["show", name, "-p", "LoadState", "-p", "UnitFileState", "-p", "ActiveState"]).unwrap_or_default();
    out.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

/// Programma delle sessioni installato e non bloccato (`show` non va con
/// `--global`: si guarda l'elenco dei file dei servizi).
fn user_unit_present(sys: &dyn Sys, name: &str) -> bool {
    let out = sys.run("systemctl", &["--global", "list-unit-files", "--no-legend", name]).unwrap_or_default();
    out.lines().any(|l| {
        let mut w = l.split_whitespace();
        w.next() == Some(name) && w.next().is_some_and(|state| state != "masked")
    })
}

/// Utenti con una sessione aperta (`loginctl list-users`), per fermare
/// subito i programmi bloccati e non solo dal prossimo accesso.
fn logged_in_users(sys: &dyn Sys) -> Vec<String> {
    let out = sys.run("loginctl", &["list-users", "--no-legend"]).unwrap_or_default();
    out.lines().filter_map(|l| l.split_whitespace().nth(1)).filter(|u| *u != "gdm" && *u != "Debian-gdm").map(str::to_string).collect()
}

/// «Solo server»: spegne i servizi superflui annotandoli (si riaccendono
/// con [`server_only_off`] o disinstallando). Con `no_desktop` dal prossimo
/// avvio il PC parte senza desktop (solo terminale e accesso remoto).
pub fn server_only_on(sys: &dyn Sys, journal: &mut Journal, no_desktop: bool) -> Vec<String> {
    let mut log = Vec::new();
    for &name in SERVER_ONLY_SYSTEM {
        let p = unit_props(sys, name);
        let get = |k: &str| p.get(k).map(String::as_str).unwrap_or("");
        // Non installato, o già bloccato da qualcuno (non lo sblocchiamo noi).
        if get("LoadState") != "loaded" {
            continue;
        }
        let was_enabled = get("UnitFileState").starts_with("enabled");
        let was_active = matches!(get("ActiveState"), "active" | "activating" | "reloading");
        // Bloccato: nemmeno gli altri programmi lo riavviano (packagekit,
        // fwupd e ModemManager partono a richiesta). Se il file del servizio
        // è stato scritto a mano in /etc non si può: tolto dall'avvio.
        let r = match sys.run("systemctl", &["mask", "--now", name]) {
            Ok(_) => Ok(Some(Change::ServiceOff { name: name.into(), user: false, masked: true, was_enabled, was_active })),
            Err(_) => sys
                .run("systemctl", &["disable", "--now", name])
                .map(|_| Some(Change::ServiceOff { name: name.into(), user: false, masked: false, was_enabled, was_active })),
        };
        step(journal, &mut log, name, r);
    }
    let mut user_units = Vec::new();
    for &name in SERVER_ONLY_USER {
        if !user_unit_present(sys, name) {
            continue;
        }
        let r = sys
            .run("systemctl", &["--global", "mask", name])
            .map(|_| Some(Change::ServiceOff { name: name.into(), user: true, masked: true, was_enabled: false, was_active: false }));
        if r.is_ok() {
            user_units.push(name);
        }
        step(journal, &mut log, name, r);
    }
    if !user_units.is_empty() {
        for u in logged_in_users(sys) {
            let mut args = vec!["--user".to_string(), format!("--machine={u}@"), "stop".into()];
            args.extend(user_units.iter().map(|s| s.to_string()));
            let _ = sys.run("systemctl", &args.iter().map(String::as_str).collect::<Vec<_>>());
        }
    }
    if no_desktop {
        let previous = sys.run("systemctl", &["get-default"]).unwrap_or_default().trim().to_string();
        if previous == "multi-user.target" {
            log.push(crate::tr!("· avvio senza desktop: già così", "· start-up without desktop: already so").into());
        } else {
            let previous = if previous.is_empty() { "graphical.target".to_string() } else { previous };
            let r = sys.run("systemctl", &["set-default", "multi-user.target"]).map(|_| Some(Change::DefaultTarget { previous }));
            step(journal, &mut log, "multi-user.target", r);
            log.push(crate::tr!(
                "  dal prossimo avvio niente desktop: si entra dal terminale (Ctrl+Alt+F2) o in SSH; per il desktop una volta sola: sudo systemctl start gdm",
                "  from the next start-up no desktop: sign in from the console (Ctrl+Alt+F2) or SSH; for the desktop once: sudo systemctl start gdm"
            )
            .into());
        }
    }
    log
}

/// Annulla «solo server»: riaccende quello che aveva spento.
pub fn server_only_off(sys: &dyn Sys, journal: &mut Journal) -> Vec<(Change, String)> {
    journal.revert_where(sys, Change::is_server_only)
}

// ------------------------------------------------------------ pulizia

/// Cartelle di dati per utente lasciate da LanUSB (icone, manifesto,
/// impostazioni della app), per tutti gli utenti del PC.
pub fn per_user_data_dirs(users_root: &Path, platform: crate::shortcuts::Platform) -> Vec<PathBuf> {
    use crate::shortcuts::Platform::*;
    let rel: &[&str] = match platform {
        Windows => &["AppData\\Local\\LanUSB", "AppData\\Roaming\\LanUSB", "AppData\\Roaming\\Microsoft\\Windows\\Start Menu\\Programs\\LanUSB"],
        Linux => &[".local/share/lanusb", ".local/state/lanusb", ".config/lanusb", ".cache/lanusb"],
        MacOs => &["Library/Application Support/LanUSB", "Library/Caches/LanUSB", "Library/Logs/LanUSB", "Library/Preferences/local.lanusb.plist", "Applications/LanUSB"],
    };
    let Ok(rd) = std::fs::read_dir(users_root) else { return vec![] };
    let mut out = Vec::new();
    for home in rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        for r in rel {
            let p = home.join(r);
            if p.exists() {
                out.push(p);
            }
        }
    }
    out
}

/// Icone create da LanUSB fuori dalle sue cartelle (desktop), lette dai
/// manifesti di tutti gli utenti.
pub fn shortcut_files_from_manifests(manifests: &[PathBuf]) -> Vec<PathBuf> {
    manifests
        .iter()
        .flat_map(|m| crate::shortcuts::Manifest::load(m).entries.into_values().flat_map(|e| e.files))
        .filter(|p| p.exists())
        .collect()
}

/// Il percorso vero di un'unità di rete (`Z:`), dalle unità collegate da chi
/// usa questo PC: un servizio non le vede.
#[cfg(windows)]
pub fn mapped_drive(letter: char) -> Option<String> {
    let users = winreg::RegKey::predef(winreg::enums::HKEY_USERS);
    let found = users.enum_keys().flatten().filter(|k| k.starts_with("S-1-5-21")).find_map(|k| users.open_subkey(format!(r"{k}\Network\{letter}")).ok()?.get_value::<String, _>("RemotePath").ok());
    found.filter(|p| p.starts_with(r"\\"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn virtual_display_owner() {
        let d = tempfile::tempdir().unwrap();
        assert!(!virtual_display_is_ours(d.path()));
        let mut j = Journal::load(d.path());
        j.record(Change::CreatedFile { path: "x".into() });
        assert!(!virtual_display_is_ours(d.path()));
        j.record(Change::DeviceNode { hardware_id: "Root\\MttVDD".into() });
        assert!(virtual_display_is_ours(d.path()));
    }

    #[test]
    fn virtual_display_gets_one_monitor() {
        assert_eq!(one_virtual_monitor("<m><count> 0 </count></m>").as_deref(), Some("<m><count>1</count></m>"));
        assert_eq!(one_virtual_monitor("<m><count>2</count></m>"), None);
        assert_eq!(one_virtual_monitor("<m/>"), None);
    }

    #[test]
    fn usbip_win2_is_recognised_in_programs_list() {
        let names = "usbipd-win\nUSBip version 0.9.8.1\nMicrosoft Edge";
        assert!(super::arp_installed(names, "usbip-win2"));
        assert!(super::arp_installed(names, "usbipd-win"));
        assert!(!super::arp_installed("usbipd-win\nMicrosoft Edge", "usbip-win2"), "usbipd-win non è usbip-win2");
        assert!(super::arp_lookup("usbip-win2").contains("'USBip *'"));
        let log = "2026-12-09 Setup started\nThis program does not support the version of Windows your computer is running.\nExiting";
        assert!(super::install_log_reason(log).contains("does not support"));
    }

    use super::*;
    use std::cell::RefCell;

    /// Sistema finto: registra i comandi e risponde da un copione.
    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        answers: Vec<(&'static str, std::result::Result<&'static str, &'static str>)>,
    }
    impl Sys for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Result<String> {
            let line = format!("{program} {}", args.join(" "));
            self.calls.borrow_mut().push(line.clone());
            for (needle, ans) in &self.answers {
                if line.contains(needle) {
                    return ans.map(str::to_string).map_err(|e| crate::backend::BackendError::Failed { cmd: line.clone(), code: Some(1), stderr: e.into() });
                }
            }
            Ok(String::new())
        }
    }

    const POWERCFG_IT: &str = "GUID schema risparmio energia: 381b4222-f694-41f0-9685-ff5bb260df2e  (Bilanciato)
  GUID sottogruppo: 238c9fa8-0aad-41ed-83f4-97be242c8f20  (Sospensione)
    GUID impostazione alimentazione: 29f6c1db-86da-48c5-9fdb-f2b67b1f44da  (Sospensione dopo)
      Valore minimo possibile: 0x00000000
      Valore massimo possibile: 0xffffffff
      Incremento impostazioni possibile: 0x00000001
      Unità impostazioni possibili: Secondi
    Indice impostazione corrente alimentazione CA: 0x00000708
    Indice impostazione corrente alimentazione CC: 0x00000384
";

    #[test]
    fn parsers() {
        assert_eq!(parse_powercfg_query(POWERCFG_IT), Some((1800, 900)));
        let reg = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\X\r\n    Valore Uno    REG_SZ    C:\\Program Files\\A b\r\n    N    REG_DWORD    0x1\r\n";
        assert_eq!(parse_reg_query(reg, "Valore Uno"), Some(RegData { kind: "REG_SZ".into(), data: "C:\\Program Files\\A b".into() }));
        assert_eq!(parse_reg_query(reg, "N"), Some(RegData { kind: "REG_DWORD".into(), data: "0x1".into() }));
        assert_eq!(parse_reg_query(reg, "Altro"), None);
        assert_eq!(parse_published_name("Pacchetto driver aggiunto.\nNome pubblicato:   oem42.inf\n").as_deref(), Some("oem42.inf"));
        assert_eq!(parse_published_name("Published Name: oem7.inf"), Some("oem7.inf".into()));
        assert_eq!(parse_published_name("MttVDD.inf"), None);
    }

    #[test]
    fn windows_setup_records_only_what_it_changed_and_reverts_it() {
        let sys = Fake {
            answers: vec![
                // usbipd-win c'è già (installato dall'utente): non va toccato.
                ("Uninstall\\*", Ok("usbipd-win 4.4.0\nusbip-win2 0.9.7\nFFmpeg (Gyan) 7.1\nGoogle Chrome")),
                ("show rule", Err("nessuna regola")),
                // Un'eccezione per lanusb.exe c'era già prima.
                ("ExclusionProcess -join", Ok("C:\\Program Files\\LanUSB\\lanusb.exe")),
                ("ControlledFolderAccessAllowedApplications -join", Ok("C:\\Program Files\\LanUSB\\lanusb.exe")),
                ("/query SCHEME_CURRENT SUB_SLEEP STANDBYIDLE", Ok(POWERCFG_IT)),
                ("/query SCHEME_CURRENT SUB_SLEEP HIBERNATEIDLE", Ok("CA: 0x00000000\nCC: 0x00000000")),
                ("/query SCHEME_CURRENT 2a737441", Ok("CA: 0x00000001\nCC: 0x00000001")),
                ("MSPower_DeviceEnable -ErrorAction", Ok("USB\\ROOT_HUB30\\4&1&0_0\nPCI\\VEN_8086&DEV_15F3\\3&11_0\n")),
            ],
            ..Default::default()
        };
        let inst = WinInstall { dir: PathBuf::from("C:\\Program Files\\LanUSB"), role: Role::Both, keep_awake: true, vpn_networks: vec![], net: NetPorts::default() };
        let mut j = Journal::in_memory();
        let log = windows_setup(&sys, &inst, &mut j);
        assert!(!sys.calls.borrow().iter().any(|c| c.starts_with("winget install")), "prerequisiti già presenti");
        assert_eq!(
            j.changes,
            vec![
                Change::RegistryValue { key: WEBCLIENT_PARAMS.into(), name: "FileSizeLimitInBytes".into(), previous: None },
                Change::FirewallRule { name: "LanUSB".into() },
                Change::FirewallRule { name: "LanUSB servizio".into() },
                Change::FirewallRule { name: FIREWALL_RULE_TCP.into() },
                Change::FirewallRule { name: FIREWALL_RULE_UDP.into() },
                Change::FirewallRule { name: FIREWALL_RULE_BLOCK_USBIP.into() },
                Change::DefenderExclusion { process: "C:\\Program Files\\LanUSB\\lanusbw.exe".into() },
                Change::ControlledFolderApp { app: "C:\\Program Files\\LanUSB\\lanusbw.exe".into() },
                Change::ControlledFolderApp { app: "C:\\Program Files\\LanUSB\\ffmpeg.exe".into() },
                Change::ScheduledTask { path: TASK_PATH.into(), name: "Servizio".into() },
                Change::ScheduledTask { path: TASK_PATH.into(), name: "Agente".into() },
                Change::DevicePowerSaving { instance: "USB\\ROOT_HUB30\\4&1&0_0".into() },
                Change::DevicePowerSaving { instance: "PCI\\VEN_8086&DEV_15F3\\3&11_0".into() },
                Change::PowerSetting { subgroup: POWER_SUB_USB.into(), setting: POWER_USB_SELECTIVE_SUSPEND.into(), previous_ac: 1, previous_dc: 1 },
                Change::PowerSetting { subgroup: "SUB_SLEEP".into(), setting: "STANDBYIDLE".into(), previous_ac: 1800, previous_dc: 900 },
            ],
            "{log:#?}"
        );
        assert!(sys.calls.borrow().iter().any(|c| c.contains("profile=any") && c.contains("remoteip=localsubnet,10.0.0.0/8,") && c.contains("100.64.0.0/10") && c.contains("program=C:\\Program Files\\LanUSB\\lanusb.exe")));
        assert!(sys.calls.borrow().iter().any(|c| c.contains("name=LanUSB servizio") && c.contains("program=C:\\Program Files\\LanUSB\\lanusbw.exe")));
        assert!(sys.calls.borrow().iter().any(|c| c.contains("action=block") && c.contains("localport=3240")));
        assert!(sys.calls.borrow().iter().any(|c| c.contains("name=LanUSB porte TCP") && c.contains("localport=7340,7343,7345,7346")));

        // Disinstallazione: tutto annullato, in ordine inverso, con i valori di prima.
        sys.calls.borrow_mut().clear();
        let failed = j.revert_all(&sys);
        assert!(failed.is_empty());
        assert!(j.changes.is_empty());
        let calls = sys.calls.borrow();
        assert_eq!(calls[0], "powercfg /setacvalueindex SCHEME_CURRENT SUB_SLEEP STANDBYIDLE 1800");
        assert!(calls.iter().any(|c| c.contains("Unregister-ScheduledTask -TaskPath '\\LanUSB\\' -TaskName 'Agente'")));
        assert!(calls.iter().any(|c| c.contains("Remove-MpPreference -ExclusionProcess 'C:\\Program Files\\LanUSB\\lanusbw.exe'")));
        assert!(!calls.iter().any(|c| c.contains("Remove-MpPreference -ExclusionProcess 'C:\\Program Files\\LanUSB\\lanusb.exe'")), "quella di prima resta");
        assert!(calls.iter().any(|c| c.contains("Remove-MpPreference -ControlledFolderAccessAllowedApplications 'C:\\Program Files\\LanUSB\\ffmpeg.exe'")));
        assert!(calls.iter().any(|c| c == "netsh advfirewall firewall delete rule name=LanUSB"));
        // Prima modifica, ultima a essere annullata: il limite delle unità di rete.
        assert_eq!(calls.last().unwrap(), "reg delete HKLM\\SYSTEM\\CurrentControlSet\\Services\\WebClient\\Parameters /v FileSizeLimitInBytes /f");
        assert!(!calls.iter().any(|c| c.to_lowercase().contains("smartscreen")));
    }

    #[test]
    fn prerequisites_and_registry() {
        let sys = Fake { answers: vec![("Uninstall\\*", Ok("Google Chrome")), ("reg query", Ok("    Modalita    REG_DWORD    0x0\r\n"))], ..Default::default() };
        let inst = WinInstall { dir: PathBuf::from("C:\\LanUSB"), role: Role::Client, keep_awake: true, vpn_networks: vec![], net: NetPorts::default() };
        let mut j = Journal::in_memory();
        windows_setup(&sys, &inst, &mut j);
        assert!(j.changes.contains(&Change::WingetPackage { id: "vadimgrn.usbip-win2".into() }));
        assert!(!j.changes.contains(&Change::WingetPackage { id: "dorssel.usbipd-win".into() }), "client: niente server USB/IP");
        assert!(!j.changes.iter().any(|c| matches!(c, Change::PowerSetting { .. })), "solo il server resta acceso");
        assert!(j.changes.iter().any(|c| matches!(c, Change::ScheduledTask { name, .. } if name == "Servizio")), "anche il client: segue gli aggiornamenti");

        let mut j = Journal::in_memory();
        set_registry_value(&sys, &mut j, "HKLM\\SOFTWARE\\X", "Modalita", &RegData { kind: "REG_DWORD".into(), data: "0x1".into() }).unwrap();
        assert_eq!(j.changes[0], Change::RegistryValue { key: "HKLM\\SOFTWARE\\X".into(), name: "Modalita".into(), previous: Some(RegData { kind: "REG_DWORD".into(), data: "0x0".into() }) });
        sys.calls.borrow_mut().clear();
        j.revert_all(&sys);
        assert_eq!(sys.calls.borrow()[0], "reg add HKLM\\SOFTWARE\\X /v Modalita /t REG_DWORD /d 0x0 /f");
    }

    #[test]
    fn bundled_installers_work_offline_and_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("deps")).unwrap();
        std::fs::write(dir.path().join("deps").join("usbipd-win.msi"), b"msi").unwrap();
        std::fs::write(dir.path().join("deps").join("usbip-win2.exe"), b"exe").unwrap();
        std::fs::write(dir.path().join("ffmpeg.exe"), b"exe").unwrap();
        let sys = Fake { answers: vec![("Uninstall\\*", Ok("Google Chrome"))], ..Default::default() };
        let inst = WinInstall { dir: dir.path().into(), role: Role::Both, keep_awake: false, vpn_networks: vec![], net: NetPorts::default() };
        let mut j = Journal::in_memory();
        windows_setup(&sys, &inst, &mut j);
        let calls = sys.calls.borrow().clone();
        assert!(!calls.iter().any(|c| c.starts_with("winget")), "niente Internet: {calls:#?}");
        assert!(calls.iter().any(|c| c.starts_with("msiexec /i") && c.contains("usbipd-win.msi") && c.contains("/qn")));
        assert!(calls.iter().any(|c| c.contains("usbip-win2.exe /VERYSILENT")));
        assert!(j.changes.contains(&Change::Program { name: "usbipd-win".into() }));
        assert!(j.changes.contains(&Change::Program { name: "usbip-win2".into() }));
        sys.calls.borrow_mut().clear();
        assert!(j.revert_all(&sys).is_empty());
        let calls = sys.calls.borrow();
        assert!(calls.iter().any(|c| c.contains("'*usbipd-win*'") && c.contains("msiexec.exe")));
        assert!(calls.iter().any(|c| c.contains("'*usbip-win2*'") && c.contains("VERYSILENT")));
        // Inno Setup: i nostri parametri anche se c'è la QuietUninstallString.
        assert!(calls.iter().any(|c| c.contains("'*usbip-win2*'") && c.contains(r"-notmatch 'unins\d*\.exe'") && c.contains("/SUPPRESSMSGBOXES /NORESTART")));
    }

    /// Installer che si chiude male dopo aver installato: si annota lo stesso
    /// (così si toglie alla disinstallazione); se non ha installato, errore.
    #[test]
    fn installer_crash_after_install_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("deps")).unwrap();
        std::fs::write(dir.path().join("deps").join("usbip-win2.exe"), b"exe").unwrap();
        let crash = Err("uscita -1073740940");
        let sys = Fake { answers: vec![("usbip-win2.exe /VERYSILENT", crash), ("if ($e) { 'presente' }", Ok("presente"))], ..Default::default() };
        let r = install_prereq(&sys, &dir.path().join("deps"), &USBIP_WIN2).unwrap();
        assert_eq!(r, Some(Change::Program { name: "usbip-win2".into() }));
        let sys = Fake { answers: vec![("usbip-win2.exe /VERYSILENT", crash)], ..Default::default() };
        assert!(install_prereq(&sys, &dir.path().join("deps"), &USBIP_WIN2).is_err());
    }

    #[test]
    fn failed_reverts_stay_in_the_journal_and_journal_persists() {
        let dir = tempfile::tempdir().unwrap();
        let mut j = Journal::load(dir.path());
        j.record(Change::FirewallRule { name: "LanUSB".into() });
        j.record(Change::SystemdUnit { name: "lanusb.service".into() });
        assert_eq!(Journal::load(dir.path()).changes.len(), 2);
        let sys = Fake { answers: vec![("systemctl", Err("systemd non attivo"))], ..Default::default() };
        let failed = j.revert_all(&sys);
        assert_eq!(failed.len(), 1);
        assert_eq!(Journal::load(dir.path()).changes, vec![Change::SystemdUnit { name: "lanusb.service".into() }]);
    }

    #[test]
    fn server_only_turns_off_and_back_on() {
        const LOADED_ON: &str = "LoadState=loaded\nUnitFileState=enabled\nActiveState=active";
        const LOADED_STATIC: &str = "LoadState=loaded\nUnitFileState=static\nActiveState=inactive";
        let sys = Fake {
            answers: vec![
                ("show packagekit.service", Ok(LOADED_STATIC)),
                ("show ModemManager.service", Ok(LOADED_ON)),
                // Già bloccato da qualcuno: non è nostro.
                ("show fwupd.service", Ok("LoadState=masked\nUnitFileState=masked\nActiveState=inactive")),
                // Scritto a mano in /etc: non si blocca, si toglie dall'avvio.
                ("mask --now cups-browsed.service", Err("unit file exists")),
                ("show cups-browsed.service", Ok(LOADED_ON)),
                ("list-unit-files --no-legend tracker-miner-fs-3.service", Ok("tracker-miner-fs-3.service static -")),
                ("list-unit-files --no-legend evolution-source-registry.service", Ok("evolution-source-registry.service masked -")),
                ("list-users", Ok(" 1000 lab no active\n  120 Debian-gdm no active")),
                ("get-default", Ok("graphical.target\n")),
                ("show", Ok("LoadState=not-found")),
            ],
            ..Default::default()
        };
        let mut j = Journal::in_memory();
        j.record(Change::SystemdUnit { name: "lanusb.service".into() });
        server_only_on(&sys, &mut j, true);
        let off = |n: &str, masked, was_enabled, was_active| Change::ServiceOff { name: n.into(), user: false, masked, was_enabled, was_active };
        assert_eq!(
            j.changes,
            vec![
                Change::SystemdUnit { name: "lanusb.service".into() },
                off("packagekit.service", true, false, false),
                off("ModemManager.service", true, true, true),
                off("cups-browsed.service", false, true, true),
                Change::ServiceOff { name: "tracker-miner-fs-3.service".into(), user: true, masked: true, was_enabled: false, was_active: false },
                Change::DefaultTarget { previous: "graphical.target".into() },
            ]
        );
        {
            let calls = sys.calls.borrow();
            assert!(calls.contains(&"systemctl --user --machine=lab@ stop tracker-miner-fs-3.service".to_string()));
            assert!(!calls.iter().any(|c| c.contains("gdm@")));
            assert!(!calls.iter().any(|c| c.contains("mask --now fwupd.service")));
        }
        // Seconda volta: niente di nuovo.
        server_only_on(&sys, &mut j, false);
        assert_eq!(j.changes.len(), 6);
        sys.calls.borrow_mut().clear();
        assert!(server_only_off(&sys, &mut j).is_empty());
        assert_eq!(j.changes, vec![Change::SystemdUnit { name: "lanusb.service".into() }]);
        let calls = sys.calls.borrow();
        assert_eq!(
            *calls,
            vec![
                "systemctl set-default graphical.target",
                "systemctl --global unmask tracker-miner-fs-3.service",
                "systemctl enable cups-browsed.service",
                "systemctl start cups-browsed.service",
                "systemctl unmask ModemManager.service",
                "systemctl start ModemManager.service",
                "systemctl unmask packagekit.service",
            ]
        );
    }

    #[test]
    fn linux_setup_with_ufw() {
        let sys = Fake { answers: vec![("ufw status", Ok("Status: active")), ("firewall-cmd", Err("no"))], ..Default::default() };
        let mut j = Journal::in_memory();
        linux_setup(&sys, &Role::Server, &NetPorts::default(), &mut j);
        assert_eq!(
            j.changes,
            vec![
                Change::UfwRule { rule: "allow 7340/tcp".into() },
                Change::UfwRule { rule: "allow 7343/tcp".into() },
                Change::UfwRule { rule: "allow 7345/tcp".into() },
                Change::UfwRule { rule: "allow 7346/tcp".into() },
                Change::UfwRule { rule: "allow 7341/udp".into() },
                Change::SystemdUnit { name: "lanusb-usbipd.service".into() },
                Change::SystemdUnit { name: "lanusb.service".into() }
            ]
        );
        sys.calls.borrow_mut().clear();
        j.revert_all(&sys);
        assert!(sys.calls.borrow().contains(&"ufw --force delete allow 7340/tcp".to_string()));
    }

    #[test]
    fn per_user_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path().join("lab");
        std::fs::create_dir_all(home.join(".local/share/lanusb")).unwrap();
        std::fs::create_dir_all(home.join(".config/altro")).unwrap();
        let found = per_user_data_dirs(root.path(), crate::shortcuts::Platform::Linux);
        assert_eq!(found, vec![home.join(".local/share/lanusb")]);
    }

    #[test]
    fn windows_11_menu_package() {
        let t = tempfile::tempdir().unwrap();
        let dir = t.path().join("Program Files àè").join("LanUSB");
        std::fs::create_dir_all(dir.join("shell")).unwrap();
        for f in ["shell/LanUSB-menu.msix", "shell/LanUSB-menu.cer", "lanusb_shell.dll"] {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        let sys = Fake {
            calls: RefCell::new(vec![]),
            answers: vec![("OSVersion", Ok("22631")), ("TrustedPeople','LocalMachine'", Ok("added NEW1"))],
        };
        let mut j = Journal::in_memory();
        j.record(Change::TrustedPeople { thumbprint: "OLD0".into() });
        let mut log = vec![];
        shell_menu_setup(&sys, &dir, &mut j, &mut log);
        assert!(log.iter().any(|l| l.starts_with('✓')), "{log:?}");
        assert_eq!(j.changes, vec![Change::TrustedPeople { thumbprint: "NEW1".into() }, Change::AppxPackage { name: SHELL_PACKAGE.into() }]);
        let calls = sys.calls.borrow();
        // Il pacchetto non si registra più col setup: lo sceglie ogni utente.
        assert!(!calls.iter().any(|c| c.contains("Add-AppxPackage")));
        assert!(calls.iter().any(|c| c.contains("TrustedPeople") && c.contains("OLD0") && c.contains("Remove-Item")), "certificato vecchio tolto");

        // Windows 10: niente.
        let w10 = Fake { calls: RefCell::new(vec![]), answers: vec![("OSVersion", Ok("19045"))] };
        let mut j = Journal::in_memory();
        let mut log = vec![];
        shell_menu_setup(&w10, &dir, &mut j, &mut log);
        assert!(j.changes.is_empty() && log[0].starts_with('·'));
        assert_eq!(shell_package_version().split('.').count(), 4);
    }


    #[test]
    fn vpn_networks_in_firewall() {
        assert!(valid_network("10.8.0.0/24") && valid_network("fd00::/8") && valid_network("192.168.5.7"));
        assert!(!valid_network("10.8.0.0/33") && !valid_network("rete") && !valid_network("1.2.3.4/x"));
        assert_eq!(firewall_remote(&["10.8.0.0/24".into(), "male; del".into()]), "remoteip=localsubnet,10.0.0.0/8,172.16.0.0/12,192.168.0.0/16,169.254.0.0/16,fe80::/10,fc00::/7,100.64.0.0/10,fd7a:115c:a1e0::/48,10.8.0.0/24");
    }

}
