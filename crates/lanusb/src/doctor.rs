//! **Diagnostica** (`lanusb doctor` e pagina «Diagnostica» dell'interfaccia):
//! controlla quello che serve a LanUSB su questo PC e dice cosa fare quando
//! manca qualcosa.

use crate::config::InstallConfig;
use lanusb_core::tr;
use serde::Serialize;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    /// Gruppo: questo PC, principale, postazione, rete.
    pub area: String,
    pub name: String,
    pub status: Status,
    pub detail: String,
    /// Cosa fare (se c'è da fare qualcosa).
    pub hint: Option<String>,
    /// Riparazione con un clic (pulsante "Ripara", `lanusb doctor --fix`).
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Fix {
    pub id: String,
    pub label: String,
    /// Servono i permessi di amministratore.
    pub admin: bool,
}

fn check(area: &str, name: &str, status: Status, detail: impl Into<String>, hint: Option<String>) -> Check {
    Check { area: area.into(), name: name.into(), status, detail: detail.into(), hint, fix: None }
}

impl Check {
    /// Aggiunge la riparazione, solo se il controllo non è a posto.
    fn fix(mut self, id: &str) -> Self {
        if self.status != Status::Ok {
            self.fix = fix_info(id);
        }
        self
    }
}

/// Riparazioni disponibili su questo sistema operativo.
/// * `setup`: ripete la configurazione dell'installazione (prerequisiti,
///   firewall, servizi), annotando le modifiche per la disinstallazione;
/// * `service`, `usbipd`: avvia il servizio;
/// * `module:NOME`: carica il modulo del kernel (Linux);
/// * `pkg:NOME`: installa il programma con il gestore del sistema
///   (winget su Windows, apt su Debian, Homebrew su macOS);
/// * `autostart`: riaccende l'avvio automatico del principale;
/// * `clock`: sincronizza l'orologio;
/// * `virtual-display`: driver dello schermo virtuale (Windows);
/// * `vcam`: webcam virtuale (filtro su Windows, v4l2loopback su Linux);
/// * `webdav`: Windows, unità di rete WebDAV (servizio WebClient acceso e
///   file oltre i 50 MB);
/// * `page:NOME`: solo nell'interfaccia, apre la pagina indicata.
pub fn fix_info(id: &str) -> Option<Fix> {
    let mac = cfg!(target_os = "macos");
    let win = cfg!(windows);
    let (label, admin) = match id {
        "setup" => (tr!("Ripara l'installazione", "Repair the installation"), true),
        "service" | "usbipd" => (tr!("Avvia", "Start"), true),
        "agent" => (tr!("Avvia", "Start"), false),
        "autostart" => (tr!("Riaccendi", "Switch on"), true),
        "clock" => (tr!("Sincronizza", "Synchronise"), true),
        "virtual-display" if win && virtual_display_files().is_some() => (tr!("Installa", "Install"), true),
        "webdav" if win => (tr!("Ripara", "Repair"), true),
        "vcam" if crate::vcam::can_install() => (tr!("Installa", "Install"), true),
        "page:server" => (tr!("Cerca in rete", "Search the network"), false),
        _ if id.starts_with("module:") && cfg!(target_os = "linux") => (tr!("Carica", "Load"), true),
        // Homebrew non si usa come amministratore.
        _ if id.starts_with("pkg:") && package_for(&id[4..]).is_some() => (tr!("Installa", "Install"), !mac),
        _ => return None,
    };
    Some(Fix { id: id.into(), label: label.into(), admin })
}

/// Nome del pacchetto per il gestore del sistema.
fn package_for(tool: &str) -> Option<&'static str> {
    use lanusb_core::system_changes::{FFMPEG, USBIPD_WIN, USBIP_WIN2};
    if cfg!(windows) {
        return match tool {
            "usbipd" => Some(USBIPD_WIN.winget_id),
            "usbip-win2" => Some(USBIP_WIN2.winget_id),
            "ffmpeg" => Some(FFMPEG.winget_id),
            "browser" => Some("Microsoft.Edge"),
            _ => None,
        };
    }
    if cfg!(target_os = "macos") {
        return match tool {
            "ffmpeg" => Some("ffmpeg"),
            "gphoto2" => Some("gphoto2"),
            _ => None,
        }
        .filter(|_| find_tool("brew", &["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]).is_some());
    }
    // Ubuntu: usbip sta negli strumenti del kernel.
    let ubuntu = std::fs::read_to_string("/etc/os-release").is_ok_and(|o| o.lines().any(|l| l == "ID=ubuntu"));
    match tool {
        "usbip" if ubuntu => Some("linux-tools-generic"),
        "usbip" => Some("usbip"),
        "ffmpeg" => Some("ffmpeg"),
        "gphoto2" => Some("gphoto2"),
        "xdotool" => Some("xdotool"),
        "gutenprint" => Some("printer-driver-gutenprint"),
        "xvfb" => Some("xvfb"),
        "browser" => Some("chromium"),
        "notify" => Some("libnotify-bin"),
        _ => None,
    }
}

/// Perché lo schermo virtuale non c'è, dallo stato del dispositivo
/// («none», «OK 0», «Error 52»…): chi guarda la diagnostica sa cosa fare.
pub fn virtual_display_problem(state: &str) -> String {
    let state = state.trim();
    let first = state.lines().next().unwrap_or_default();
    let code: Option<u32> = first.split_whitespace().nth(1).and_then(|c| c.parse().ok());
    let tail = tr!("le App remote in modalità Nascosto restano visibili (Specchio)", "remote apps in Hidden mode stay visible (Mirror)");
    if state.is_empty() || state == "none" {
        return tr!(format!("driver non installato: {tail}"), format!("driver not installed: {tail}"));
    }
    if lanusb_core::system_changes::virtual_display_ok(state) {
        return tr!(
            format!("driver attivo ma Windows non usa lo schermo virtuale (schermi duplicati o «solo schermo del PC»): «Installa» lo aggiunge esteso; {tail}"),
            format!("driver running but Windows does not use the virtual screen (duplicated displays or “PC screen only”): “Install” adds it extended; {tail}")
        );
    }
    let why = match code {
        Some(52) => tr!("Windows non accetta la firma del driver", "Windows does not accept the driver signature"),
        Some(28) => tr!("driver non legato al dispositivo", "driver not bound to the device"),
        Some(22) => tr!("dispositivo disattivato in Gestione dispositivi", "device disabled in Device Manager"),
        Some(10) | Some(43) => tr!("il driver non parte", "the driver does not start"),
        Some(14) | Some(1) => tr!("serve un riavvio del PC", "the PC needs a restart"),
        Some(31) | Some(39) => tr!("Windows non riesce a caricare il driver", "Windows cannot load the driver"),
        _ => tr!("il dispositivo non funziona", "the device does not work"),
    };
    let code = code.map(|c| format!(" ({} {c})", tr!("codice", "code"))).unwrap_or_default();
    format!("{why}{code}: {tail}")
}

/// Driver dello schermo virtuale accanto al programma (cartella `vdd`).
fn virtual_display_files() -> Option<(PathBuf, PathBuf)> {
    lanusb_core::system_changes::virtual_display_files(std::env::current_exe().ok()?.parent()?)
}

/// Comando eseguito da una riparazione: errore con l'uscita se non riesce.
fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let mut c = std::process::Command::new(cmd);
    c.args(args);
    if cfg!(target_os = "linux") && cmd == "apt-get" {
        c.env("DEBIAN_FRONTEND", "noninteractive");
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    // PowerShell 5 con i moduli di PowerShell 7 (variabile ereditata) non
    // trova Get-NetFirewallRule e simili: risultati vuoti, falsi allarmi.
    if cmd.to_ascii_lowercase().starts_with("powershell") {
        c.env_remove("PSModulePath");
    }
    let start = std::time::Instant::now();
    let o = c.output().map_err(|e| format!("{cmd}: {e}"))?;
    let text = format!("{}{}", lanusb_core::text::decode(&o.stdout), lanusb_core::text::decode(&o.stderr)).trim().to_string();
    lanusb_core::backend::log_cmd(&format!("{cmd} {}", args.join(" ")), start.elapsed(), o.status.code(), &lanusb_core::text::decode(&o.stderr));
    if o.status.success() {
        Ok(text)
    } else {
        Err(format!("{cmd} {}: {}", args.join(" "), text.lines().last().unwrap_or_default()))
    }
}

fn fix_errors_file() -> PathBuf {
    crate::net::Connector::system().data_dir.join("riparazione.txt")
}

/// Motivi delle riparazioni non riuscite, per l'interfaccia che le ha chieste.
pub fn save_fix_errors(errors: &[String]) {
    let _ = std::fs::write(fix_errors_file(), errors.join("\n"));
}

/// I motivi scritti dopo `since`, se ce ne sono.
pub fn fix_errors_since(since: std::time::SystemTime) -> Option<String> {
    let f = fix_errors_file();
    let fresh = std::fs::metadata(&f).ok()?.modified().ok()? >= since;
    fresh.then(|| std::fs::read_to_string(&f).ok()).flatten().map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
}

/// Esegue una riparazione. Restituisce cosa è stato fatto.
pub fn apply_fix(id: &str) -> Result<String, String> {
    use lanusb_core::system_changes::{self as sc, Journal, RealSys};
    if fix_info(id).is_none() {
        return Err(tr!(format!("riparazione «{id}» non disponibile su questo PC"), format!("repair “{id}” not available on this PC")));
    }
    let cfg = InstallConfig::load();
    let data = crate::net::Connector::system().data_dir;
    match id {
        "setup" => {
            let role = cfg.role.clone().ok_or_else(|| tr!("LanUSB non è installato", "LanUSB is not installed").to_string())?;
            let mut journal = Journal::load(&data);
            let log = if cfg!(windows) {
                let dir = std::env::current_exe().map_err(|e| e.to_string())?.parent().map(PathBuf::from).unwrap_or_default();
                sc::windows_setup(&RealSys, &sc::WinInstall { dir, role, keep_awake: cfg.keep_awake, vpn_networks: cfg.vpn_networks.clone(), net: crate::server_admin::ServerSettings::system().net_ports() }, &mut journal)
            } else if cfg!(target_os = "linux") {
                sc::linux_setup(&RealSys, &role, &crate::server_admin::ServerSettings::system().net_ports(), &mut journal)
            } else {
                // macOS: i servizi li installa il pacchetto; si ricaricano.
                let _ = run("launchctl", &["bootstrap", "system", "/Library/LaunchDaemons/local.lanusb.service.plist"]);
                vec![run("launchctl", &["kickstart", "-k", "system/local.lanusb.service"])?]
            };
            let failed: Vec<&String> = log.iter().filter(|l| l.starts_with('✗')).collect();
            if failed.is_empty() {
                Ok(log.join("\n"))
            } else {
                Err(failed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n"))
            }
        }
        "agent" => {
            crate::gui::ensure_agent();
            std::thread::sleep(Duration::from_secs(2));
            if crate::single::running("agente") {
                Ok(tr!("agente avviato", "agent started").into())
            } else {
                Err(tr!("l'agente non è partito: vedi il log", "the agent did not start: see the log").into())
            }
        }
        "service" => {
            if cfg!(windows) {
                run("schtasks", &["/Run", "/TN", "\\LanUSB\\Servizio"])
            } else if cfg!(target_os = "macos") {
                run("launchctl", &["kickstart", "-k", "system/local.lanusb.service"])
            } else {
                run("systemctl", &["restart", "lanusb.service"])
            }
        }
        "usbipd" => {
            if cfg!(windows) {
                let _ = run("sc", &["config", "usbipd", "start=", "auto"]);
                run("sc", &["start", "usbipd"])
            } else {
                let _ = run("modprobe", &["usbip-host"]);
                run("systemctl", &["restart", "lanusb-usbipd.service"])
            }
        }
        "autostart" => {
            let mut c = cfg.clone();
            let role = c.role.clone().ok_or_else(|| tr!("LanUSB non è installato", "LanUSB is not installed").to_string())?;
            c.autostart = Some(if role.client() { crate::config::AutoStart::Both } else { crate::config::AutoStart::Server });
            c.save().map_err(|e| e.to_string())?;
            Ok(tr!("avvio automatico del server acceso", "automatic start of the server switched on").into())
        }
        "clock" => {
            if cfg!(windows) {
                let _ = run("sc", &["config", "w32time", "start=", "auto"]);
                let _ = run("net", &["start", "w32time"]);
                run("w32tm", &["/resync", "/force"])
            } else if cfg!(target_os = "macos") {
                run("sntp", &["-sS", "time.apple.com"])
            } else {
                run("timedatectl", &["set-ntp", "true"])
            }
        }
        "virtual-display" => {
            let (inf, nefcon) = virtual_display_files().ok_or("vdd")?;
            // Era stato spento dalle impostazioni: chi lo installa lo vuole.
            let mut set = crate::server_admin::ServerSettings::load(&data);
            if !set.virtual_screen {
                set.virtual_screen = true;
                set.save(&data).map_err(|e| e.to_string())?;
                let _ = sc::set_virtual_display(&RealSys, true);
            }
            let mut journal = Journal::load(&data);
            sc::install_virtual_display(&RealSys, &mut journal, &inf, &nefcon).map_err(|e| e.to_string())?;
            // Driver a posto: Windows deve anche usarlo (esteso, non duplicato).
            #[cfg(windows)]
            if crate::remote::win::remote_desktop() {
                return Err(tr!(
                    "driver installato. Sei collegato con Desktop remoto, che mostra solo i suoi schermi: ripeti «Installa» davanti al PC (o con AnyDesk/RustDesk)",
                    "driver installed. You are on Remote Desktop, which only shows its own screens: repeat “Install” at the PC itself (or with AnyDesk/RustDesk)"
                )
                .into());
            }
            // Driver partito ma senza monitor: spento e riacceso, poi di nuovo.
            #[cfg(windows)]
            let shown = crate::remote::win::attach_virtual_display(true) || {
                let _ = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", sc::RESTART_VIRTUAL_DISPLAY]);
                crate::remote::win::attach_virtual_display(true)
            };
            #[cfg(windows)]
            if !shown {
                tracing::warn!("schermo virtuale non usato da Windows; schermi visti: {}", crate::remote::win::describe_displays());
                return Err(tr!(
                    "driver installato, ma Windows non usa lo schermo virtuale: Impostazioni → Schermo → «Estendi questi schermi»",
                    "driver installed, but Windows does not use the virtual screen: Settings → Display → “Extend these displays”"
                )
                .into());
            }
            Ok(tr!("schermo virtuale installato", "virtual screen installed").into())
        }
        "vcam" => crate::vcam::install(),
        "webdav" => {
            let mut journal = Journal::load(&data);
            let dword = |v: u32| sc::RegData { kind: "REG_DWORD".into(), data: format!("{v:#x}") };
            let (svc, par) = (r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient", r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters");
            // Servizio disattivato: torna «manuale» (parte da solo al primo uso).
            if webdav_state().map(|w| w.disabled).unwrap_or(false) {
                sc::set_registry_value(&RealSys, &mut journal, svc, "Start", &dword(3)).map_err(|e| e.to_string())?;
            }
            // Senza, Windows rifiuta i file più grandi di 50 MB.
            sc::set_registry_value(&RealSys, &mut journal, par, "FileSizeLimitInBytes", &dword(u32::MAX)).map_err(|e| e.to_string())?;
            let _ = run("net", &["stop", "WebClient"]);
            run("net", &["start", "WebClient"]).map(|_| tr!("unità di rete pronte", "network drives ready").into())
        }
        _ if id.starts_with("module:") => {
            let m = &id[7..];
            run("modprobe", &[m])?;
            // Anche ai prossimi avvii.
            let conf = std::path::Path::new("/etc/modules-load.d/lanusb.conf");
            let mut mods: Vec<String> = std::fs::read_to_string(conf).unwrap_or_default().lines().map(str::to_string).collect();
            if !mods.iter().any(|l| l.trim() == m) {
                mods.push(m.to_string());
                let _ = std::fs::write(conf, mods.join("\n") + "\n");
            }
            Ok(tr!(format!("modulo {m} caricato"), format!("module {m} loaded")))
        }
        _ if id.starts_with("pkg:") => {
            let pkg = package_for(&id[4..]).ok_or("pkg")?;
            if cfg!(windows) {
                if pkg == "Microsoft.Edge" {
                    return run("winget", &["install", "--id", pkg, "--exact", "--silent", "--accept-package-agreements", "--accept-source-agreements", "--disable-interactivity"]);
                }
                let prereq = [sc::USBIPD_WIN, sc::USBIP_WIN2, sc::FFMPEG].into_iter().find(|p| p.winget_id == pkg).ok_or("pkg")?;
                // Dall'installer incluso accanto al programma (senza Internet) o con winget.
                let deps = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("deps"))).unwrap_or_default();
                let change = sc::install_prereq(&RealSys, &deps, &prereq).map_err(|e| e.to_string())?;
                // Installato da LanUSB: lo toglie la disinstallazione.
                let mut journal = Journal::load(&data);
                if let Some(c) = change {
                    journal.record(c);
                }
                Ok(tr!(format!("{} installato", prereq.installed_name), format!("{} installed", prereq.installed_name)))
            } else if cfg!(target_os = "macos") {
                let brew = find_tool("brew", &["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]).ok_or("brew")?;
                run(&brew.to_string_lossy(), &["install", pkg])
            } else {
                let _ = run("apt-get", &["update"]);
                run("apt-get", &["install", "-y", pkg])
            }
        }
        other => Err(tr!(format!("riparazione «{other}» non disponibile"), format!("repair “{other}” not available"))),
    }
}

/// Riparazioni da fare: quelle dei controlli non a posto (senza le pagine).
pub fn pending_fixes(checks: &[Check]) -> Vec<Fix> {
    let mut v: Vec<Fix> = Vec::new();
    for f in checks.iter().filter(|c| c.status != Status::Ok).filter_map(|c| c.fix.clone()) {
        if !f.id.starts_with("page:") && !v.iter().any(|x| x.id == f.id) {
            v.push(f);
        }
    }
    v
}

/// Questo programma gira come amministratore (root).
pub fn is_admin() -> bool {
    #[cfg(windows)]
    {
        unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("id").arg("-u").output().is_ok_and(|o| lanusb_core::text::decode(&o.stdout).trim() == "0")
    }
}

/// Programma nel PATH o in una delle cartelle indicate.
pub fn find_tool(name: &str, extra: &[&str]) -> Option<PathBuf> {
    let file = if cfg!(windows) && !name.ends_with(".exe") { format!("{name}.exe") } else { name.to_string() };
    if let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            let p = d.join(&file);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    extra.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn module_loaded(m: &str) -> bool {
    std::path::Path::new("/sys/module").join(m).exists()
}

fn tcp_open(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&std::net::SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_millis(800)).is_ok()
}

fn tool(area: &str, name: &str, found: Option<PathBuf>, needed_for: &str, hint: String) -> Check {
    match found {
        Some(p) => check(area, name, Status::Ok, p.display().to_string(), None),
        None => check(area, name, Status::Fail, format!("{} {needed_for}", tr!("manca: serve per", "missing: needed for")), Some(hint)),
    }
}

/// Tutti i controlli (qualche secondo: prova anche la rete).
pub async fn run_all() -> Vec<Check> {
    let mut out = Vec::new();
    let cfg = InstallConfig::load();
    let pc = tr!("Questo PC", "This PC");
    let srv = tr!("Server", "Server");
    let cli = tr!("Client", "Client");
    let net = tr!("Rete", "Network");

    // ---------------------------------------------------------- questo PC
    let (is_server, is_client) = match &cfg.role {
        Some(r) => (r.server(), r.client()),
        // Riga di comando: principale se il servizio risponde qui.
        None => (tcp_open(crate::server_admin::local_control_port()), true),
    };
    out.push(match &cfg.role {
        Some(_) => {
            let role = match (is_server, is_client) {
                (true, true) => tr!("server e client", "server and client"),
                (true, false) => tr!("server", "server"),
                _ => tr!("client", "client"),
            };
            let auto = match (cfg.starts_client(), cfg.starts_server()) {
                (true, true) => tr!("avvio automatico: client e server", "automatic start: client and server"),
                (true, false) => tr!("avvio automatico: client", "automatic start: client"),
                (false, true) => tr!("avvio automatico: server", "automatic start: server"),
                (false, false) => tr!("avvio automatico: nessuno", "automatic start: none"),
            };
            check(pc, tr!("Installazione", "Installation"), Status::Ok, format!("LanUSB {} · {role} · {auto}", lanusb_core::update::Version::current()), None)
        }
        None => check(
            pc,
            tr!("Installazione", "Installation"),
            Status::Warn,
            tr!("non installato: LanUSB è avviato dalla riga di comando", "not installed: LanUSB was started from the command line"),
            Some(tr!("installa LanUSB per avere servizio, icone e avvio automatico", "install LanUSB to get the service, icons and automatic start").into()),
        ),
    });
    let connector = crate::net::Connector::system();
    out.push(match lanusb_core::identity::Identity::load(&connector.data_dir) {
        Ok(i) => check(pc, tr!("Identità", "Identity"), Status::Ok, format!("{} · {}", connector.client_name, i.id()), None),
        Err(_) => check(
            pc,
            tr!("Identità", "Identity"),
            Status::Warn,
            tr!("non ancora creata", "not created yet"),
            Some(tr!("la crea il servizio al primo avvio (o il primo abbinamento)", "the service creates it at first start (or the first pairing)").into()),
        ),
    });
    let browsers = crate::gui::app_browsers();
    out.push(match browsers.first() {
        Some(b) => check(pc, tr!("Finestra di LanUSB", "LanUSB window"), Status::Ok, b.display().to_string(), None),
        None => check(
            pc,
            tr!("Finestra di LanUSB", "LanUSB window"),
            Status::Warn,
            tr!("né Edge né Chrome/Chromium: si apre nel browser predefinito", "neither Edge nor Chrome/Chromium: it opens in the default browser"),
            Some(if cfg!(target_os = "linux") { "apt install chromium".into() } else { tr!("installa Microsoft Edge o Google Chrome", "install Microsoft Edge or Google Chrome").into() }),
        )
        .fix("pkg:browser"),
    });

    if cfg.role.is_some() {
        let name = tr!("Agente (icona, notifiche, richieste)", "Agent (icon, notifications, requests)");
        out.push(if crate::single::running("agente") {
            check(pc, name, Status::Ok, tr!("attivo", "running"), None)
        } else {
            check(
                pc,
                name,
                Status::Warn,
                tr!("non attivo: niente icona nell'area di notifica, notifiche e domande per i nuovi client", "not running: no notification area icon, notifications or questions for new clients"),
                Some(tr!("parte da solo all'accesso; avvialo ora", "it starts by itself at sign-in; start it now").into()),
            )
            .fix("agent")
        });
    }

    // ---------------------------------------------------------- principale
    if is_server {
        if cfg.role.is_some() && !cfg.starts_server() {
            out.push(check(
                srv,
                tr!("Avvio automatico", "Automatic start"),
                Status::Warn,
                tr!("spento: il server non condivide i dispositivi", "off: the server does not share the devices"),
                Some(tr!("riaccendilo in Impostazioni → Avvio automatico", "switch it on in Settings → Automatic start").into()),
            )
            .fix("autostart"));
        }
        let info = async {
            let api = crate::client::ApiClient::new("127.0.0.1").ok()?;
            tokio::time::timeout(Duration::from_secs(3), api.info()).await.ok()?.ok()
        }
        .await;
        out.push(match info {
            Some(i) => check(srv, tr!("Servizio", "Service"), Status::Ok, format!("{} · LanUSB {} · {} · {} {}", i.name, i.version, i.backend, tr!("porta", "port"), crate::server_admin::local_control_port()), None),
            None => check(
                srv,
                tr!("Servizio", "Service"),
                Status::Fail,
                tr!(format!("non risponde sulla porta {}", crate::server_admin::local_control_port()), format!("does not answer on port {}", crate::server_admin::local_control_port())),
                Some(if cfg!(windows) {
                    tr!("Utilità di pianificazione → LanUSB → Servizio → Esegui (o riavvia il PC)", "Task Scheduler → LanUSB → Servizio → Run (or restart the PC)").into()
                } else if cfg!(target_os = "macos") {
                    "sudo launchctl kickstart -k system/local.lanusb.service".into()
                } else {
                    "sudo systemctl restart lanusb".into()
                }),
            )
            .fix("service"),
        });
        if cfg!(windows) {
            out.push(tool(
                srv,
                "usbipd-win",
                find_tool("usbipd", &[r"C:\Program Files\usbipd-win\usbipd.exe"]),
                tr!("condividere i dispositivi in USB fisico", "sharing devices as physical USB"),
                "winget install dorssel.usbipd-win".into(),
            )
            .fix("pkg:usbipd"));
        } else if cfg!(target_os = "linux") {
            out.push(tool(srv, "usbip", find_tool("usbip", &["/usr/sbin/usbip"]), tr!("condividere i dispositivi in USB fisico", "sharing devices as physical USB"), "sudo apt install usbip".into()).fix("pkg:usbip"));
            out.push(if module_loaded("usbip_host") {
                check(srv, "usbip-host", Status::Ok, tr!("modulo del kernel caricato", "kernel module loaded"), None)
            } else {
                check(srv, "usbip-host", Status::Fail, tr!("modulo del kernel non caricato", "kernel module not loaded"), Some("sudo modprobe usbip-host".into())).fix("module:usbip-host")
            });
        }
        if !cfg!(target_os = "macos") {
            out.push(if tcp_open(lanusb_core::USBIP_PORT) {
                check(srv, tr!("Demone USB/IP", "USB/IP daemon"), Status::Ok, tr!("in ascolto sulla porta 3240", "listening on port 3240"), None)
            } else {
                check(
                    srv,
                    tr!("Demone USB/IP", "USB/IP daemon"),
                    Status::Warn,
                    tr!("porta 3240 chiusa: i client non possono collegare i dispositivi in USB fisico", "port 3240 closed: clients cannot attach devices as physical USB"),
                    Some(if cfg!(windows) { tr!("servizio «usbipd» di Windows avviato?", "is the Windows “usbipd” service running?").into() } else { "sudo systemctl restart lanusb-usbipd".into() }),
                )
                .fix("usbipd")
            });
            // Il tunnel lo apre il servizio di LanUSB.
            out.push(if tcp_open(lanusb_core::TUNNEL_PORT) {
                check(srv, tr!("Tunnel USB/IP cifrato", "Encrypted USB/IP tunnel"), Status::Ok, tr!("in ascolto sulla porta 7343: solo i client abbinati collegano i dispositivi", "listening on port 7343: only paired clients attach devices"), None)
            } else {
                check(
                    srv,
                    tr!("Tunnel USB/IP cifrato", "Encrypted USB/IP tunnel"),
                    Status::Warn,
                    tr!("porta 7343 chiusa: il servizio di LanUSB è avviato? (un altro programma la usa?)", "port 7343 closed: is the LanUSB service running? (is another program using it?)"),
                    None,
                )
            });
        }
        out.push(tool(
            srv,
            "ffmpeg",
            crate::video::find_ffmpeg(),
            tr!("webcam condivise e App remote", "shared webcams and remote apps"),
            if cfg!(windows) {
                "winget install Gyan.FFmpeg".into()
            } else if cfg!(target_os = "macos") {
                "brew install ffmpeg".into()
            } else {
                "sudo apt install ffmpeg".into()
            },
        )
        .fix("pkg:ffmpeg"));
        // Solo per le fotocamere: un avviso, non un errore.
        #[cfg(not(windows))]
        out.push(match find_tool("gphoto2", &[]) {
            Some(p) => check(srv, "gphoto2", Status::Ok, p.display().to_string(), None),
            None => check(
                srv,
                "gphoto2",
                Status::Warn,
                tr!("manca: serve solo per condividere le fotocamere (foto, scatto, mirino)", "missing: only needed to share cameras (photos, shooting, live view)"),
                Some(if cfg!(target_os = "macos") { "brew install gphoto2".into() } else { "sudo apt install gphoto2".into() }),
            )
            .fix("pkg:gphoto2"),
        });
        #[cfg(target_os = "linux")]
        {
            out.push(tool(srv, "xdotool", find_tool("xdotool", &[]), tr!("mouse e tastiera delle App remote", "mouse and keyboard of remote apps"), "sudo apt install xdotool".into()).fix("pkg:xdotool"));
            // Driver liberi: le DNP e molte Epson/Canon stampano da Debian.
            let gp = ["/usr/lib/cups/driver", "/usr/lib/cups/backend"].iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().any(|e| e.file_name().to_string_lossy().starts_with("gutenprint"));
            out.push(if gp {
                check(srv, "Gutenprint", Status::Ok, tr!("driver di stampa per DNP, Epson, Canon e altre", "print drivers for DNP, Epson, Canon and others"), None)
            } else {
                check(
                    srv,
                    "Gutenprint",
                    Status::Warn,
                    tr!(
                        "manca: driver liberi per stampare da questo server con DNP (DS40, DS80, DS620, DS820, RX1, QW410), Epson SL-D700 e molte altre",
                        "missing: free drivers to print from this server with DNP (DS40, DS80, DS620, DS820, RX1, QW410), Epson SL-D700 and many more"
                    ),
                    Some("sudo apt install printer-driver-gutenprint".into()),
                )
                .fix("pkg:gutenprint")
            });
            let x = find_tool("Xvfb", &[]);
            out.push(match x {
                Some(p) => check(srv, "Xvfb", Status::Ok, p.display().to_string(), None),
                None => check(srv, "Xvfb", Status::Warn, tr!("manca: le App remote in modalità Nascosto restano visibili (Specchio)", "missing: remote apps in Hidden mode stay visible (Mirror)"), Some("sudo apt install xvfb".into())).fix("pkg:xvfb"),
            });
        }
        #[cfg(windows)]
        out.push(if !crate::server_admin::ServerSettings::system().virtual_screen {
            check(srv, tr!("Schermo virtuale", "Virtual screen"), Status::Ok, tr!("disattivato nella pagina Server: le App remote in modalità Nascosto restano visibili", "switched off in the Server page: remote apps in Hidden mode stay visible"), None)
        } else if crate::remote::win::virtual_display_present() || crate::remote::win::virtual_monitor_waiting() {
            check(srv, tr!("Schermo virtuale", "Virtual screen"), Status::Ok, tr!("pronto: compare solo mentre un programma Nascosto è aperto", "ready: it only appears while a Hidden program is open"), None)
        } else {
            let state = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &lanusb_core::system_changes::virtual_display_state_script()]).unwrap_or_else(|e| e);
            check(srv, tr!("Schermo virtuale", "Virtual screen"), Status::Warn, virtual_display_problem(&state), Some("lanusb system virtual-display".into())).fix("virtual-display")
        });
    }

    // ---------------------------------------------------------- postazione
    if is_client {
        if cfg!(windows) {
            out.push(tool(
                cli,
                "usbip-win2",
                Some(lanusb_core::system_changes::usbip_win2_exe()).filter(|p| p.is_file()),
                tr!("usare i dispositivi in USB fisico", "using devices as physical USB"),
                tr!("si installa con LanUSB (programma usbip-win2, firmato)", "installed with LanUSB (usbip-win2, signed)").into(),
            )
            .fix("pkg:usbip-win2"));
        } else if cfg!(target_os = "linux") {
            out.push(tool(cli, "usbip", find_tool("usbip", &["/usr/sbin/usbip"]), tr!("usare i dispositivi in USB fisico", "using devices as physical USB"), "sudo apt install usbip".into()).fix("pkg:usbip"));
            out.push(if module_loaded("vhci_hcd") {
                check(cli, "vhci-hcd", Status::Ok, tr!("modulo del kernel caricato", "kernel module loaded"), None)
            } else {
                check(cli, "vhci-hcd", Status::Warn, tr!("modulo del kernel non caricato (si carica al primo uso)", "kernel module not loaded (loaded at first use)"), Some("sudo modprobe vhci-hcd".into())).fix("module:vhci-hcd")
            });
        }
        if cfg!(windows) {
            let name = tr!("Unità di rete (WebDAV)", "Network drives (WebDAV)");
            let why = Some(tr!("serve per «Collega come unità» delle chiavette in AutoShare", "needed for “Connect as drive” of USB drives in AutoShare").into());
            out.push(match webdav_state() {
                None => check(cli, name, Status::Warn, tr!("servizio WebClient assente (Windows Server: funzionalità «Client WebDAV»)", "WebClient service missing (Windows Server: “WebDAV Redirector” feature)"), why),
                Some(w) if w.disabled => check(cli, name, Status::Warn, tr!("servizio WebClient disattivato", "WebClient service disabled"), why).fix("webdav"),
                Some(w) if w.limit < u32::MAX as u64 => check(cli, name, Status::Warn, tr!(format!("file oltre {} MB non si aprono", w.limit / 1_000_000), format!("files over {} MB do not open", w.limit / 1_000_000)), why).fix("webdav"),
                Some(_) => check(cli, name, Status::Ok, tr!("pronte (servizio WebClient)", "ready (WebClient service)"), None),
            });
        }
        let vname = tr!("Webcam virtuale", "Virtual webcam");
        out.push(match crate::vcam::status() {
            Ok(d) => check(cli, vname, Status::Ok, d, None),
            Err(e) if cfg!(target_os = "macos") => check(cli, vname, Status::Warn, e, Some(tr!("la webcam si guarda nella finestra di LanUSB", "the webcam can be watched in the LanUSB window").into())),
            Err(e) => check(
                cli,
                vname,
                Status::Warn,
                e,
                Some(tr!("serve per usare le webcam del server in Zoom, Teams e nei programmi di acquisizione", "needed to use the server's webcams in Zoom, Teams and capture programs").into()),
            )
            .fix("vcam"),
        });
        let known = connector.known();
        if known.servers.is_empty() {
            out.push(check(
                cli,
                tr!("Server abbinati", "Paired servers"),
                Status::Warn,
                tr!("nessuno", "none"),
                Some(tr!("Server → Cerca in rete → Abbina", "Servers → Search the network → Pair").into()),
            )
            .fix("page:server"));
        }
        for k in &known.servers {
            let r = tokio::time::timeout(Duration::from_secs(6), async {
                let api = connector.connect(Some(&k.id)).await?;
                let (skew, ms) = api.clock_and_latency().await?;
                anyhow::Ok((api.host_port(), skew, ms))
            })
            .await;
            if let Ok(Ok((_, Some(skew), _))) = &r {
                // I passaggi automatici contano i secondi: l'orologio conta.
                let name = format!("{} · {}", tr!("Orologio", "Clock"), k.name);
                out.push(if skew.abs() <= 3 {
                    check(cli, &name, Status::Ok, tr!(format!("allineato al server ({skew:+} s)"), format!("in step with the server ({skew:+} s)")), None)
                } else {
                    check(
                        cli,
                        &name,
                        Status::Warn,
                        tr!(format!("sfasato di {} s rispetto al server", skew.abs()), format!("{} s off compared to the server", skew.abs())),
                        Some(tr!("può ritardare i passaggi automatici di qualche secondo", "it can delay automatic hand-overs by a few seconds").into()),
                    )
                    .fix("clock")
                });
            }
            out.push(match r {
                Ok(Ok((addr, _, ms))) => check(cli, &tr!(format!("Server «{}»", k.name), format!("Server “{}”", k.name)), if ms > 200 { Status::Warn } else { Status::Ok }, format!("{} {addr} · {ms} ms", tr!("raggiungibile a", "reachable at")), (ms > 200).then(|| tr!("rete lenta: meglio il cavo che il Wi-Fi", "slow network: cable is better than Wi-Fi").into())),
                Ok(Err(e)) => check(
                    cli,
                    &tr!(format!("Server «{}»", k.name), format!("Server “{}”", k.name)),
                    Status::Fail,
                    format!("{e:#}"),
                    Some(tr!("è acceso, con LanUSB avviato, nella stessa rete?", "is it on, with LanUSB running, on the same network?").into()),
                ),
                Err(_) => check(cli, &tr!(format!("Server «{}»", k.name), format!("Server “{}”", k.name)), Status::Fail, tr!("nessuna risposta in 6 secondi", "no answer within 6 seconds"), None),
            });
        }
    }

    // ---------------------------------------------------------- rete
    let found = crate::discovery::search(Duration::from_millis(1500)).await;
    out.push(if found.is_empty() {
        check(
            net,
            tr!("Ricerca dei server", "Server search"),
            if is_client { Status::Warn } else { Status::Ok },
            tr!("nessun server risponde in rete", "no server answers on the network"),
            is_client.then(|| tr!("firewall o rete che blocca la ricerca (UDP 7341-7342)? Si può abbinare anche con nome o indirizzo", "firewall or network blocking the search (UDP 7341-7342)? You can also pair by name or address").into()),
        )
    } else {
        let names: Vec<String> = found.iter().map(|f| format!("{} ({})", f.reply.name, f.address())).collect();
        check(net, tr!("Ricerca dei server", "Server search"), Status::Ok, names.join(", "), None)
    });
    #[cfg(windows)]
    {
        // Profilo della regola: "Any" dalla versione 0.3.2 (prima solo reti
        // private e di dominio, ma nei laboratori la rete è spesso «pubblica»).
        let profile = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", "(Get-NetFirewallRule -DisplayName 'LanUSB' -ErrorAction SilentlyContinue | Select-Object -First 1).Profile"]).unwrap_or_default();
        let public = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", "@(Get-NetConnectionProfile | Where-Object NetworkCategory -eq 'Public').Count"]).ok().and_then(|o| o.trim().parse::<u32>().ok()).unwrap_or(0) > 0;
        // Se PowerShell non risponde si chiede a netsh (come fa l'installazione):
        // niente «regola assente» quando la regola c'è.
        let netsh_has = |rule: &str| run("netsh", &["advfirewall", "firewall", "show", "rule", &format!("name={rule}")]).is_ok();
        let profile = match profile.trim() {
            "" if netsh_has(lanusb_core::system_changes::FIREWALL_RULE) => "Any",
            p => p,
        }
        .to_string();
        let profile = profile.as_str();
        let ps_count = |script: &str| run("powershell", &["-NoProfile", "-NonInteractive", "-Command", script]).ok().and_then(|o| o.trim().parse::<u32>().ok()).unwrap_or(0);
        let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.to_string_lossy().into_owned())).unwrap_or_default();
        let blocked = ps_count(&format!(
            "@(Get-NetFirewallApplicationFilter -ErrorAction SilentlyContinue | Where-Object {{ $_.Program -like '{}\\lanusb*.exe' }} | Get-NetFirewallRule -ErrorAction SilentlyContinue | Where-Object {{ $_.Direction -eq 'Inbound' -and $_.Action -eq 'Block' -and $_.Enabled -eq 'True' -and $_.DisplayName -notlike 'LanUSB*' }}).Count",
            lanusb_core::text::ps_escape(&exe_dir)
        ));
        let ports = ps_count(&format!("@(Get-NetFirewallRule -DisplayName '{}' -ErrorAction SilentlyContinue).Count", lanusb_core::system_changes::FIREWALL_RULE_TCP)) > 0 || netsh_has(lanusb_core::system_changes::FIREWALL_RULE_TCP);
        out.push(if profile.is_empty() {
            check(net, "Firewall", Status::Warn, tr!("regola «LanUSB» assente: i client non trovano questo PC", "“LanUSB” rule missing: clients cannot find this PC"), None).fix("setup")
        } else if profile != "Any" && public {
            check(
                net,
                "Firewall",
                Status::Warn,
                tr!("la rete è «pubblica» e la regola di LanUSB vale solo per reti private: ricerca e collegamento bloccati", "the network is “public” and the LanUSB rule only covers private networks: search and connection blocked"),
                None,
            )
            .fix("setup")
        } else if blocked > 0 {
            check(
                net,
                "Firewall",
                Status::Warn,
                tr!(format!("{blocked} regole del firewall bloccano LanUSB (create da Windows quando si è risposto «Annulla»)"), format!("{blocked} firewall rules block LanUSB (created by Windows when someone answered “Cancel”)")),
                None,
            )
            .fix("setup")
        } else if !ports {
            check(net, "Firewall", Status::Warn, tr!("mancano le regole per porte di LanUSB (7340, 7343, 7345, 7341-7342)", "LanUSB port rules missing (7340, 7343, 7345, 7341-7342)"), None).fix("setup")
        } else {
            check(net, "Firewall", Status::Ok, tr!("regole di LanUSB presenti (solo dalla rete locale)", "LanUSB rules present (local network only)"), None)
        });
        if crate::config::InstallConfig::load().role.is_some_and(|r| r.server()) {
            let block = run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &format!("@(Get-NetFirewallRule -DisplayName '{}' -ErrorAction SilentlyContinue).Count", lanusb_core::system_changes::FIREWALL_RULE_BLOCK_USBIP)]).ok().and_then(|o| o.trim().parse::<u32>().ok()).unwrap_or(0) > 0
                || netsh_has(lanusb_core::system_changes::FIREWALL_RULE_BLOCK_USBIP);
            out.push(if block {
                check(net, "USB/IP", Status::Ok, tr!("porta 3240 chiusa alla rete: si passa solo dal tunnel cifrato", "port 3240 closed to the network: only the encrypted tunnel gets through"), None)
            } else {
                check(net, "USB/IP", Status::Warn, tr!("porta 3240 aperta alla rete: chiunque può provare a collegarsi senza cifratura", "port 3240 open to the network: anyone can try to connect without encryption"), None).fix("setup")
            });
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(o) = std::process::Command::new("ufw").arg("status").output() {
            let s = lanusb_core::text::decode(&o.stdout).to_lowercase();
            if s.contains("active") && !s.contains("inactive") {
                out.push(if s.contains(&lanusb_core::CONTROL_PORT.to_string()) {
                    check(net, "ufw", Status::Ok, tr!("porte di LanUSB aperte", "LanUSB ports open"), None)
                } else {
                    check(net, "ufw", Status::Warn, tr!("ufw attivo senza le porte di LanUSB", "ufw active without the LanUSB ports"), Some("sudo ufw allow 7340/tcp; sudo ufw allow 7343/tcp; sudo ufw allow 7341:7342/udp".into())).fix("setup")
                });
            }
        }
    }
    out
}

/// Testo per la riga di comando.
pub fn render(checks: &[Check]) -> String {
    let mut s = String::new();
    let mut area = "";
    for c in checks {
        if c.area != area {
            area = &c.area;
            s.push_str(&format!("\n{area}\n"));
        }
        let mark = match c.status {
            Status::Ok => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
        };
        s.push_str(&format!("  {mark} {}: {}\n", c.name, c.detail));
        if let Some(h) = &c.hint {
            s.push_str(&format!("      → {h}\n"));
        }
        if let Some(f) = c.fix.as_ref().filter(|f| !f.id.starts_with("page:")) {
            s.push_str(&format!("      ⚙ {}: lanusb doctor --fix {}\n", f.label, f.id));
        }
    }
    let bad = checks.iter().filter(|c| c.status == Status::Fail).count();
    let warn = checks.iter().filter(|c| c.status == Status::Warn).count();
    s.push_str(&match (bad, warn) {
        (0, 0) => tr!("\nTutto a posto.\n".to_string(), "\nAll good.\n".to_string()),
        _ => tr!(format!("\nProblemi: {bad} · avvisi: {warn}\n"), format!("\nProblems: {bad} · warnings: {warn}\n")),
    });
    s
}

/// Stato del client WebDAV di Windows (None = servizio assente).
struct WebDav {
    disabled: bool,
    /// Dimensione massima dei file (predefinita 50 MB).
    limit: u64,
}

fn webdav_state() -> Option<WebDav> {
    if !cfg!(windows) {
        return None;
    }
    use lanusb_core::system_changes::parse_reg_query;
    let svc = run("reg", &["query", r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient", "/v", "Start"]).ok()?;
    let start = parse_reg_query(&svc, "Start").and_then(|d| u64::from_str_radix(d.data.trim_start_matches("0x"), 16).ok()).unwrap_or(3);
    let limit = run("reg", &["query", r"HKLM\SYSTEM\CurrentControlSet\Services\WebClient\Parameters", "/v", "FileSizeLimitInBytes"])
        .ok()
        .and_then(|o| parse_reg_query(&o, "FileSizeLimitInBytes"))
        .and_then(|d| u64::from_str_radix(d.data.trim_start_matches("0x"), 16).ok())
        .unwrap_or(50_000_000);
    Some(WebDav { disabled: start == 4, limit })
}

#[cfg(test)]
mod virtual_display_tests {
    use super::virtual_display_problem;

    #[test]
    fn reasons() {
        assert!(virtual_display_problem("none").contains("non installato") || virtual_display_problem("none").contains("not installed"));
        assert!(virtual_display_problem("OK 0").contains("duplicat"));
        let e = virtual_display_problem("Error 52");
        assert!(e.contains("52") && (e.contains("firma") || e.contains("signature")));
        assert!(virtual_display_problem("Unknown 28").contains("28"));
    }
}
