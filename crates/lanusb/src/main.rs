//! `lanusb`: riga di comando e servizio.
//!
//! ```text
//! lanusb server                       # sul PC a cui sono collegati i dispositivi
//! lanusb devices --server pc-stampa   # elenco e stato
//! lanusb use "V700" --server pc-stampa
//! lanusb settings "V700" --mode auto-share --process EpsonScan2.exe
//! lanusb identify "V700" --server pc-stampa   # come comunica e cosa consiglia
//! lanusb apps --server pc-lab                 # programmi offerti a questa postazione
//! lanusb shortcuts --server pc-lab            # crea/aggiorna le icone (menu e desktop)
//! lanusb open-app "Epson Scan" --server pc-lab
//! ```

use anyhow::{bail, Context};
use clap::{Parser, Subcommand, ValueEnum};
use lanusb::client::{self, ApiClient, UseEnd, UseEvent, UseOptions};
use lanusb::format;
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::backend::client::{ClientBackend, UsbipClient};
use lanusb_core::backend::mock::{MockBackend, MockClient};
use lanusb_core::backend::HostBackend;
use lanusb_core::model::{DeviceKind, Mode, Priority};
use lanusb_core::system_changes::Role;
use lanusb_core::probe::{CameraInUseProbe, PrintQueueProbe, ProbeSet, ProcessProbe};
use lanusb_core::time::Dur;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "lanusb", version, about = "Condivisione di dispositivi USB in rete locale")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum BackendChoice {
    /// Windows: usbipd-win; Linux/Debian: usbip del kernel.
    Auto,
    Usbipd,
    Linux,
    /// Dispositivi finti per prove e demo.
    Mock,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    /// USB fisico: una postazione alla volta, passaggio automatico.
    Physical,
    /// AutoShare: più postazioni insieme.
    AutoShare,
    Disabled,
}

#[derive(Subcommand)]
enum Cmd {
    /// Avvia il servizio sul PC a cui sono collegati i dispositivi.
    Server {
        #[arg(long, default_value = "0.0.0.0:7340")]
        bind: String,
        /// Nome mostrato alle postazioni (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "auto")]
        backend: BackendChoice,
    },
    /// Elenca i dispositivi di un server e il loro stato.
    Devices {
        #[arg(long, default_value = "localhost")]
        server: String,
    },
    /// Riconoscimento: come comunica il dispositivo, driver, programmi
    /// installati e modalità consigliata.
    Identify {
        device: String,
        #[arg(long, default_value = "localhost")]
        server: String,
        /// Stampa il profilo completo in JSON.
        #[arg(long)]
        json: bool,
    },
    /// Usa un dispositivo da questa postazione (attende il turno, collega,
    /// segnala il lavoro in corso, cede quando serve). CTRL+C per rilasciarlo.
    Use {
        /// Nome, parte del nome, chiave o busid del dispositivo.
        device: String,
        #[arg(long, default_value = "localhost")]
        server: String,
        /// Nome di questa postazione (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
        /// Richiesta urgente: chi lo usa ha metà del tempo per cederlo.
        #[arg(long)]
        urgent: bool,
        /// Dispositivo in AutoShare: prendilo comunque in USB fisico
        /// (prestito per manutenzione).
        #[arg(long)]
        borrow: bool,
        /// Programmi che indicano che il dispositivo è in uso (oltre a quelli
        /// configurati sul server).
        #[arg(long = "process")]
        processes: Vec<String>,
        /// Coda di stampa locale del dispositivo: lavori presenti = lavoro in corso.
        #[arg(long)]
        print_queue: Option<String>,
        /// Non collegare davvero (prove senza driver USB/IP).
        #[arg(long, hide = true)]
        mock_client: bool,
    },
    /// Mostra o modifica le impostazioni di un dispositivo (solo sul PC server).
    Settings {
        device: String,
        #[arg(long, default_value = "localhost")]
        server: String,
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        /// Nome mostrato.
        #[arg(long)]
        display_name: Option<String>,
        /// Tipo di dispositivo (se riconosciuto male).
        #[arg(long, value_parser = parse_kind)]
        kind: Option<DeviceKind>,
        /// Coda di stampa del server per AutoShare ("" per togliere).
        #[arg(long)]
        printer_queue: Option<String>,
        /// Programmi che indicano "in uso" (sostituisce l'elenco; "" per svuotare).
        #[arg(long = "process")]
        processes: Option<Vec<String>>,
        /// Consenti il prestito in USB fisico in AutoShare.
        #[arg(long)]
        allow_borrow: Option<bool>,
        /// Secondi concessi dopo una richiesta di passaggio.
        #[arg(long)]
        grace: Option<f64>,
        /// Secondi di inattività dopo cui passa a chi aspetta.
        #[arg(long)]
        idle_with_queue: Option<f64>,
        /// Secondi di inattività senza coda dopo cui si libera (0 = mai).
        #[arg(long)]
        idle_alone: Option<f64>,
        /// Secondi massimi di attesa per un lavoro in corso.
        #[arg(long)]
        busy_max: Option<f64>,
        /// Priorità di una postazione: NOME=low|normal|high (ripetibile).
        #[arg(long = "priority", value_parser = parse_priority)]
        priorities: Vec<(String, Priority)>,
    },
    /// Code di stampa disponibili sul PC server.
    PrintQueues {
        #[arg(long, default_value = "localhost")]
        server: String,
    },
    /// App remote offerte a questa postazione da un principale.
    Apps {
        #[arg(long, default_value = "localhost")]
        server: String,
        /// Nome di questa postazione (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
    },
    /// Crea, aggiorna o toglie le icone delle App remote (menu e desktop).
    Shortcuts {
        /// Principali da cui prendere i programmi (ripetibile; vuoto = quelli già usati).
        #[arg(long = "server")]
        servers: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        /// Ripeti ogni N secondi (per tenerle aggiornate).
        #[arg(long)]
        watch: Option<u64>,
        /// Togli tutte le icone create da LanUSB.
        #[arg(long)]
        remove_all: bool,
    },
    /// Servizio di sistema (avviato all'accensione dall'installazione).
    #[command(hide = true)]
    Service,
    /// Agente nella sessione dell'utente: icone delle App remote, apertura
    /// dei programmi sul principale, avvisi di aggiornamento.
    #[command(hide = true)]
    Agent,
    /// Installazione e disinstallazione: modifiche al sistema (le usa
    /// l'installer).
    System {
        #[command(subcommand)]
        action: SystemAction,
    },
    /// Aggiornamenti (sul PC principale).
    Update {
        #[command(subcommand)]
        action: UpdateAction,
        #[arg(long, default_value = "localhost", global = true)]
        server: String,
    },
    /// Apre un'App remota (è il comando delle icone sul desktop).
    OpenApp {
        /// Identificativo o nome del programma.
        app: String,
        #[arg(long, default_value = "localhost")]
        server: String,
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum SystemAction {
    /// Configura il sistema dopo la copia dei file, annotando ogni modifica.
    Setup {
        #[arg(long, value_enum)]
        role: RoleArg,
        /// Principale a cui collegare questa postazione (ripetibile).
        #[arg(long = "server")]
        servers: Vec<String>,
        /// Principale: niente sospensione con l'alimentazione collegata.
        #[arg(long)]
        keep_awake: bool,
        /// Cartella dell'installazione (predefinita: quella di questo programma).
        #[arg(long)]
        install_dir: Option<PathBuf>,
    },
    /// Rimette il sistema com'era prima dell'installazione.
    Revert {
        /// Toglie anche dati, impostazioni, icone e registri di tutti gli
        /// utenti (disinstallazione completa).
        #[arg(long)]
        purge: bool,
    },
    /// Elenca le modifiche fatte al sistema.
    Changes,
    /// Installa il driver dello schermo virtuale (Windows, modalità Nascosto).
    VirtualDisplay {
        /// File .inf del pacchetto firmato.
        #[arg(long)]
        inf: PathBuf,
        /// Strumento per creare il dispositivo (nefconc.exe).
        #[arg(long)]
        nefcon: PathBuf,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum RoleArg {
    Server,
    Client,
    Both,
}

#[derive(Subcommand)]
enum UpdateAction {
    /// Versione attuale, ultima disponibile, pacchetti pronti.
    Status,
    /// Controlla adesso.
    Check,
    /// Installa adesso la versione scaricata.
    Install,
    /// Cambia le impostazioni.
    Settings {
        #[arg(long)]
        enabled: Option<bool>,
        /// Chiedi prima di installare (altrimenti automatico).
        #[arg(long)]
        ask: Option<bool>,
        #[arg(long)]
        every_hours: Option<u32>,
        #[arg(long)]
        repo: Option<String>,
        /// Token GitHub in sola lettura ("" per toglierlo; serve solo con repository privato).
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        prereleases: Option<bool>,
        /// Installa anche mentre i dispositivi sono in uso.
        #[arg(long)]
        anytime: Option<bool>,
    },
}

fn parse_kind(s: &str) -> Result<DeviceKind, String> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|_| "tipi: printer, scanner, webcam, still_camera, storage, audio, input, other".to_string())
}

fn parse_priority(s: &str) -> Result<(String, Priority), String> {
    let (name, p) = s.split_once('=').ok_or("formato: NOME=low|normal|high")?;
    let p = match p.to_ascii_lowercase().as_str() {
        "low" | "bassa" => Priority::Low,
        "normal" | "normale" => Priority::Normal,
        "high" | "alta" => Priority::High,
        _ => return Err("priorità: low, normal, high".into()),
    };
    Ok((name.to_string(), p))
}

fn default_data_dir() -> PathBuf {
    lanusb::config::data_dir()
}

fn host_backend(choice: BackendChoice) -> anyhow::Result<(Arc<dyn HostBackend>, bool)> {
    use lanusb_core::backend::{linux::LinuxHostBackend, usbipd::UsbipdBackend};
    Ok(match choice {
        BackendChoice::Usbipd => (Arc::new(UsbipdBackend::default()), true),
        BackendChoice::Linux => (Arc::new(LinuxHostBackend::default()), false),
        BackendChoice::Mock => (Arc::new(MockBackend::sample_lab()), true),
        BackendChoice::Auto if cfg!(windows) => (Arc::new(UsbipdBackend::default()), true),
        BackendChoice::Auto if cfg!(target_os = "linux") => (Arc::new(LinuxHostBackend::default()), false),
        BackendChoice::Auto => bail!("su questo sistema LanUSB funziona solo come postazione (client)"),
    })
}

/// CTRL+C, oppure arresto del servizio (SIGTERM su Linux/Debian, systemd).
async fn ctrl_c() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

#[tokio::main]
pub async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "lanusb=info,lanusb_core=info".into()))
        .with_target(false)
        .init();

    match Cli::parse().cmd {
        Cmd::Server { bind, name, data_dir, backend } => {
            run_server(&bind, name, data_dir, backend, false, ctrl_c()).await?;
        }

        Cmd::Service => {
            // Avviato all'accensione dal sistema (attività pianificata come
            // SYSTEM su Windows, systemd su Debian, launchd su macOS).
            let cfg = lanusb::config::InstallConfig::load();
            let role = cfg.role.clone().unwrap_or(Role::Server);
            tracing::info!("servizio LanUSB {} · ruolo {role:?}", lanusb_core::update::Version::current());
            if role.server() {
                run_server("0.0.0.0:7340", None, None, BackendChoice::Auto, cfg!(windows), ctrl_c()).await?;
            } else {
                lanusb::updater::follow_servers(cfg.servers.clone(), default_data_dir(), ctrl_c()).await;
            }
        }

        Cmd::Agent => run_agent().await?,

        Cmd::System { action } => system_command(action).await?,

        Cmd::Update { action, server } => {
            let api = ApiClient::new(&server)?;
            let st = match action {
                UpdateAction::Status => api.update_status().await?,
                UpdateAction::Check => api.update_check().await?,
                UpdateAction::Install => api.update_install().await?,
                UpdateAction::Settings { enabled, ask, every_hours, repo, token, prereleases, anytime } => {
                    let mut cur = api.update_status().await?.settings.unwrap_or_default();
                    if let Some(v) = enabled {
                        cur.enabled = v;
                    }
                    if let Some(a) = ask {
                        cur.mode = if a { lanusb_core::update::UpdateMode::Ask } else { lanusb_core::update::UpdateMode::Automatic };
                    }
                    if let Some(h) = every_hours {
                        cur.check_every_hours = h;
                    }
                    if let Some(r) = repo {
                        cur.repo = r;
                    }
                    if let Some(p) = prereleases {
                        cur.prereleases = p;
                    }
                    if let Some(a) = anytime {
                        cur.only_when_idle = !a;
                    }
                    cur.token = token;
                    api.update_settings(&cur).await?
                }
            };
            println!("{}", format::update_status(&st));
        }

        Cmd::Devices { server } => {
            let api = ApiClient::new(&server)?;
            let info = api.info().await?;
            let devs = api.devices().await?;
            println!("Server {} · LanUSB {} · {} · {} dispositivi\n", info.name, info.version, info.backend, devs.len());
            for d in &devs {
                println!("{}  [{}]", d.name, d.key);
                println!("    {} · {} · porta {}", d.kind.label_it(), d.mode.label_it(), d.busid);
                println!("    {}\n", format::device_status(d));
            }
        }

        Cmd::Identify { device, server, json } => {
            let api = ApiClient::new(&server)?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let p = api.profile(&d.key.0).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&p)?);
            } else {
                print!("{}", format::profile(&p));
            }
        }

        Cmd::Use { device, server, name, urgent, borrow, processes, print_queue, mock_client } => {
            let api = ApiClient::new(&server)?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            if let Some(hint) = client::shared_usage_hint(&d, &api.host()) {
                if !borrow {
                    println!("{hint}");
                    return Ok(());
                }
            }
            let settings = api.settings(&d.key.0).await.ok();
            let mut probes = ProbeSet::default();
            let mut names = processes;
            if let Some(s) = &settings {
                names.extend(s.busy_processes.iter().cloned());
            }
            // Programmi del produttore noti per questo dispositivo (catalogo).
            if let Ok(p) = api.profile(&d.key.0).await {
                names.extend(format::busy_patterns(&p));
            }
            if !names.is_empty() {
                probes.push(ProcessProbe::new(names));
            }
            if let Some(q) = print_queue {
                probes.push(PrintQueueProbe { queue: q, spooler: lanusb_core::spooler::system_spooler() });
            }
            if d.kind == DeviceKind::Webcam {
                probes.push(CameraInUseProbe);
            }
            let backend: Arc<dyn ClientBackend> = if mock_client { Arc::new(MockClient::default()) } else { Arc::new(UsbipClient::default()) };
            let opts = UseOptions { client_name: name.unwrap_or_else(client::default_client_name), urgent, ..Default::default() };
            println!("Richiedo {} come «{}»…", d.name, opts.client_name);
            let end = client::run_use(&api, &d, &opts, backend, probes, print_event, ctrl_c()).await?;
            match end {
                UseEnd::Released => println!("{} rilasciato.", d.name),
                UseEnd::Revoked(r) => println!("{} passato ad altri: {}.", d.name, r.label_it()),
                UseEnd::Lost => println!("Il server non riconosce più questa sessione (riavviato?)."),
            }
        }

        Cmd::Settings {
            device,
            server,
            mode,
            display_name,
            kind,
            printer_queue,
            processes,
            allow_borrow,
            grace,
            idle_with_queue,
            idle_alone,
            busy_max,
            priorities,
        } => {
            let api = ApiClient::new(&server)?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let mut s = api.settings(&d.key.0).await?;
            let before = s.clone();
            if let Some(m) = mode {
                s.mode = match m {
                    ModeArg::Physical => Mode::Physical,
                    ModeArg::AutoShare => Mode::AutoShare,
                    ModeArg::Disabled => Mode::Disabled,
                };
            }
            if let Some(n) = display_name {
                s.display_name = Some(n).filter(|n| !n.trim().is_empty());
            }
            if let Some(k) = kind {
                s.kind_override = Some(k);
            }
            if let Some(q) = printer_queue {
                s.printer_queue = Some(q).filter(|q| !q.trim().is_empty());
            }
            if let Some(p) = processes {
                s.busy_processes = p.into_iter().filter(|x| !x.trim().is_empty()).collect();
            }
            if let Some(b) = allow_borrow {
                s.policy.allow_exclusive_borrow = b;
            }
            let secs = |v: f64| Dur((v.max(0.0) * 1000.0) as u64);
            if let Some(v) = grace {
                s.policy.request_grace = secs(v);
            }
            if let Some(v) = idle_with_queue {
                s.policy.idle_handoff_with_queue = secs(v);
            }
            if let Some(v) = idle_alone {
                s.policy.idle_release_alone = (v > 0.0).then(|| secs(v));
            }
            if let Some(v) = busy_max {
                s.policy.busy_max_wait = secs(v);
            }
            for (c, p) in priorities {
                s.client_priorities.insert(c, p);
            }
            if s != before {
                api.put_settings(&d.key.0, &s).await?;
                println!("Impostazioni di {} salvate.", d.name);
            }
            println!("{}", serde_json::to_string_pretty(&s)?);
        }

        Cmd::PrintQueues { server } => {
            for q in ApiClient::new(&server)?.print_queues().await? {
                println!("{q}");
            }
        }

        Cmd::Apps { server, name } => {
            let name = name.unwrap_or_else(client::default_client_name);
            let offers = ApiClient::new(&server)?.apps(&name).await?;
            if offers.is_empty() {
                println!("Nessun programma offerto a {name}.");
            }
            for o in offers {
                println!("{} · {}{}  [{}]", o.name, o.device_name, if o.desktop { "  (icona sul desktop)" } else { "" }, o.id);
            }
        }

        Cmd::Shortcuts { servers, name, watch, remove_all } => {
            use lanusb_core::shortcuts::{default_places, Platform};
            let platform = Platform::current();
            let places = default_places(platform).context("cartelle dell'utente non trovate")?;
            if remove_all {
                let errors = lanusb::shortcuts_sync::remove_all(&places);
                errors.iter().for_each(|e| eprintln!("{e}"));
                println!("Icone di LanUSB tolte.");
                return Ok(());
            }
            let name = name.unwrap_or_else(client::default_client_name);
            let launcher = std::env::current_exe()?;
            loop {
                let r = lanusb::shortcuts_sync::sync(&servers, &name, &places, platform, &launcher).await;
                println!("Programmi offerti: {} · icone scritte: {} · tolte: {}", r.offered, r.written, r.removed);
                for (s, e) in &r.unreachable {
                    println!("{s} non raggiungibile ({e}): le sue icone restano come sono");
                }
                r.errors.iter().for_each(|e| eprintln!("{e}"));
                let Some(secs) = watch else { break };
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(secs.max(10))) => {}
                    _ = ctrl_c() => break,
                }
            }
        }

        Cmd::OpenApp { app, server, name } => {
            let name = name.unwrap_or_else(client::default_client_name);
            if let Err(e) = open_app(&app, &server, &name).await {
                // Aperto da un'icona: non c'è un terminale, serve una finestra.
                lanusb::shortcuts_sync::notify_user("LanUSB", &format!("{e:#}"));
                return Err(e);
            }
        }
    }
    Ok(())
}

async fn run_server(bind: &str, name: Option<String>, data_dir: Option<PathBuf>, backend: BackendChoice, via_agent: bool, stop: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    let (backend, keeps_local) = host_backend(backend)?;
    let backend_is_real = backend.name() != "mock";
    let data_dir = data_dir.unwrap_or_else(default_data_dir);
    let name = name.unwrap_or_else(client::default_client_name);
    tracing::info!("LanUSB server «{name}» · backend {} · dati in {}", backend.name(), data_dir.display());
    let srv = Server::new(ServerConfig {
        name,
        data_dir,
        backend,
        spooler: Arc::from(lanusb_core::spooler::system_spooler()),
        share_keeps_local_access: keeps_local,
        tick: Duration::from_millis(500),
        refresh: Duration::from_secs(2),
        gather_facts: backend_is_real,
        updates: backend_is_real,
        launch_via_agent: via_agent && backend_is_real,
    })?;
    let listener = tokio::net::TcpListener::bind(bind).await.with_context(|| format!("porta {bind} non disponibile"))?;
    tracing::info!("in ascolto su {bind}");
    server::serve(srv, listener, stop).await
}

/// Agente nella sessione dell'utente. Si chiude da solo quando il
/// programma viene aggiornato (l'attività pianificata lo rilancia entro un
/// minuto con la versione nuova).
async fn run_agent() -> anyhow::Result<()> {
    use lanusb_core::shortcuts::{default_places, Platform};
    let exe = std::env::current_exe()?;
    let stamp = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let started = stamp(&exe);
    let cfg = lanusb::config::InstallConfig::load();
    let role = cfg.role.clone().unwrap_or(Role::Client);
    let name = client::default_client_name();
    let platform = Platform::current();
    let places = default_places(platform);

    // Principale: apre i programmi chiesti dalle postazioni in questa sessione.
    if role.server() {
        tokio::spawn(async move {
            let Ok(api) = ApiClient::new("127.0.0.1") else { return };
            loop {
                match api.agent_next_launch().await {
                    Ok(Some((id, app))) => {
                        let r = tokio::task::spawn_blocking(move || lanusb_core::apphost::launch(&app).map_err(|e| e.to_string())).await.unwrap_or_else(|e| Err(e.to_string()));
                        let _ = api.agent_launch_result(id, &r).await;
                    }
                    Ok(None) => {}
                    Err(_) => tokio::time::sleep(Duration::from_secs(5)).await,
                }
            }
        });
    }

    let mut asked_for: Option<lanusb_core::update::Version> = None;
    loop {
        if stamp(&exe) != started {
            tracing::info!("LanUSB aggiornato: riavvio dell'agente");
            return Ok(());
        }
        if role.client() && !cfg.servers.is_empty() {
            if let Some(pl) = &places {
                let launcher = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
                let launcher = if launcher.exists() { launcher } else { exe.clone() };
                let _ = lanusb::shortcuts_sync::sync(&cfg.servers, &name, pl, platform, &launcher).await;
            }
        }
        // Principale in modalità "chiedi": una domanda per versione.
        if role.server() {
            if let Ok(api) = ApiClient::new("127.0.0.1") {
                if let Ok(st) = api.update_status().await {
                    if let Some(v) = st.latest.filter(|v| st.waiting_for_user && asked_for != Some(*v)) {
                        asked_for = Some(v);
                        let yes = lanusb::shortcuts_sync::ask_user(
                            "LanUSB · aggiornamento disponibile",
                            &format!("È disponibile LanUSB {v} (questo PC ha la {}).\n\nAggiornare adesso? Le postazioni si aggiorneranno subito dopo.", lanusb_core::update::Version::current()),
                        );
                        if yes {
                            let _ = api.update_install().await;
                        }
                    }
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            _ = ctrl_c() => return Ok(()),
        }
    }
}

async fn system_command(action: SystemAction) -> anyhow::Result<()> {
    use lanusb_core::system_changes::{self as sc, Journal, RealSys};
    let data = default_data_dir();
    match action {
        SystemAction::Setup { role, servers, keep_awake, install_dir } => {
            let role = match role {
                RoleArg::Server => Role::Server,
                RoleArg::Client => Role::Client,
                RoleArg::Both => Role::Both,
            };
            let cfg = lanusb::config::InstallConfig { role: Some(role.clone()), servers, keep_awake };
            cfg.save().context("configurazione non salvata (serve l'amministratore)")?;
            let mut journal = Journal::load(&data);
            let log = if cfg!(windows) {
                let dir = install_dir.or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from))).context("cartella dell'installazione")?;
                sc::windows_setup(&RealSys, &sc::WinInstall { dir, role, keep_awake }, &mut journal)
            } else if cfg!(target_os = "linux") {
                sc::linux_setup(&RealSys, &role, &mut journal)
            } else {
                vec!["macOS: servizi installati dal pacchetto".into()]
            };
            log.iter().for_each(|l| println!("{l}"));
        }
        SystemAction::Revert { purge } => {
            let mut journal = Journal::load(&data);
            let failed = journal.revert_all(&RealSys);
            for (c, e) in &failed {
                eprintln!("✗ {}: {e}", c.describe_it());
            }
            if purge {
                purge_everything(&data);
            }
            println!("Sistema riportato allo stato precedente{}.", if failed.is_empty() { "" } else { " (con le eccezioni elencate)" });
        }
        SystemAction::Changes => {
            for c in Journal::load(&data).changes {
                println!("{}", c.describe_it());
            }
        }
        SystemAction::VirtualDisplay { inf, nefcon } => {
            let mut journal = Journal::load(&data);
            sc::install_virtual_display(&RealSys, &mut journal, &inf, &nefcon)?;
            println!("Schermo virtuale installato.");
        }
    }
    Ok(())
}

/// Disinstallazione completa: icone, dati di tutti gli utenti, dati di
/// sistema, configurazione, registri.
fn purge_everything(data: &std::path::Path) {
    use lanusb_core::shortcuts::Platform;
    use lanusb_core::system_changes as sc;
    let platform = Platform::current();
    let users_root = match platform {
        Platform::Windows => std::env::var_os("PUBLIC").and_then(|p| PathBuf::from(p).parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(r"C:\Users")),
        Platform::Linux => PathBuf::from("/home"),
        Platform::MacOs => PathBuf::from("/Users"),
    };
    let mut user_dirs = sc::per_user_data_dirs(&users_root, platform);
    if platform == Platform::Linux {
        user_dirs.extend(sc::per_user_data_dirs(std::path::Path::new("/"), platform).into_iter().filter(|p| p.starts_with("/root")));
    }
    let manifests: Vec<PathBuf> = user_dirs.iter().map(|d| d.join("shortcuts.json")).filter(|m| m.exists()).collect();
    for f in sc::shortcut_files_from_manifests(&manifests) {
        let _ = if f.is_dir() { std::fs::remove_dir_all(&f) } else { std::fs::remove_file(&f) };
    }
    for d in user_dirs {
        let _ = if d.is_dir() { std::fs::remove_dir_all(&d) } else { std::fs::remove_file(&d) };
    }
    let cfg = lanusb::config::config_path();
    let _ = std::fs::remove_file(&cfg);
    if let Some(dir) = cfg.parent().filter(|d| d.ends_with("lanusb")) {
        let _ = std::fs::remove_dir(dir);
    }
    // Dati di sistema (impostazioni dispositivi, aggiornamenti, registro modifiche).
    let _ = std::fs::remove_dir_all(data);
}

async fn open_app(app: &str, server: &str, client_name: &str) -> anyhow::Result<()> {
    let api = ApiClient::new(server)?;
    let offers = api.apps(client_name).await.with_context(|| format!("il PC {server} non risponde: è acceso e con LanUSB aperto?"))?;
    let offer = lanusb_core::shortcuts::find_offer(&offers, app).with_context(|| format!("«{app}» non è più offerto a {client_name} dal PC {server}"))?;
    let outcome = api.open_app(&offer.id, client_name).await?;
    let how = match outcome {
        lanusb_core::apphost::LaunchOutcome::Attached { .. } => "era già aperto",
        lanusb_core::apphost::LaunchOutcome::Started { .. } => "aperto ora",
    };
    println!("{} · {} sul PC {server}: {how}.", offer.name, offer.device_name);
    Ok(())
}

fn print_event(e: UseEvent) {
    match e {
        UseEvent::Waiting { position, holder } => match holder {
            Some(h) => println!("In coda: posizione {position}. Ora lo usa {h}."),
            None => println!("In coda: posizione {position}."),
        },
        UseEvent::Granted => println!("Tocca a te."),
        UseEvent::Attached { port } => println!("Collegato a questo PC (porta virtuale {port}). CTRL+C per rilasciarlo."),
        UseEvent::AttachRetry { attempt, error } => println!("Collegamento, tentativo {attempt}: {error}"),
        UseEvent::HandoffRequested { to, remaining, can_extend } => println!(
            "{to} chiede il dispositivo: passerà a lui tra {} (o a lavoro finito){}.",
            format::dur(remaining),
            if can_extend { "" } else { ", non prorogabile" }
        ),
        UseEvent::HandoffCleared => println!("Richiesta di passaggio ritirata."),
    }
}
