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
}

fn check(area: &str, name: &str, status: Status, detail: impl Into<String>, hint: Option<String>) -> Check {
    Check { area: area.into(), name: name.into(), status, detail: detail.into(), hint }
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
    let srv = tr!("Principale", "Main PC");
    let cli = tr!("Postazione", "Workstation");
    let net = tr!("Rete", "Network");

    // ---------------------------------------------------------- questo PC
    let (is_server, is_client) = match &cfg.role {
        Some(r) => (r.server(), r.client()),
        // Riga di comando: principale se il servizio risponde qui.
        None => (tcp_open(lanusb_core::CONTROL_PORT), true),
    };
    out.push(match &cfg.role {
        Some(_) => {
            let role = match (is_server, is_client) {
                (true, true) => tr!("principale e postazione", "main PC and workstation"),
                (true, false) => tr!("principale", "main PC"),
                _ => tr!("postazione", "workstation"),
            };
            let auto = match (cfg.starts_client(), cfg.starts_server()) {
                (true, true) => tr!("avvio automatico: postazione e principale", "automatic start: workstation and main PC"),
                (true, false) => tr!("avvio automatico: postazione", "automatic start: workstation"),
                (false, true) => tr!("avvio automatico: principale", "automatic start: main PC"),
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
        ),
    });

    // ---------------------------------------------------------- principale
    if is_server {
        if cfg.role.is_some() && !cfg.starts_server() {
            out.push(check(
                srv,
                tr!("Avvio automatico", "Automatic start"),
                Status::Warn,
                tr!("spento: il principale non condivide i dispositivi", "off: the main PC does not share the devices"),
                Some(tr!("riaccendilo in Impostazioni → Avvio automatico", "switch it on in Settings → Automatic start").into()),
            ));
        }
        let info = async {
            let api = crate::client::ApiClient::new("127.0.0.1").ok()?;
            tokio::time::timeout(Duration::from_secs(3), api.info()).await.ok()?.ok()
        }
        .await;
        out.push(match info {
            Some(i) => check(srv, tr!("Servizio", "Service"), Status::Ok, format!("«{}» · LanUSB {} · {} · {}", i.name, i.version, i.backend, tr!("porta 7340", "port 7340")), None),
            None => check(
                srv,
                tr!("Servizio", "Service"),
                Status::Fail,
                tr!("non risponde sulla porta 7340", "does not answer on port 7340"),
                Some(if cfg!(windows) {
                    tr!("Utilità di pianificazione → LanUSB → Servizio → Esegui (o riavvia il PC)", "Task Scheduler → LanUSB → Servizio → Run (or restart the PC)").into()
                } else if cfg!(target_os = "macos") {
                    "sudo launchctl kickstart -k system/local.lanusb.service".into()
                } else {
                    "sudo systemctl restart lanusb".into()
                }),
            ),
        });
        if cfg!(windows) {
            out.push(tool(
                srv,
                "usbipd-win",
                find_tool("usbipd", &[r"C:\Program Files\usbipd-win\usbipd.exe"]),
                tr!("condividere i dispositivi in USB fisico", "sharing devices as physical USB"),
                "winget install dorssel.usbipd-win".into(),
            ));
        } else if cfg!(target_os = "linux") {
            out.push(tool(srv, "usbip", find_tool("usbip", &["/usr/sbin/usbip"]), tr!("condividere i dispositivi in USB fisico", "sharing devices as physical USB"), "sudo apt install usbip".into()));
            out.push(if module_loaded("usbip_host") {
                check(srv, "usbip-host", Status::Ok, tr!("modulo del kernel caricato", "kernel module loaded"), None)
            } else {
                check(srv, "usbip-host", Status::Fail, tr!("modulo del kernel non caricato", "kernel module not loaded"), Some("sudo modprobe usbip-host".into()))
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
                    tr!("porta 3240 chiusa: le postazioni non possono collegare i dispositivi in USB fisico", "port 3240 closed: workstations cannot attach devices as physical USB"),
                    Some(if cfg!(windows) { tr!("servizio «usbipd» di Windows avviato?", "is the Windows «usbipd» service running?").into() } else { "sudo systemctl restart lanusb-usbipd".into() }),
                )
            });
        }
        out.push(tool(
            srv,
            "ffmpeg",
            crate::video::find_ffmpeg(),
            tr!("webcam condivise e App remote", "shared webcams and remote apps"),
            if cfg!(windows) { "winget install Gyan.FFmpeg".into() } else { "sudo apt install ffmpeg".into() },
        ));
        #[cfg(target_os = "linux")]
        {
            out.push(tool(srv, "xdotool", find_tool("xdotool", &[]), tr!("mouse e tastiera delle App remote", "mouse and keyboard of remote apps"), "sudo apt install xdotool".into()));
            let x = find_tool("Xvfb", &[]);
            out.push(match x {
                Some(p) => check(srv, "Xvfb", Status::Ok, p.display().to_string(), None),
                None => check(srv, "Xvfb", Status::Warn, tr!("manca: le App remote in modalità Nascosto restano visibili (Specchio)", "missing: remote apps in Hidden mode stay visible (Mirror)"), Some("sudo apt install xvfb".into())),
            });
        }
        #[cfg(windows)]
        out.push(if crate::remote::win::virtual_display_present() {
            check(srv, tr!("Schermo virtuale", "Virtual screen"), Status::Ok, tr!("presente: modalità Nascosto disponibile", "present: Hidden mode available"), None)
        } else {
            check(
                srv,
                tr!("Schermo virtuale", "Virtual screen"),
                Status::Warn,
                tr!("assente: le App remote in modalità Nascosto restano visibili (Specchio)", "missing: remote apps in Hidden mode stay visible (Mirror)"),
                Some("lanusb system virtual-display".into()),
            )
        });
    }

    // ---------------------------------------------------------- postazione
    if is_client {
        if cfg!(windows) {
            out.push(tool(
                cli,
                "usbip-win2",
                find_tool("usbip", &[r"C:\Program Files\USBip\usbip.exe"]),
                tr!("usare i dispositivi in USB fisico", "using devices as physical USB"),
                tr!("si installa con LanUSB (programma usbip-win2, firmato)", "installed with LanUSB (usbip-win2, signed)").into(),
            ));
        } else if cfg!(target_os = "linux") {
            out.push(tool(cli, "usbip", find_tool("usbip", &["/usr/sbin/usbip"]), tr!("usare i dispositivi in USB fisico", "using devices as physical USB"), "sudo apt install usbip".into()));
            out.push(if module_loaded("vhci_hcd") {
                check(cli, "vhci-hcd", Status::Ok, tr!("modulo del kernel caricato", "kernel module loaded"), None)
            } else {
                check(cli, "vhci-hcd", Status::Warn, tr!("modulo del kernel non caricato (si carica al primo uso)", "kernel module not loaded (loaded at first use)"), Some("sudo modprobe vhci-hcd".into()))
            });
        }
        let known = connector.known();
        if known.servers.is_empty() {
            out.push(check(
                cli,
                tr!("Principali abbinati", "Paired main PCs"),
                Status::Warn,
                tr!("nessuno", "none"),
                Some(tr!("Principali → Cerca in rete → Abbina", "Main PCs → Search the network → Pair").into()),
            ));
        }
        for k in &known.servers {
            let r = tokio::time::timeout(Duration::from_secs(6), async {
                let api = connector.connect(Some(&k.id)).await?;
                api.hello(None).await.map(|_| api.host_port())
            })
            .await;
            out.push(match r {
                Ok(Ok(addr)) => check(cli, &format!("{} «{}»", tr!("Principale", "Main PC"), k.name), Status::Ok, format!("{} {addr}", tr!("raggiungibile a", "reachable at")), None),
                Ok(Err(e)) => check(
                    cli,
                    &format!("{} «{}»", tr!("Principale", "Main PC"), k.name),
                    Status::Fail,
                    format!("{e:#}"),
                    Some(tr!("è acceso, con LanUSB avviato, nella stessa rete?", "is it on, with LanUSB running, on the same network?").into()),
                ),
                Err(_) => check(cli, &format!("{} «{}»", tr!("Principale", "Main PC"), k.name), Status::Fail, tr!("nessuna risposta in 6 secondi", "no answer within 6 seconds"), None),
            });
        }
    }

    // ---------------------------------------------------------- rete
    let found = crate::discovery::search(Duration::from_millis(1500)).await;
    out.push(if found.is_empty() {
        check(
            net,
            tr!("Ricerca dei principali", "Main PC search"),
            if is_client { Status::Warn } else { Status::Ok },
            tr!("nessun principale risponde in rete", "no main PC answers on the network"),
            is_client.then(|| tr!("firewall o rete che blocca la ricerca (UDP 7341-7342)? Si può abbinare anche con nome o indirizzo", "firewall or network blocking the search (UDP 7341-7342)? You can also pair by name or address").into()),
        )
    } else {
        let names: Vec<String> = found.iter().map(|f| format!("{} ({})", f.reply.name, f.address())).collect();
        check(net, tr!("Ricerca dei principali", "Main PC search"), Status::Ok, names.join(", "), None)
    });
    #[cfg(windows)]
    {
        let ok = std::process::Command::new("netsh").args(["advfirewall", "firewall", "show", "rule", "name=LanUSB"]).output().is_ok_and(|o| o.status.success());
        out.push(if ok {
            check(net, "Firewall", Status::Ok, tr!("regole di LanUSB presenti (reti private e di dominio)", "LanUSB rules present (private and domain networks)"), None)
        } else {
            check(
                net,
                "Firewall",
                Status::Warn,
                tr!("regola «LanUSB» assente", "«LanUSB» rule missing"),
                Some(tr!("reinstalla LanUSB; la rete deve essere «privata» in Windows", "reinstall LanUSB; the network must be «private» in Windows").into()),
            )
        });
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(o) = std::process::Command::new("ufw").arg("status").output() {
            let s = String::from_utf8_lossy(&o.stdout).to_lowercase();
            if s.contains("active") && !s.contains("inactive") {
                out.push(if s.contains(&lanusb_core::CONTROL_PORT.to_string()) {
                    check(net, "ufw", Status::Ok, tr!("porte di LanUSB aperte", "LanUSB ports open"), None)
                } else {
                    check(net, "ufw", Status::Warn, tr!("ufw attivo senza le porte di LanUSB", "ufw active without the LanUSB ports"), Some("sudo ufw allow 7340/tcp; sudo ufw allow 3240/tcp; sudo ufw allow 7341:7342/udp".into()))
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
    }
    let bad = checks.iter().filter(|c| c.status == Status::Fail).count();
    let warn = checks.iter().filter(|c| c.status == Status::Warn).count();
    s.push_str(&match (bad, warn) {
        (0, 0) => tr!("\nTutto a posto.\n".to_string(), "\nAll good.\n".to_string()),
        _ => tr!(format!("\nProblemi: {bad} · avvisi: {warn}\n"), format!("\nProblems: {bad} · warnings: {warn}\n")),
    });
    s
}
