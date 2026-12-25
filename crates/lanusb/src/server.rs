//! Servizio server: tiene lo stato dei dispositivi, applica le regole di
//! passaggio, esegue i comandi USB/IP e risponde alle postazioni via HTTP.
//!
//! Struttura:
//! * un thread "riconciliatore" (comandi di sistema bloccanti: usbipd,
//!   usbip, spooler) che ogni 500 ms valuta le regole e ogni 2 s rilegge i
//!   dispositivi;
//! * le API HTTP (axum) che leggono/modificano lo stato in memoria.
//!
//! Nessun comando di sistema viene eseguito tenendo il lucchetto dello stato.

use axum::extract::{ConnectInfo, Path, Query, State};
use axum::response::IntoResponse;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use lanusb_core::api::*;
use lanusb_core::arbiter::{Action, Arbiter, PollStatus, RequestId, RequestOutcome, SessionId};
use lanusb_core::backend::HostBackend;
use lanusb_core::classify::classify;
use lanusb_core::special::{detect as detect_special, effective_policy, effective_usage, Special, Usage};
use lanusb_core::model::{DeviceKey, DeviceKind, Mode, UsbDeviceInfo};
use lanusb_core::recognize::{self, DeviceProfile, HostFacts};
use lanusb_core::software::{self, CatalogMatch};
use lanusb_core::settings::{DeviceSettings, SettingsStore};
use lanusb_core::shortcuts::{self, RemoteAppOffer};
use lanusb_core::apphost::{self, LaunchOutcome};
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use lanusb_core::spooler::PrintSpooler;
use lanusb_core::time::{Clock, Millis};
use lanusb_core::USBIP_PORT;
use lanusb_core::identity::{self, ClientRecord, ClientRegistry, ClientStatus, Identity, PairOutcome};
use crate::discovery::proto::*;
use std::collections::{BTreeMap, HashMap};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub struct ServerConfig {
    pub name: String,
    pub data_dir: PathBuf,
    pub backend: Arc<dyn HostBackend>,
    pub spooler: Arc<dyn PrintSpooler>,
    /// Il backend lascia il dispositivo usabile sul server finché nessuno
    /// si collega (usbipd-win sì, Linux no: il driver usbip-host lo prende).
    pub share_keeps_local_access: bool,
    pub tick: Duration,
    pub refresh: Duration,
    /// Legge dal sistema driver, code di stampa, scanner e programmi
    /// installati per il riconoscimento (falso nei test e con il mock).
    pub gather_facts: bool,
    /// Controlla e installa gli aggiornamenti da GitHub (falso nei test).
    pub updates: bool,
    /// Le App remote si aprono tramite l'agente nella sessione dell'utente
    /// (Windows: il servizio gira come SYSTEM, senza schermo).
    pub launch_via_agent: bool,
    /// Le richieste dallo stesso PC (agente, riga di comando locale) non
    /// devono presentarsi: chi è davanti al principale è già fidato.
    pub trust_loopback: bool,
    /// Porta UDP su cui rispondere alla ricerca in rete (None = spenta).
    pub discovery_port: Option<u16>,
    /// AutoShare: scanner (WIA/SANE) e stampa (spooler/CUPS).
    pub scanner: Arc<dyn lanusb_core::autoshare::scan::ScanBackend>,
    pub print_sink: Arc<dyn lanusb_core::autoshare::print::PrintSink>,
}

/// Dati del sistema per il riconoscimento, aggiornati ogni pochi minuti.
#[derive(Default)]
struct Facts {
    host: HostFacts,
    installed: Vec<CatalogMatch>,
    at: Option<std::time::Instant>,
    /// Quando è finita l'ultima ricerca (anche di un avvio precedente).
    searched_at: Option<std::time::SystemTime>,
    /// Ricerca dei programmi in corso (in un thread a parte).
    searching: bool,
    /// Ricerca chiesta dall'utente («Cerca di nuovo»).
    rescan: bool,
    /// Ultimo profilo visto con il dispositivo in mano al PC (quando è
    /// condiviso i driver locali non si vedono).
    last_local: HashMap<DeviceKey, DeviceProfile>,
}

const FACTS_REFRESH: Duration = Duration::from_secs(300);

/// Programmi trovati, salvati per averli subito al prossimo avvio.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedPrograms {
    at: u64,
    programs: Vec<lanusb_core::software::InstalledApp>,
}

fn programs_file(dir: &std::path::Path) -> PathBuf {
    dir.join("programmi.json")
}

fn save_programs(dir: &std::path::Path, list: &[lanusb_core::software::InstalledApp]) {
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(j) = serde_json::to_vec(&SavedPrograms { at, programs: list.to_vec() }) {
        let tmp = programs_file(dir).with_extension("tmp");
        if std::fs::write(&tmp, j).is_ok() {
            let _ = std::fs::rename(tmp, programs_file(dir));
        }
    }
}

fn load_programs(dir: &std::path::Path) -> Option<(Vec<lanusb_core::software::InstalledApp>, std::time::SystemTime)> {
    let s: SavedPrograms = serde_json::from_slice(&std::fs::read(programs_file(dir)).ok()?).ok()?;
    Some((s.programs, std::time::UNIX_EPOCH + Duration::from_secs(s.at)))
}

struct DeviceEntry {
    info: UsbDeviceInfo,
    kind: DeviceKind,
    kind_reason: String,
    settings: DeviceSettings,
    arbiter: Arbiter,
    online: bool,
    /// Gaming o maker (vedi [`lanusb_core::special`]).
    special: Option<Special>,
    /// Questo server sa darlo in USB fisico (non su Mac).
    physical: bool,
}

impl DeviceEntry {
    fn functions(&self) -> Vec<lanusb_core::model::Function> {
        lanusb_core::classify::functions(&self.info, self.kind)
    }
    /// Scanner o multifunzione con lo scanner.
    fn can_scan(&self) -> bool {
        self.kind == DeviceKind::Scanner || self.functions().contains(&lanusb_core::model::Function::Scan)
    }
    /// Porta seriale da aprire sul server e vedere da più PC.
    fn has_serial(&self) -> bool {
        self.functions().contains(&lanusb_core::model::Function::Serial) && self.special != Some(lanusb_core::special::Special::LicenseKey)
    }
    /// Ha un ingresso audio da offrire in rete: microfoni e schede audio,
    /// webcam con microfono e schede di acquisizione (non i controller).
    fn has_audio(&self) -> bool {
        self.special.is_none() && (self.kind == DeviceKind::Audio || (matches!(self.kind, DeviceKind::Webcam | DeviceKind::Other) && lanusb_core::audio::has_usb_audio(&self.info)))
    }
    fn usage(&self) -> Usage {
        effective_usage(self.settings.usage, self.special)
    }
    fn policy(&self) -> lanusb_core::policy::HandoffPolicy {
        let mut p = effective_policy(&self.settings.policy, self.usage());
        p.allow_exclusive_borrow &= self.physical;
        p
    }
}

struct Inner {
    devices: BTreeMap<DeviceKey, DeviceEntry>,
    store: SettingsStore,
    requests: HashMap<RequestId, DeviceKey>,
    sessions: HashMap<SessionId, DeviceKey>,
    /// Ultimo indirizzo visto per ogni postazione.
    client_ips: HashMap<String, IpAddr>,
    /// Tunnel USB/IP cifrati aperti, per bus id.
    tunnels: HashMap<String, Vec<TunnelEntry>>,
    next_tunnel: u64,
    /// Dispositivi (bus id e chiave) con la sospensione USB già spenta.
    awake: std::collections::HashSet<(String, DeviceKey)>,
}

struct TunnelEntry {
    id: u64,
    client: String,
    session: SessionId,
    stop: tokio_util::sync::CancellationToken,
}

pub struct Server {
    cfg: ServerConfig,
    clock: Clock,
    inner: Mutex<Inner>,
    facts: Mutex<Facts>,
    /// Effetti sui dispositivi applicati uno alla volta.
    apply_turn: Mutex<()>,
    /// AutoShare Bluetooth: invii in coda e file ricevuti.
    bluetooth: Arc<crate::bluetooth::Bluetooth>,
    /// AutoShare Wi‑Fi: connessione del server condivisa con le postazioni.
    internet: Arc<crate::internet::Sharing>,
    updater: Option<Arc<crate::updater::Updater>>,
    launches: Mutex<Launches>,
    launch_ready: tokio::sync::Notify,
    identity: Identity,
    auth: Mutex<AuthState>,
    jobs: crate::jobs::JobsService,
    video: Arc<crate::video::VideoHubs>,
    audio: Arc<crate::audio::AudioHubs>,
    images: Arc<crate::device_image::DeviceImages>,
    remote: crate::remote::RemoteHubs,
    /// Programmi aperti per una sola volta («Stampa immagini» di una foto),
    /// per numero, con il client che li ha chiesti.
    adhoc_apps: Mutex<HashMap<String, RemoteAppConfig>>,
    /// Programmi senza icona (programma e quando si è cercata): i client la
    /// chiedono ogni minuto e cercarla costa mezzo secondo di processore.
    no_icon: Mutex<HashMap<String, std::time::Instant>>,
    /// Trasmissioni da avviare nell'agente della sessione utente.
    streams: Mutex<std::collections::VecDeque<StreamRequest>>,
    stream_ready: tokio::sync::Notify,
    /// Avvenimenti per la cronologia e le notifiche delle postazioni.
    pub events: Arc<crate::events::EventLog>,
    /// Volumi dei dischi in AutoShare (trovarli costa: si ricordano un po').
    volumes: Mutex<HashMap<String, (std::time::Instant, Vec<crate::storage::Volume>)>>,
    /// Porta del tunnel USB/IP cifrato, se attivo (0 = spento).
    tunnel_port: std::sync::atomic::AtomicU16,
    /// Appunti condivisi tra i PC.
    clip: Arc<crate::clip::hub::Hub>,
    desk: Arc<crate::desk::hub::Hub>,
    /// Programmi dei PC da guardare dai telefoni.
    cast: Arc<crate::cast::Hub>,
    /// Porte seriali aperte in AutoShare.
    serial: crate::serialmon::Ports,
    tether: crate::tether::Tether,
    disktest: crate::disktest::Tests,
    /// Stampanti senza coda: ultimo tentativo di trovarla da soli.
    queue_probe: Mutex<HashMap<DeviceKey, std::time::Instant>>,
    /// Code di stampa del sistema: lavori fermi, ripartenze, «Stampa immagini».
    print_watch: Mutex<crate::printq::Watch>,
    /// Code messe in pausa da noi per un prestito USB (anche su disco).
    paused: Mutex<crate::printq::PausedQueues>,
    /// Client che girano su questo stesso PC (chiedono da 127.0.0.1): per
    /// loro «Usa su questo PC» ridà il dispositivo a Windows, senza USB/IP.
    local_clients: Mutex<std::collections::HashSet<String>>,
    /// Impostazioni della pagina «Server» lette all'avvio.
    logs: Arc<crate::logpack::LogPacks>,
    post: Arc<crate::post::PostOffice>,
    macs: crate::lan::MacBook,
    settings: crate::server_admin::ServerSettings,
    started: std::time::Instant,
    /// Prima lettura dei dispositivi fatta: da qui in poi si annuncia chi
    /// arriva e chi va via.
    scanned: std::sync::atomic::AtomicBool,
    /// Pagina per telefoni e tablet (dalla 0.4).
    portal: Arc<crate::portal::Portal>,
    guests: crate::portal::guests::Guests,
    /// La rete Wi‑Fi dei clienti.
    hotspot: crate::portal::hotspot::Hotspot,
    /// Registrazioni delle webcam sul disco del server.
    recordings: Arc<crate::record::Recordings>,
    /// Regolazioni delle webcam scelte (luminosità, contrasto...).
    cam_controls: crate::camctl::Saved,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct StreamRequest {
    pub hub: String,
    pub gen: u64,
    pub app: RemoteAppConfig,
}

/// Sfide, postazioni conosciute e accessi in corso.
struct AuthState {
    registry: ClientRegistry,
    /// Sfida → quando è stata data (valida 2 minuti, usabile una volta).
    challenges: HashMap<String, std::time::Instant>,
    tokens: HashMap<String, TokenInfo>,
}

struct TokenInfo {
    client_id: String,
    /// Il token vale solo dall'indirizzo che l'ha ottenuto.
    ip: IpAddr,
    expires: std::time::Instant,
}

/// Postazione riconosciuta per la richiesta in corso.
#[derive(Clone, Debug)]
pub struct AuthClient {
    pub id: String,
    pub name: String,
}

const CHALLENGE_TTL: Duration = Duration::from_secs(120);
/// Ogni richiesta lo rinnova: scade solo dopo 12 ore senza contatti.
const TOKEN_TTL: Duration = Duration::from_secs(12 * 3600);

/// Richieste di apertura per l'agente della sessione utente.
#[derive(Default)]
struct Launches {
    next_id: u64,
    pending: std::collections::VecDeque<(u64, RemoteAppConfig)>,
    waiting: HashMap<u64, tokio::sync::oneshot::Sender<Result<LaunchOutcome, String>>>,
}

/// Comando di sistema da eseguire fuori dal lucchetto.
#[derive(Debug)]
enum Effect {
    Share(String),
    Unshare(String),
    Disconnect(String),
    PauseQueue(String),
    ResumeQueue(String),
}

type ApiResult<T> = Result<Json<T>, (StatusCode, Json<ApiError>)>;

fn err<T>(code: StatusCode, msg: impl Into<String>) -> ApiResult<T> {
    Err((code, Json(ApiError { error: msg.into() })))
}

impl Server {
    pub fn new(cfg: ServerConfig) -> anyhow::Result<Arc<Self>> {
        let store = SettingsStore::open(&cfg.data_dir)?;
        let identity = Identity::load_or_create(&cfg.data_dir).map_err(|e| anyhow::anyhow!("{}", lanusb_core::tr!(format!("identità del PC non leggibile: {e}"), format!("PC identity unreadable: {e}"))))?;
        let registry = ClientRegistry::load(&cfg.data_dir);
        let jobs = crate::jobs::JobsService::new(&cfg.data_dir, cfg.scanner.clone(), cfg.print_sink.clone())?;
        Ok(Arc::new(Self {
            jobs,
            tether: crate::tether::Tether::new(&cfg.data_dir),
            disktest: Default::default(),
            video: Arc::new(crate::video::VideoHubs::default()),
            audio: Arc::new(crate::audio::AudioHubs::default()),
            images: Arc::new(crate::device_image::DeviceImages::new(&cfg.data_dir)),
            remote: crate::remote::RemoteHubs::default(),
            adhoc_apps: Mutex::new(HashMap::new()),
            no_icon: Mutex::new(HashMap::new()),
            streams: Mutex::new(Default::default()),
            stream_ready: tokio::sync::Notify::new(),
            events: Arc::new(crate::events::EventLog::with_usage(cfg.data_dir.join("uso.json"))),
            identity,
            auth: Mutex::new(AuthState { registry, challenges: HashMap::new(), tokens: HashMap::new() }),
            clock: Clock::default(),
            inner: Mutex::new(Inner {
                devices: BTreeMap::new(),
                store,
                requests: HashMap::new(),
                sessions: HashMap::new(),
                client_ips: HashMap::new(),
                tunnels: HashMap::new(),
                next_tunnel: 0,
                awake: Default::default(),
            }),
            facts: Mutex::new(Facts::default()),
            apply_turn: Mutex::new(()),
            bluetooth: crate::bluetooth::Bluetooth::new(&cfg.data_dir),
            internet: crate::internet::Sharing::new(&cfg.data_dir),
            updater: if cfg.updates { Some(crate::updater::Updater::new(&cfg.data_dir, None)?) } else { None },
            launches: Mutex::new(Launches::default()),
            volumes: Mutex::new(HashMap::new()),
            tunnel_port: std::sync::atomic::AtomicU16::new(0),
            clip: Arc::default(),
            desk: Arc::default(),
            cast: Arc::default(),
            serial: Default::default(),
            queue_probe: Mutex::new(HashMap::new()),
            print_watch: Mutex::new(Default::default()),
            paused: Mutex::new(crate::printq::PausedQueues::open(&cfg.data_dir)),
            local_clients: Mutex::new(Default::default()),
            launch_ready: tokio::sync::Notify::new(),
            settings: {
                let st = crate::server_admin::ServerSettings::load(&cfg.data_dir);
                crate::internet::set_port(st.ports.internet);
                st
            },
            started: std::time::Instant::now(),
            scanned: Default::default(),
            portal: crate::portal::Portal::new(&cfg.data_dir),
            guests: crate::portal::guests::Guests::new(&cfg.data_dir),
            hotspot: crate::portal::hotspot::Hotspot::new(&cfg.data_dir),
            logs: crate::logpack::LogPacks::new(&cfg.data_dir),
            post: Arc::new(crate::post::PostOffice::new(&cfg.data_dir)),
            macs: crate::lan::MacBook::open(&cfg.data_dir.join("schede.json")),
            recordings: Arc::new(crate::record::Recordings::new(cfg.data_dir.join("registrazioni"))),
            cam_controls: crate::camctl::Saved::new(&cfg.data_dir),
            cfg,
        }))
    }

    pub fn router(self: &Arc<Self>) -> Router {
        let r = Router::new()
            .route("/api/v1/info", get(info))
            .route("/api/v1/events", get(list_events))
            .route("/api/v1/devices", get(devices))
            .route("/api/v1/devices/{key}/settings", get(get_settings).put(put_settings))
            .route("/api/v1/devices/{key}/image", get(device_image).put(put_device_image).delete(delete_device_image).layer(axum::extract::DefaultBodyLimit::max(crate::device_image::MAX_UPLOAD + 1024)))
            .route("/api/v1/devices/{key}/use", post(use_device))
            .route("/api/v1/devices/{key}/profile", get(device_profile))
            .route("/api/v1/programs", get(programs_status))
            .route("/api/v1/programs/rescan", post(programs_rescan))
            .route("/api/v1/requests/{id}", get(poll).delete(cancel))
            .route("/api/v1/sessions/{id}/heartbeat", post(heartbeat))
            .route("/api/v1/sessions/{id}/extend", post(extend))
            .route("/api/v1/sessions/{id}/release", post(release))
            .route("/api/v1/print-queues", get(print_queues))
            .route("/api/v1/apps", get(list_apps))
            .route("/api/v1/apps/{id}/icon", get(app_icon))
            .route("/api/v1/apps/{id}/open", post(open_app))
            .route("/api/v1/apps/{id}/view", get(view_app))
            .route("/api/v1/apps/live", get(live_apps))
            .route("/api/v1/agent/streams", get(agent_next_stream))
            .route("/api/v1/agent/stream/{hub}/{gen}", get(agent_stream))
            .route("/api/v1/agent/launches", get(agent_next_launch))
            .route("/api/v1/agent/launches/{id}", post(agent_launch_result))
            .route("/api/v1/update/status", get(update_status))
            .route("/api/v1/update/package/{target}", get(update_package))
            .route("/api/v1/update/check", post(update_check))
            .route("/api/v1/update/install", post(update_install))
            .route("/api/v1/update/back", post(update_back))
            .route("/api/v1/update/settings", axum::routing::put(update_settings))
            .route("/api/v1/devices/{key}/scan", post(submit_scan))
            .route("/api/v1/devices/{key}/print", post(submit_print).layer(axum::extract::DefaultBodyLimit::max(crate::jobs::MAX_PRINT_BYTES)))
            .route("/api/v1/devices/{key}/jobs", get(list_jobs))
            .route("/api/v1/devices/{key}/supplies", get(printer_supplies))
            .route("/api/v1/devices/{key}/print-queue", get(print_queue))
            .route("/api/v1/devices/{key}/print-queue/unblock", post(print_queue_unblock))
            .route("/api/v1/devices/{key}/print-queue/{id}", axum::routing::delete(print_queue_delete))
            .route("/api/v1/devices/{key}/camera", get(camera_info))
            .route("/api/v1/devices/{key}/camera/studio", get(studio_page).post(studio_start).delete(studio_stop))
            .route("/api/v1/devices/{key}/camera/studio/{name}", get(studio_file).put(studio_pick).delete(studio_remove))
            .route("/api/v1/devices/{key}/camera/file", get(camera_file))
            .route("/api/v1/devices/{key}/camera/capture", post(camera_capture))
            .route("/api/v1/devices/{key}/camera/preview", get(camera_preview))
            .route("/api/v1/devices/{key}/camera/live", get(camera_live))
            .route("/api/v1/devices/{key}/camera/settings", get(camera_settings).put(camera_set_settings))
            .route("/api/v1/devices/{key}/video", get(video_stream))
            .route("/api/v1/devices/{key}/video/feedback", post(video_feedback))
            .route("/api/v1/devices/{key}/video/modes", get(video_modes))
            .route("/api/v1/devices/{key}/video/controls", get(video_controls).post(video_set_control))
            .route("/api/v1/devices/{key}/video/mode", post(video_set_mode))
            .route("/api/v1/devices/{key}/recordings", get(recordings_list).post(recording_start))
            .route("/api/v1/devices/{key}/recordings/{id}/stop", post(recording_stop))
            .route("/api/v1/devices/{key}/recordings/{id}/file", get(recording_file))
            .route("/api/v1/devices/{key}/recordings/{id}", axum::routing::delete(recording_delete))
            .route("/api/v1/devices/{key}/audio", get(audio_stream))
            .route("/api/v1/devices/{key}/audio/info", get(audio_info))
            .route("/api/v1/devices/{key}/restart", post(restart_device))
            .route("/api/v1/devices/{key}/serial", get(serial_read).post(serial_open).delete(serial_close))
            .route("/api/v1/devices/{key}/serial/send", post(serial_send))
            .route("/api/v1/devices/{key}/storage", get(storage_info))
            .route("/api/v1/devices/{key}/storage/test", get(disktest_get).post(disktest_start).delete(disktest_stop))
            .route("/api/v1/devices/{key}/files", get(storage_list))
            .route("/api/v1/devices/{key}/file", get(storage_get).put(storage_put).delete(storage_delete).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/api/v1/devices/{key}/thumb", get(storage_thumb))
            .route("/api/v1/devices/{key}/zip", get(storage_zip))
            .route("/api/v1/devices/{key}/file/part", get(storage_part))
            .route("/api/v1/devices/{key}/mkdir", post(storage_mkdir))
            .route("/api/v1/devices/{key}/rename", post(storage_rename))
            .route("/api/v1/devices/{key}/eject", post(storage_eject))
            .route("/api/v1/devices/{key}/dav/{vol}", axum::routing::any(storage_dav).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/api/v1/devices/{key}/dav/{vol}/", axum::routing::any(storage_dav).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/api/v1/devices/{key}/dav/{vol}/{*rest}", axum::routing::any(storage_dav).layer(axum::extract::DefaultBodyLimit::disable()))
            .route("/api/v1/devices/{key}/snapshot", get(video_snapshot))
            .route("/api/v1/network", get(net_status))
            .route("/api/v1/network/scan", post(net_scan))
            .route("/api/v1/network/connect", post(net_connect))
            .route("/api/v1/network/disconnect", post(net_disconnect))
            .route("/api/v1/network/settings", axum::routing::put(net_settings))
            .route("/api/v1/devices/{key}/bluetooth", get(bt_status))
            .route("/api/v1/devices/{key}/bluetooth/scan", post(bt_scan))
            .route("/api/v1/devices/{key}/bluetooth/send", post(bt_send).layer(axum::extract::DefaultBodyLimit::max(crate::bluetooth::MAX_SEND)))
            .route("/api/v1/devices/{key}/bluetooth/inbox/{name}", get(bt_inbox_get).delete(bt_inbox_delete))
            .route("/api/v1/exchange", get(exchange_list))
            .route("/api/v1/print-wizard", post(print_wizard))
            .route(
                "/api/v1/exchange/{name}",
                get(exchange_get).put(exchange_put).delete(exchange_delete).layer(axum::extract::DefaultBodyLimit::max(crate::exchange::MAX_UPLOAD)),
            )
            .route("/api/v1/prints", get(prints_list).put(prints_conf))
            .route("/api/v1/prints/{id}", post(prints_again).delete(prints_remove))
            .route("/api/v1/prints/{id}/file", get(prints_file))
            .route("/api/v1/prints/{id}/thumb", get(prints_thumb))
            .route("/api/v1/jobs/{id}", get(get_job).delete(cancel_job))
            .route("/api/v1/jobs/{id}/confirm", post(confirm_job))
            .route("/api/v1/jobs/{id}/result", get(job_result))
            .route("/api/v1/jobs/{id}/result/{n}", get(job_result_one))
            .route("/api/v1/devices/{key}/scan-caps", get(scan_caps))
            .route("/api/v1/devices/{key}/print-caps", get(print_caps))
            .route("/api/v1/hello", get(hello))
            .route("/api/v1/pair", post(pair))
            .route("/api/v1/auth", post(auth))
            .route("/api/v1/clients", get(list_clients))
            .route("/api/v1/clients/{id}", axum::routing::delete(remove_client))
            .route("/api/v1/clients/{id}/approve", post(approve_client))
            .route("/api/v1/clients/{id}/reject", post(reject_client))
            .route("/api/v1/clients/{id}/rename", post(rename_client))
            // Impostazioni del server: solo da questo PC.
            .route("/api/v1/admin", get(admin_get).put(admin_put))
            .route("/api/v1/admin/backup", post(admin_backup))
            .route("/api/v1/admin/restore", post(admin_restore).layer(axum::extract::DefaultBodyLimit::max(crate::server_admin::MAX_BACKUP)))
            .route("/api/v1/admin/hook-test", post(admin_hook_test))
            .route("/api/v1/admin/restart", post(admin_restart))
            .route("/api/v1/admin/stop", post(admin_stop))
            .route("/api/v1/admin/logs", get(log_dest_get).put(log_dest_put))
            // Pacchetto dei log di tutti i PC.
            .route("/api/v1/logs", get(log_status).post(log_start))
            .route("/api/v1/logs/{id}", post(log_put).layer(axum::extract::DefaultBodyLimit::max(crate::logpack::MAX_UPLOAD)))
            .route("/api/v1/logs/{id}/file", get(log_file))
            .route("/api/v1/clients/names", get(client_names))
            .route("/api/v1/post", get(post_get).post(post_new))
            .route("/api/v1/clip", get(clip_info))
            .route("/api/v1/post/{id}", axum::routing::put(post_put).delete(post_cancel).layer(axum::extract::DefaultBodyLimit::max(crate::post::MAX_CHUNK)))
            .route("/api/v1/post/{id}/file", get(post_file))
            .route("/api/v1/post/{id}/done", post(post_done))
            .route("/api/v1/usage", get(usage_rows))
            .route("/api/v1/wake", get(wake_info).post(wake_pc))
            .route("/api/v1/probe/ping", get(|| async { StatusCode::NO_CONTENT }))
            .route("/api/v1/probe/down", get(probe_down))
            .route("/api/v1/probe/up", post(probe_up).layer(axum::extract::DefaultBodyLimit::disable()))
            .merge(crate::portal::api_routes())
            .layer(axum::middleware::from_fn_with_state(self.clone(), require_auth))
            // Pagina per telefoni e tablet: aperta, chiede poi l'accesso.
            .merge(crate::portal::static_routes(self.settings.services.portal))
            // Scanner di rete senza driver (eSCL): senza abbinamento, solo
            // dalla rete locale e solo per gli scanner con l'opzione attiva.
            .merge(crate::escl::routes());
        // Testi compressi in uscita (spegnibile dalle impostazioni);
        // caricamenti compressi (zstd o gzip) accettati in entrata (dalla 0.3.9).
        let r = if self.settings.services.compression { r.layer(crate::transfer::compression_layer()) } else { r };
        r.layer(tower_http::decompression::RequestDecompressionLayer::new())
            .layer(axum::middleware::from_fn_with_state(self.clone(), crate::portal::hotspot::fence))
            .layer(axum::middleware::from_fn(crate::guard::layer))
            .layer(axum::middleware::from_fn(crate::language::layer))
            .with_state(self.clone())
    }

    /// Avvia il thread riconciliatore. Si ferma quando `stop` diventa vero.
    pub fn spawn_reconciler(self: &Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) -> std::thread::JoinHandle<()> {
        // Codificatori video del chip video: si provano una volta, dietro
        // (LANUSB_VIDEO_PROBE=1 anche con dispositivi finti, per le prove).
        if self.cfg.gather_facts || std::env::var_os("LANUSB_VIDEO_PROBE").is_some() {
            self.video.start_probe();
        }
        let me = self.clone();
        std::thread::Builder::new()
            .name("lanusb-reconciler".into())
            .spawn(move || {
                let mut last_refresh: Option<std::time::Instant> = None;
                let mut sleep_guard = lanusb_core::power::SleepGuard::default();
                let mut usb_power = lanusb_core::power::UsbAutosuspend::default();
                while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                    if last_refresh.is_none_or(|t| t.elapsed() >= me.cfg.refresh) {
                        me.refresh_devices();
                        if me.cfg.gather_facts {
                            me.detect_print_queues();
                        }
                        me.resume_leftover_queues();
                        me.refresh_shared_status();
                        // Dispositivi condivisi: niente sospensione del PC né
                        // spegnimento dei dispositivi USB (solo con dispositivi veri).
                        if me.cfg.gather_facts {
                            let shared = me.shared_busids();
                            sleep_guard.update(!shared.is_empty());
                            usb_power.update(&shared);
                        }
                        last_refresh = Some(std::time::Instant::now());
                    }
                    me.tick();
                    std::thread::sleep(me.cfg.tick);
                }
            })
            .expect("avvio thread riconciliatore")
    }

    /// Porte USB dei dispositivi collegati e condivisi (non disattivati).
    pub fn shared_busids(&self) -> Vec<String> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices.values().filter(|e| e.online && e.settings.mode != Mode::Disabled).map(|e| e.info.busid.clone()).collect()
    }

    fn now(&self) -> Millis {
        self.clock.now()
    }

    pub fn events(&self) -> &crate::events::EventLog {
        &self.events
    }

    pub fn data_dir(&self) -> &std::path::Path {
        &self.cfg.data_dir
    }

    pub fn spooler(&self) -> Arc<dyn PrintSpooler> {
        self.cfg.spooler.clone()
    }

    pub fn print_sink(&self) -> &dyn lanusb_core::autoshare::print::PrintSink {
        &*self.cfg.print_sink
    }

    /// Rilegge i dispositivi dal backend e allinea lo stato.
    pub fn refresh_devices(&self) {
        let locals = self.locals();
        {
            // Rimasti in errore dopo un collegamento caduto: rifiuterebbero
            // ogni nuovo tentativo. Non insieme agli altri comandi.
            let _turn = self.apply_turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for (busid, r) in self.cfg.backend.recover() {
                match r {
                    Ok(()) => tracing::warn!("{busid}: bloccato in errore dopo un collegamento caduto, rimesso in condivisione"),
                    Err(e) => tracing::warn!("{busid}: bloccato in errore, ripristino non riuscito: {e}"),
                }
            }
        }
        let list = match self.cfg.backend.list() {
            Ok(l) => l,
            Err(e) => {
                tracing::warn!("lettura dispositivi non riuscita: {e}");
                return;
            }
        };
        let now = self.now();
        let mut effects = Vec::new();
        let mut awake = Vec::new();
        let announce = self.scanned.swap(true, std::sync::atomic::Ordering::SeqCst);
        let mut news: Vec<(DeviceKey, String, crate::events::EventKind)> = Vec::new();
        {
            let mut g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let inner = &mut *g;
            let seen: Vec<DeviceKey> = list.iter().map(UsbDeviceInfo::key).collect();
            for info in list {
                let key = info.key();
                match inner.devices.get_mut(&key) {
                    Some(e) => {
                        if !e.online {
                            tracing::info!("{} di nuovo collegato", e.info.description);
                            news.push((key.clone(), e.info.description.clone(), crate::events::EventKind::Plugged));
                        }
                        e.info = info;
                        e.online = true;
                    }
                    None => {
                        let (detected, reason) = classify(&info);
                        let settings = match inner.store.get_or_create(&key, detected) {
                            Ok(s) => s,
                            Err(e) => {
                                tracing::error!("salvataggio impostazioni non riuscito: {e}");
                                DeviceSettings::for_kind(detected)
                            }
                        };
                        let (kind, kind_reason) = match settings.kind_override {
                            Some(k) => (k, lanusb_core::tr!("scelto dall'utente", "chosen by the user").to_string()),
                            None => (detected, reason.to_string()),
                        };
                        let special = detect_special(&info, kind);
                        tracing::info!("nuovo dispositivo {} ({}) {key}: {}{}, {}", info.description, info.busid, kind.label_it(), special.map(|s| format!(" · {}", s.label())).unwrap_or_default(), settings.mode.label_it());
                        let mut e = DeviceEntry { info, kind, kind_reason, settings, arbiter: Arbiter::new(Mode::Disabled, Default::default()), online: true, special, physical: self.cfg.backend.physical() };
                        e.arbiter = Arbiter::new(e.settings.mode, e.policy());
                        news.push((key.clone(), e.info.description.clone(), crate::events::EventKind::Plugged));
                        inner.devices.insert(key.clone(), e);
                    }
                }
            }
            for (key, e) in inner.devices.iter_mut() {
                if e.online && !seen.contains(key) {
                    tracing::info!("{} scollegato dal server", e.info.description);
                    news.push((key.clone(), e.info.description.clone(), crate::events::EventKind::Unplugged));
                    e.online = false;
                    let acts = e.arbiter.device_removed(now);
                    collect_effects(e, &acts, self.cfg.share_keeps_local_access, &locals, &mut effects);
                }
            }
            close_stale_tunnels(&inner.devices, &mut inner.tunnels);
            // Gaming e lavori lunghi: niente sospensione automatica USB.
            inner.awake.retain(|(b, k)| inner.devices.get(k).is_some_and(|e| e.online && e.info.busid == *b && e.usage().keep_awake()));
            for (k, e) in &inner.devices {
                let id = (e.info.busid.clone(), k.clone());
                if e.online && e.usage().keep_awake() && !inner.awake.contains(&id) {
                    inner.awake.insert(id);
                    awake.push(e.info.busid.clone());
                }
            }
            for e in inner.devices.values() {
                if e.online {
                    desired_share_state(e, self.cfg.share_keeps_local_access, &locals, &mut effects);
                    enforce_attachment(e, &inner.client_ips, &inner.tunnels, &mut effects);
                }
            }
        }
        if announce {
            for (key, name, kind) in news {
                self.events.push(&key.0, &name, kind);
            }
        }
        for busid in awake {
            match self.cfg.backend.keep_awake(&busid) {
                Ok(true) => tracing::info!("{busid}: sospensione automatica USB spenta"),
                Ok(false) => {}
                Err(e) => tracing::warn!("{busid}: sospensione automatica USB non spenta: {e}"),
            }
        }
        self.apply(effects);
    }

    /// Stampanti senza coda di stampa: la si cerca tra le code del sistema
    /// (porta USB con lo stesso VID/PID e numero di serie, o modello nel nome)
    /// e, se si trova con sicurezza, si salva nelle impostazioni. Un tentativo
    /// al minuto per stampante: il driver può arrivare dopo il dispositivo.
    fn detect_print_queues(&self) {
        let todo: Vec<(DeviceKey, UsbDeviceInfo)> = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut probe = self.queue_probe.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            probe.retain(|k, _| g.devices.get(k).is_some_and(|e| e.settings.printer_queue.is_none()));
            g.devices
                .iter()
                .filter(|(_, e)| e.online && e.kind == DeviceKind::Printer && e.settings.printer_queue.is_none() && e.arbiter.holder_client().is_none())
                .filter(|(k, _)| probe.get(*k).is_none_or(|t| t.elapsed() >= Duration::from_secs(60)))
                .map(|(k, e)| (k.clone(), e.info.clone()))
                .collect()
        };
        if todo.is_empty() {
            return;
        }
        {
            let mut probe = self.queue_probe.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for (k, _) in &todo {
                probe.insert(k.clone(), std::time::Instant::now());
            }
        }
        let queues = match self.cfg.spooler.queue_details() {
            Ok(q) => q,
            Err(e) => {
                tracing::debug!("elenco delle code di stampa non riuscito: {e}");
                return;
            }
        };
        for (key, info) in todo {
            let name = info.product.clone().filter(|p| !p.trim().is_empty()).map(|p| format!("{} {p}", info.description)).unwrap_or_else(|| info.description.clone());
            let Some(q) = lanusb_core::spooler::find_queue(&queues, info.vid, info.pid, info.serial.as_deref(), &name) else { continue };
            let mut g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let inner = &mut *g;
            let Some(e) = inner.devices.get_mut(&key).filter(|e| e.settings.printer_queue.is_none()) else { continue };
            e.settings.printer_queue = Some(q.clone());
            if let Err(err) = inner.store.set(key.clone(), e.settings.clone()) {
                tracing::warn!("coda di stampa di {} non salvata: {err}", e.info.description);
            }
            tracing::info!("{}: coda di stampa trovata da sola: {q}", e.info.description);
        }
    }

    /// Code lasciate in pausa da un prestito che il servizio non ha visto
    /// finire (PC riavviato o spento): Windows e CUPS ricordano la pausa, e
    /// senza riprenderle le stampe restavano ferme.
    fn resume_leftover_queues(&self) {
        let left = self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).leftover();
        for q in left {
            // Insieme agli altri effetti, uno alla volta: così non si riprende
            // una coda che un prestito nuovo sta mettendo in pausa.
            let _turn = self.apply_turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if !self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_leftover(&q) {
                continue;
            }
            match self.cfg.spooler.resume(&q) {
                Ok(()) => {
                    self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&q);
                    tracing::info!("coda «{q}» ripresa: era in pausa per un prestito USB interrotto dal riavvio");
                }
                Err(e) => {
                    let gone = self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).failed(&q);
                    if gone {
                        tracing::warn!("coda «{q}» rimasta in pausa e non ripresa: {e}");
                    }
                }
            }
        }
    }

    /// AutoShare: stato delle code di stampa → arbitro.
    fn refresh_shared_status(&self) {
        let queues: Vec<(DeviceKey, String)> = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            g.devices
                .iter()
                .filter(|(_, e)| e.online && e.settings.mode == Mode::AutoShare)
                .filter_map(|(k, e)| e.settings.printer_queue.clone().map(|q| (k.clone(), q)))
                .collect()
        };
        for (key, queue) in queues {
            let busy = match self.cfg.spooler.job_count(&queue) {
                Ok(n) => n > 0,
                Err(e) => {
                    tracing::debug!("coda {queue}: {e}");
                    continue;
                }
            };
            let now = self.now();
            if let Some(e) = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.get_mut(&key) {
                e.arbiter.set_shared_busy(busy, now);
            }
        }
    }

    /// Valuta le regole di tutti i dispositivi ed esegue le conseguenze.
    pub fn tick(&self) {
        let now = self.now();
        let locals = self.locals();
        let mut effects = Vec::new();
        {
            let mut g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let inner = &mut *g;
            for e in inner.devices.values_mut() {
                let acts = e.arbiter.tick(now);
                log_actions(e, &acts, &self.events);
                collect_effects(e, &acts, self.cfg.share_keeps_local_access, &locals, &mut effects);
            }
            // Ricorda quali sessioni appartengono a quale dispositivo.
            let mut new_sessions = Vec::new();
            for (k, e) in &inner.devices {
                if let Some(s) = e.arbiter.holder_session() {
                    new_sessions.push((s, k.clone()));
                }
            }
            for (s, k) in new_sessions {
                inner.sessions.insert(s, k);
            }
            // Richieste e sessioni finite: l'arbitro le ha già dimenticate.
            let devices = &inner.devices;
            inner.requests.retain(|id, k| devices.get(k).is_some_and(|e| e.arbiter.knows_request(*id)));
            inner.sessions.retain(|s, k| devices.get(k).is_some_and(|e| e.arbiter.knows_session(*s)));
        }
        self.apply(effects);
    }

    fn apply(&self, effects: Vec<Effect>) {
        if effects.is_empty() {
            return;
        }
        // Uno alla volta e nell'ordine: rilascio e nuova concessione dello
        // stesso dispositivo non si accavallano.
        let _turn = self.apply_turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for eff in effects {
            let b = &self.cfg.backend;
            if let Effect::Share(busid) = &eff {
                self.serial.free(busid);
                self.tether.free(busid);
                self.disktest.free(busid);
                self.release_disk(busid);
            }
            let res = match &eff {
                Effect::Share(busid) => b.share(busid),
                Effect::Unshare(busid) => b.unshare(busid),
                Effect::Disconnect(busid) => b.disconnect(busid),
                Effect::PauseQueue(q) => {
                    self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).add(q);
                    self.cfg.spooler.pause(q)
                }
                Effect::ResumeQueue(q) => {
                    let r = self.cfg.spooler.resume(q);
                    if r.is_ok() {
                        self.paused.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(q);
                    }
                    r
                }
            };
            match res {
                Ok(()) => tracing::info!("dispositivo: {eff:?} eseguito"),
                Err(e) => tracing::warn!("{eff:?} non riuscito: {e}"),
            }
        }
    }

    /// Rilegge driver, code, scanner e programmi installati (lento: fuori
    /// dal lucchetto dello stato, in un thread a parte).
    pub fn refresh_facts(&self, force: bool) {
        if !self.cfg.gather_facts {
            return;
        }
        {
            let mut f = self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let due = f.at.is_none_or(|t| t.elapsed() >= FACTS_REFRESH);
            if !(due || force || f.rescan) || f.searching {
                return;
            }
            f.searching = true;
            f.rescan = false;
        }
        let t0 = std::time::Instant::now();
        let host = recognize::gather::host_facts();
        let raw = software::installed();
        let mut f = self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        f.host = host;
        match raw {
            Ok(list) => {
                f.installed = software::match_catalog(&list);
                f.searched_at = Some(std::time::SystemTime::now());
                save_programs(&self.cfg.data_dir, &list);
                tracing::info!("ricerca programmi finita in {} ms: {} installati, {} noti per i dispositivi", t0.elapsed().as_millis(), list.len(), f.installed.len());
            }
            Err(e) => tracing::warn!("ricerca programmi non riuscita: {e}"),
        }
        f.at = Some(std::time::Instant::now());
        f.searching = false;
    }

    /// Thread della ricerca: subito i risultati salvati dall'ultima volta,
    /// poi una ricerca nuova ogni pochi minuti o quando la si chiede.
    pub fn spawn_facts(self: &Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        if !self.cfg.gather_facts {
            return;
        }
        if let Some((list, at)) = load_programs(&self.cfg.data_dir) {
            let mut f = self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            f.installed = software::match_catalog(&list);
            f.searched_at = Some(at);
        }
        let me = self.clone();
        let _ = std::thread::Builder::new().name("lanusb-programmi".into()).spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                // Un errore qui non deve fermare il servizio.
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.refresh_facts(false))).is_err() {
                    me.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).searching = false;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });
    }

    /// Stato della ricerca programmi, per la finestra.
    pub fn programs_status(&self) -> serde_json::Value {
        let f = self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        serde_json::json!({
            "searching": f.searching || f.rescan,
            "searched_at": f.searched_at.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| lanusb_core::time::rfc3339(d.as_secs())),
            "found": f.installed.len(),
            "available": self.cfg.gather_facts,
        })
    }

    pub fn request_rescan(&self) {
        self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner).rescan = true;
    }

    /// Profilo di riconoscimento di un dispositivo.
    pub fn profile(&self, key: &DeviceKey) -> Option<DeviceProfile> {
        let (info, settings) = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let e = g.devices.get(key)?;
            (e.info.clone(), e.settings.clone())
        };
        let mut p = self.profile_found(key, info)?;
        // Scelte a mano: programmi tolti e programmi aggiunti.
        p.apps.retain(|a| !settings.hidden_programs.iter().any(|h| h == a.id.as_ref()));
        for (i, m) in settings.programs.iter().enumerate() {
            p.apps.insert(
                i,
                recognize::AppSuggestion {
                    id: format!("manual:{}", m.exe).into(),
                    name: m.name.clone().into(),
                    installed: true,
                    version: None,
                    role: lanusb_core::catalog::AppRole::Main,
                    remote_app: false,
                    processes: vec![m.process()],
                },
            );
        }
        Some(p)
    }

    fn profile_found(&self, key: &DeviceKey, info: lanusb_core::model::UsbDeviceInfo) -> Option<DeviceProfile> {
        let mut f = self.facts.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut p = recognize::profile(&info, &f.host, &f.installed);
        let held = p.access.contains(&recognize::Access::HeldBySharing);
        if held {
            if let Some(last) = f.last_local.get(key) {
                p.drivers = last.drivers.clone();
                let extra: Vec<_> = last.access.iter().filter(|a| !p.access.contains(a)).cloned().collect();
                p.access.extend(extra);
                p.recommendation = last.recommendation.clone();
            }
        } else {
            f.last_local.insert(key.clone(), p.clone());
        }
        Some(p)
    }

    /// Segno dell'immagine del dispositivo; la prima volta la cerca in
    /// sottofondo (comparirà al prossimo aggiornamento della finestra).
    fn device_image_token(&self, key: &DeviceKey, e: &DeviceEntry) -> Option<String> {
        if self.images.start_lookup(&key.0) {
            let lookup = crate::device_image::Lookup { vid: e.info.vid, pid: e.info.pid, queue: e.settings.printer_queue.clone(), system: self.cfg.gather_facts };
            let (images, k) = (self.images.clone(), key.0.clone());
            match tokio::runtime::Handle::try_current() {
                Ok(h) => {
                    h.spawn(async move {
                        images.resolve(&k, lookup).await;
                    });
                }
                Err(_) => {
                    // Fuori dal runtime (non succede): si riproverà.
                    self.images.cancel_lookup(&k);
                }
            }
        }
        self.images.token(&key.0)
    }

    fn device_view(&self, key: &DeviceKey, e: &DeviceEntry, now: Millis) -> DeviceView {
        DeviceView {
            key: key.clone(),
            busid: e.info.busid.clone(),
            name: e.settings.display_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| e.info.description.clone()),
            description: e.info.description.clone(),
            kind: e.kind,
            kind_reason: e.kind_reason.clone(),
            mode: e.settings.mode,
            online: e.online,
            attached_client: e.info.attached_client.clone(),
            printer_queue: e.settings.printer_queue.clone(),
            state: e.arbiter.snapshot(now),
            vid: e.info.vid,
            pid: e.info.pid,
            serial: e.info.serial.clone(),
            services: services(e),
            functions: e.functions(),
            special: e.special,
            usage: e.usage(),
            image: self.device_image_token(key, e),
            group: e.settings.group.clone(),
            note: e.settings.note.clone(),
            hours: e.settings.hours,
            closed: e.settings.hours.is_some_and(|h| { let (d, m) = crate::favorites::local_clock(); !h.contains(d, m) }),
        }
    }

    /// Ammesso, e nell'orario di condivisione. Il PC che ospita il
    /// dispositivo lo usa sempre.
    fn may_use(&self, st: &DeviceSettings, client: &str) -> bool {
        st.is_allowed(client) && (st.hours.is_none() || client == self.cfg.name || st.open_at(crate::favorites::local_clock()))
    }

    /// Fuori orario: quando torna disponibile.
    fn closed_text(&self, st: &DeviceSettings) -> Option<String> {
        let h = st.hours.filter(|_| !st.open_at(crate::favorites::local_clock()))?;
        Some(lanusb_core::tr!(format!("fuori orario: questo dispositivo è condiviso {}", h.text()), format!("outside sharing hours: this device is shared {}", h.text())))
    }
}

/// Modi d'uso che il server offre ai client per un dispositivo condiviso.
fn services(e: &DeviceEntry) -> Vec<String> {
    if e.settings.mode == Mode::Disabled {
        return Vec::new();
    }
    let mut v = Vec::new();
    if e.policy().allow_exclusive_borrow {
        v.push("physical");
    }
    match e.kind {
        DeviceKind::Printer if e.settings.printer_queue.is_some() => v.push("print"),
        DeviceKind::Scanner => v.push("scan"),
        // La multifunzione scansiona anche senza coda di stampa.
        DeviceKind::Printer => {}
        DeviceKind::Webcam => v.push("video"),
        DeviceKind::Storage => v.push("files"),
        DeviceKind::Bluetooth => v.push("bluetooth"),
        DeviceKind::Network => v.push("internet"),
        // Il mirino dal vivo si usa anche come webcam («video»).
        DeviceKind::StillCamera if e.settings.mode == Mode::AutoShare => v.extend(["camera", "video"]),
        _ => {}
    }
    if e.kind != DeviceKind::Scanner && e.can_scan() {
        v.push("scan");
    }
    if e.settings.mode == Mode::AutoShare && e.has_audio() {
        v.push("audio");
    }
    if e.settings.mode == Mode::AutoShare && e.has_serial() {
        v.push("serial");
    }
    v.into_iter().map(String::from).collect()
}

fn log_actions(e: &DeviceEntry, acts: &[Action], events: &crate::events::EventLog) {
    use crate::events::EventKind;
    let key = e.info.key().0;
    let key = key.as_str();
    let name = e.settings.display_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
    // Passaggio: chi l'aveva prima è l'ultimo a cui è stato tolto.
    let mut last_revoked: Option<String> = None;
    for a in acts {
        match a {
            Action::Granted { client, .. } => events.push(key, &name, EventKind::Granted { client: client.clone(), from: last_revoked.take() }),
            Action::HandoffRequested { client, to, .. } => events.push(key, &name, EventKind::HandoffRequested { client: client.clone(), to: to.clone() }),
            Action::Revoked { client, reason, .. } => {
                events.push(key, &name, EventKind::Revoked { client: client.clone(), reason: *reason });
                last_revoked = Some(client.clone());
            }
            Action::PauseShared | Action::ResumeShared => {}
        }
        match a {
            Action::Granted { client, .. } => tracing::info!("{} assegnato a {client}", e.info.description),
            Action::HandoffRequested { client, to, .. } => tracing::info!("{}: chiesto a {client} di cederlo a {to}", e.info.description),
            Action::Revoked { client, reason, .. } => tracing::info!("{} tolto a {client}: {}", e.info.description, reason.label_it()),
            Action::PauseShared => tracing::info!("{}: coda in pausa per prestito USB", e.info.description),
            Action::ResumeShared => tracing::info!("{}: coda ripresa", e.info.description),
        }
    }
}

fn collect_effects(e: &DeviceEntry, acts: &[Action], keeps_local: bool, locals: &std::collections::HashSet<String>, out: &mut Vec<Effect>) {
    let busid = e.info.busid.clone();
    for a in acts {
        match a {
            // Chi è su questo stesso PC usa il dispositivo direttamente:
            // USB fisico lo toglie a usbipd, AutoShare non cambia nulla.
            Action::Granted { client, .. } if locals.contains(client) => {
                if e.settings.mode == Mode::Physical && e.online && e.info.shared {
                    out.push(Effect::Unshare(busid.clone()));
                }
            }
            Action::Revoked { client, .. } if locals.contains(client) => {
                if e.settings.mode == Mode::Physical && e.online {
                    out.push(Effect::Share(busid.clone()));
                }
            }
            Action::Granted { .. } => {
                if e.settings.mode == Mode::AutoShare && !keeps_local && e.online {
                    out.push(Effect::Share(busid.clone()));
                }
            }
            Action::Revoked { .. } => {
                if e.online {
                    out.push(Effect::Disconnect(busid.clone()));
                    if e.settings.mode == Mode::AutoShare && !keeps_local {
                        out.push(Effect::Unshare(busid.clone()));
                    }
                }
            }
            Action::PauseShared => {
                if let Some(q) = &e.settings.printer_queue {
                    out.push(Effect::PauseQueue(q.clone()));
                }
            }
            Action::ResumeShared => {
                if let Some(q) = &e.settings.printer_queue {
                    out.push(Effect::ResumeQueue(q.clone()));
                }
            }
            Action::HandoffRequested { .. } => {}
        }
    }
}

/// Esportazione USB/IP coerente con la modalità.
fn desired_share_state(e: &DeviceEntry, keeps_local: bool, locals: &std::collections::HashSet<String>, out: &mut Vec<Effect>) {
    let local = e.arbiter.holder_client().is_some_and(|c| locals.contains(c));
    let want = match e.settings.mode {
        Mode::Disabled => false,
        Mode::Physical => !local,
        // In AutoShare il server usa il dispositivo: esportato solo
        // durante un prestito, oppure sempre se il backend lo lascia usabile.
        Mode::AutoShare => keeps_local || (e.arbiter.holder_client().is_some() && !local),
    };
    if want && !e.info.shared {
        out.push(Effect::Share(e.info.busid.clone()));
    } else if !want && e.info.shared {
        out.push(Effect::Unshare(e.info.busid.clone()));
    }
}

/// Solo chi ha il dispositivo può esserci collegato: chiunque altro
/// (collegamento diretto alla porta 3240, o postazione che non ha ancora
/// scollegato dopo un passaggio) viene scollegato.
fn enforce_attachment(e: &DeviceEntry, client_ips: &HashMap<String, IpAddr>, tunnels: &HashMap<String, Vec<TunnelEntry>>, out: &mut Vec<Effect>) {
    let Some(attached) = &e.info.attached_client else { return };
    let legit = match e.arbiter.holder_client() {
        None => false,
        Some(holder) => match (attached.parse::<IpAddr>().ok(), client_ips.get(holder)) {
            // Dal PC stesso: è il tunnel cifrato, e deve essere del titolare.
            (Some(a), _) if a.is_loopback() => tunnels.get(&e.info.busid).is_some_and(|v| v.iter().any(|t| t.client == holder)),
            (Some(a), Some(h)) => same_host(a, *h),
            // Indirizzo non noto (es. Linux non lo espone): ci si fida del titolare.
            _ => true,
        },
    };
    if !legit {
        tracing::warn!("{}: collegamento non autorizzato da {attached}, scollego", e.info.description);
        out.push(Effect::Disconnect(e.info.busid.clone()));
    }
}

/// Chiude i tunnel di chi non ha più il dispositivo (passato ad altri,
/// rilasciato, scollegato dal server).
fn close_stale_tunnels(devices: &BTreeMap<DeviceKey, DeviceEntry>, tunnels: &mut HashMap<String, Vec<TunnelEntry>>) {
    for (busid, list) in tunnels.iter_mut() {
        let holder = devices.values().find(|e| &e.info.busid == busid && e.online).and_then(|e| e.arbiter.holder_session());
        list.retain(|t| {
            let keep = holder == Some(t.session);
            if !keep {
                tracing::info!("{busid}: chiudo il tunnel di {} (non ha più il dispositivo)", t.client);
                t.stop.cancel();
            }
            keep
        });
    }
    tunnels.retain(|_, v| !v.is_empty());
}

fn same_host(a: IpAddr, b: IpAddr) -> bool {
    let canon = |ip: IpAddr| match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    canon(a) == canon(b)
}

// ---------------------------------------------------------------- API

async fn info(State(s): State<Arc<Server>>) -> Json<ServerInfo> {
    Json(ServerInfo {
        name: s.cfg.name.clone(),
        version: env!("CARGO_PKG_VERSION").into(),
        backend: s.cfg.backend.name().into(),
        os: std::env::consts::OS.into(),
        features: FEATURES.iter().copied().chain(clients_manage(&s).then_some("manage")).chain((cfg!(windows) || !s.cfg.gather_facts).then_some("print-wizard-many")).map(str::to_string).collect(),
    })
}

/// Vedi [`ServerInfo::features`]. Con `manage` i client abbinati aprono le
/// impostazioni dei dispositivi e creano il pacchetto dei log.
pub const FEATURES: &[&str] = &["zstd", "range", "chunks", "zip", "patches", "video-adaptive", "scan-split", "print-caps", "feeder-all", "post", "probe", "wake", "usage", "exchange-chunks", "timelapse", "hooks", "clip", "thumb", "restart", "desk", "cast", "motion", "guests", "serial", "reprint", "tether", "disktest", "groups", "tablets", "shop", "choice"];

async fn devices(State(s): State<Arc<Server>>) -> Json<Vec<DeviceView>> {
    let now = s.now();
    let mut v: Vec<DeviceView> = {
        let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices.iter().map(|(k, e)| s.device_view(k, e, now)).collect()
    };
    // Fotocamere e microfoni dei telefoni collegati alla pagina web.
    v.extend(s.portal.device_views());
    Json(v)
}

async fn device_profile(State(s): State<Arc<Server>>, Path(key): Path<String>) -> ApiResult<DeviceProfile> {
    match s.profile(&DeviceKey(key)) {
        Some(p) => Ok(Json(p)),
        None => err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")),
    }
}

async fn programs_status(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    Json(s.programs_status())
}

async fn programs_rescan(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    s.request_rescan();
    Json(s.programs_status())
}

async fn get_settings(State(s): State<Arc<Server>>, Path(key): Path<String>) -> ApiResult<DeviceSettings> {
    let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    match g.devices.get(&DeviceKey(key)) {
        Some(e) => Ok(Json(e.settings.clone())),
        None => err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")),
    }
}

/// Il server lascia ai client le impostazioni dei dispositivi? (Riletto ogni
/// volta: vale subito.)
fn clients_manage(s: &Server) -> bool {
    crate::server_admin::ServerSettings::load(&s.cfg.data_dir).clients_manage
}

/// Chi può gestire i dispositivi: chi è davanti al server (`None`) e, se il
/// server lo permette, i client abbinati (`Some(nome)`). I telefoni non
/// arrivano a questi percorsi.
fn may_manage(s: &Server, addr: &SocketAddr, who: &Option<axum::Extension<AuthClient>>) -> Result<Option<String>, ApiErr> {
    match who {
        None if addr.ip().is_loopback() => Ok(None),
        Some(w) if clients_manage(s) => Ok(Some(w.0.name.clone())),
        _ => Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("il server permette queste modifiche solo dal suo PC", "the server only allows these changes from its own PC"))),
    }
}

/// Un client cambia le impostazioni di un dispositivo: non può far aprire
/// al server programmi che nessuno ha scelto lì, né usare i nomi dei
/// dispositivi per passare opzioni ai programmi.
fn remote_change_allowed(old: &DeviceSettings, new: &DeviceSettings, client: &str) -> Result<(), String> {
    if !old.is_allowed(client) {
        return Err(lanusb_core::tr!("questo client non può usare il dispositivo, quindi nemmeno cambiarne le impostazioni", "this client may not use the device, so it cannot change its settings either").into());
    }
    if let Some(a) = new.remote_apps.iter().find(|a| !old.remote_apps.iter().any(|o| o.exe == a.exe && o.args == a.args)) {
        return Err(lanusb_core::tr!(format!("«{}»: i programmi remoti si aggiungono solo dal server", a.name), format!("“{}”: remote programs can only be added on the server", a.name)));
    }
    let ids = [(&old.printer_queue, &new.printer_queue), (&old.scanner_id, &new.scanner_id), (&old.camera_id, &new.camera_id), (&old.audio_id, &new.audio_id), (&old.video_mode, &new.video_mode), (&old.video_codec, &new.video_codec)];
    if let Some(v) = ids.iter().filter(|(o, n)| o != n).filter_map(|(_, n)| n.as_deref()).find(|v| v.starts_with('-') || v.chars().any(char::is_control)) {
        return Err(lanusb_core::tr!(format!("valore non valido: {}", v.escape_debug()), format!("invalid value: {}", v.escape_debug())));
    }
    Ok(())
}

/// Immagine vera del dispositivo (vedi [`crate::device_image`]).
async fn device_image(State(s): State<Arc<Server>>, Path(key): Path<String>) -> axum::response::Response {
    let img = match s.images.get(&key) {
        Some(i) => Some(i),
        None => {
            let lookup = {
                let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                g.devices.get(&DeviceKey(key.clone())).map(|e| crate::device_image::Lookup { vid: e.info.vid, pid: e.info.pid, queue: e.settings.printer_queue.clone(), system: s.cfg.gather_facts })
            };
            match lookup {
                Some(l) => s.images.resolve(&key, l).await,
                None => None,
            }
        }
    };
    match img {
        Some(i) => ([(axum::http::header::CONTENT_TYPE, i.content_type.to_string()), (axum::http::header::CACHE_CONTROL, "max-age=86400".to_string())], i.bytes.clone()).into_response(),
        None => (StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!("nessuna immagine per questo dispositivo", "no image for this device").into() })).into_response(),
    }
}

/// Foto scelta per il dispositivo.
async fn put_device_image(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, body: axum::body::Bytes) -> ApiResult<serde_json::Value> {
    may_manage(&s, &addr, &who)?;
    if !s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.contains_key(&DeviceKey(key.clone())) {
        return err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device"));
    }
    match s.images.set_custom(&key, &body) {
        Ok(i) => Ok(Json(serde_json::json!({ "image": i.token() }))),
        Err(e) => err(StatusCode::BAD_REQUEST, e),
    }
}

async fn delete_device_image(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>) -> Result<StatusCode, ApiErr> {
    may_manage(&s, &addr, &who)?;
    s.images.remove_custom(&key);
    Ok(StatusCode::NO_CONTENT)
}

async fn put_settings(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    who: Option<axum::Extension<AuthClient>>,
    Path(key): Path<String>,
    Json(new): Json<DeviceSettings>,
) -> ApiResult<DeviceView> {
    let remote = may_manage(&s, &addr, &who)?;
    let key = DeviceKey(key);
    let now = s.now();
    let mut effects = Vec::new();
    let view = {
        let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let inner = &mut *g;
        let Some(e) = inner.devices.get_mut(&key) else {
            return err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device"));
        };
        if let Some(c) = &remote {
            if let Err(m) = remote_change_allowed(&e.settings, &new, c) {
                return err(StatusCode::FORBIDDEN, m);
            }
        }
        if let Err(io) = inner.store.set(key.clone(), new.clone()) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, lanusb_core::tr!(format!("salvataggio non riuscito: {io}"), format!("saving failed: {io}")));
        }
        // Una coda di stampa vecchia in pausa per noi va ripresa.
        if e.settings.printer_queue != new.printer_queue && e.arbiter.snapshot(now).shared_paused {
            if let Some(q) = &e.settings.printer_queue {
                effects.push(Effect::ResumeQueue(q.clone()));
            }
        }
        match new.kind_override {
            Some(k) => {
                e.kind = k;
                e.kind_reason = lanusb_core::tr!("scelto dall'utente", "chosen by the user").into();
            }
            None if e.settings.kind_override.is_some() => {
                let (k, r) = classify(&e.info);
                e.kind = k;
                e.kind_reason = r.into();
            }
            None => {}
        }
        e.special = detect_special(&e.info, e.kind);
        e.settings = DeviceSettings { mode: new.mode.normalized(), ..new };
        e.arbiter.set_policy(e.policy());
        let acts = e.arbiter.set_mode(e.settings.mode, now);
        log_actions(e, &acts, &s.events);
        collect_effects(e, &acts, s.cfg.share_keeps_local_access, &s.locals(), &mut effects);
        tracing::info!("impostazioni di {} aggiornate da {}: {}", e.info.description, remote.as_deref().unwrap_or("questo PC"), e.settings.mode.label_it());
        s.device_view(&key, e, now)
    };
    let s2 = s.clone();
    tokio::task::spawn_blocking(move || s2.apply(effects)).await.ok();
    Ok(Json(view))
}

async fn use_device(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    who: Option<axum::Extension<AuthClient>>,
    Path(key): Path<String>,
    Json(req): Json<UseRequest>,
) -> ApiResult<UseResponse> {
    // Una postazione riconosciuta usa il nome registrato sul principale,
    // non quello che dichiara.
    let client = who.map(|w| w.0.name).unwrap_or(req.client).trim().to_string();
    if client.is_empty() {
        return err(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome client mancante", "client name missing"));
    }
    let key = DeviceKey(key);
    let now = s.now();
    {
        let mut l = s.local_clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Lo stesso PC: chiede da 127.0.0.1 con il nome del server.
        if addr.ip().is_loopback() && client.eq_ignore_ascii_case(&s.cfg.name) {
            l.insert(client.clone());
        } else {
            l.remove(&client);
        }
    }
    let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = &mut *g;
    inner.client_ips.insert(client.clone(), addr.ip());
    let Some(e) = inner.devices.get_mut(&key) else {
        return err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device"));
    };
    if !e.online {
        return err(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è collegato al server", "the device is not plugged into the server"));
    }
    if !s.may_use(&e.settings, &client) {
        return err(StatusCode::FORBIDDEN, s.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {client} non è ammesso per questo dispositivo"), format!("client {client} is not allowed for this device")).to_string()));
    }
    let priority = e.settings.priority_of(&client);
    match e.arbiter.request(&client, priority, req.urgent, now) {
        Ok(RequestOutcome::Queued(id)) => {
            inner.requests.insert(id, key);
            Ok(Json(UseResponse::Queued { request_id: id }))
        }
        Ok(RequestOutcome::AlreadyHolding(session)) => {
            Ok(Json(UseResponse::AlreadyHolding { session, busid: e.info.busid.clone(), usbip_port: USBIP_PORT, tunnel_port: s.tunnel_port(), local: s.local_clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&client) }))
        }
        Err(x) => err(StatusCode::CONFLICT, x.to_string()),
    }
}

async fn poll(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>) -> ApiResult<PollResponse> {
    let id = RequestId(id);
    let now = s.now();
    let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = &mut *g;
    let Some(key) = inner.requests.get(&id).cloned() else {
        return Ok(Json(PollResponse { status: PollStatus::Unknown, busid: None, usbip_port: None, tunnel_port: None, mode: None, local: false }));
    };
    let Some(e) = inner.devices.get_mut(&key) else {
        return Ok(Json(PollResponse { status: PollStatus::Unknown, busid: None, usbip_port: None, tunnel_port: None, mode: None, local: false }));
    };
    let status = e.arbiter.poll(id, now);
    let granted = matches!(status, PollStatus::Granted { .. });
    if let PollStatus::Granted { session } = &status {
        inner.sessions.insert(*session, key.clone());
    }
    Ok(Json(PollResponse {
        status,
        busid: granted.then(|| e.info.busid.clone()),
        usbip_port: granted.then_some(USBIP_PORT),
        tunnel_port: if granted { s.tunnel_port() } else { None },
        mode: Some(e.settings.mode),
        local: granted && e.arbiter.holder_client().is_some_and(|c| s.local_clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(c)),
    }))
}

async fn cancel(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>) -> StatusCode {
    let id = RequestId(id);
    let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = &mut *g;
    if let Some(key) = inner.requests.remove(&id) {
        if let Some(e) = inner.devices.get_mut(&key) {
            e.arbiter.cancel(id);
        }
    }
    StatusCode::NO_CONTENT
}

fn with_session<T>(s: &Server, id: uuid::Uuid, f: impl FnOnce(&mut DeviceEntry, SessionId, Millis) -> T) -> Option<T> {
    let session = SessionId(id);
    let now = s.now();
    let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let inner = &mut *g;
    let key = inner.sessions.get(&session)?.clone();
    let e = inner.devices.get_mut(&key)?;
    Some(f(e, session, now))
}

async fn heartbeat(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>, Json(hb): Json<HeartbeatRequest>) -> Json<HeartbeatResponse> {
    let status = with_session(&s, id, |e, session, now| e.arbiter.heartbeat(session, &hb.report, now))
        .unwrap_or(lanusb_core::arbiter::HeartbeatStatus::Unknown);
    Json(HeartbeatResponse { status })
}

async fn extend(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>) -> Json<ExtendResponse> {
    let extended = with_session(&s, id, |e, session, now| e.arbiter.extend(session, now)).unwrap_or(false);
    Json(ExtendResponse { extended })
}

async fn release(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>) -> StatusCode {
    let keeps_local = s.cfg.share_keeps_local_access;
    let locals = s.locals();
    let events = s.events.clone();
    let effects = with_session(&s, id, |e, session, now| {
        let acts = e.arbiter.release(session, now);
        log_actions(e, &acts, &events);
        let mut out = Vec::new();
        collect_effects(e, &acts, keeps_local, &locals, &mut out);
        out
    })
    .unwrap_or_default();
    // Si risponde subito: il dispositivo torna al server dietro le quinte
    // (usbipd può metterci qualche secondo) e chi rilascia non aspetta.
    let s2 = s.clone();
    tokio::task::spawn_blocking(move || s2.apply(effects));
    StatusCode::NO_CONTENT
}

async fn print_queues(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> ApiResult<Vec<String>> {
    may_manage(&s, &addr, &who)?;
    let s2 = s.clone();
    match tokio::task::spawn_blocking(move || s2.cfg.spooler.queues()).await {
        Ok(Ok(q)) => Ok(Json(q)),
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

// ------------------------------------------------------------ App remote

#[derive(serde::Deserialize)]
struct ClientQuery {
    client: String,
}

impl Server {
    /// Programmi offerti a una postazione.
    pub fn app_offers(&self, client: &str) -> Vec<RemoteAppOffer> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        shortcuts::offers_for(g.devices.iter().map(|(k, e)| (k.0.as_str(), e.info.description.as_str(), &e.settings)), client)
    }

    /// Configurazione di un programma offerto (qualunque postazione).
    fn app_config(&self, id: &str) -> Option<(String, RemoteAppConfig, DeviceSettings)> {
        if let Some(a) = self.adhoc_apps.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(id) {
            let settings = DeviceSettings { mode: lanusb_core::model::Mode::AutoShare, ..DeviceSettings::default() };
            return Some((String::new(), a.clone(), settings));
        }
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices.iter().find_map(|(k, e)| {
            e.settings.remote_apps.iter().find(|a| shortcuts::offer_id(&k.0, &a.name) == id).map(|a| (k.0.clone(), a.clone(), e.settings.clone()))
        })
    }

    /// Icona del programma in PNG, letta una volta e conservata.
    fn app_icon_png(&self, id: &str) -> Option<Vec<u8>> {
        let (_, app, _) = self.app_config(id)?;
        let tag = shortcuts::app_tag(&app);
        let cache = self.cfg.data_dir.join("icons").join(format!("{id}-{tag}.png"));
        if let Ok(b) = std::fs::read(&cache) {
            return Some(b);
        }
        if !self.cfg.gather_facts {
            return None;
        }
        let missing = || self.no_icon.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if missing().get(&app.exe).is_some_and(|t| t.elapsed() < Duration::from_secs(6 * 3600)) {
            return None;
        }
        let Some(png) = apphost::icon_png(&app.exe) else {
            tracing::info!("nessuna icona per «{}» ({}): non si cerca più per 6 ore", app.name, app.exe);
            missing().insert(app.exe.clone(), std::time::Instant::now());
            return None;
        };
        let _ = std::fs::create_dir_all(cache.parent()?);
        let _ = std::fs::write(&cache, &png);
        Some(png)
    }
}

async fn list_apps(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<ClientQuery>) -> Json<Vec<RemoteAppOffer>> {
    Json(s.app_offers(&who.map(|w| w.0.name).unwrap_or(q.client)))
}

async fn app_icon(State(s): State<Arc<Server>>, Path(id): Path<String>) -> axum::response::Response {
    let s2 = s.clone();
    match tokio::task::spawn_blocking(move || s2.app_icon_png(&id)).await.ok().flatten() {
        Some(png) => ([(axum::http::header::CONTENT_TYPE, "image/png")], png).into_response(),
        None => (StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!("icona non disponibile", "icon not available").into() })).into_response(),
    }
}

async fn open_app(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Json(mut req): Json<UseRequest>) -> ApiResult<LaunchOutcome> {
    if let Some(w) = who {
        req.client = w.0.name;
    }
    let Some((_, app, settings)) = s.app_config(&id) else {
        return err(StatusCode::NOT_FOUND, lanusb_core::tr!("programma non più offerto da questo PC", "program no longer offered by this PC"));
    };
    if settings.mode == lanusb_core::model::Mode::Disabled || !s.may_use(&settings, &req.client) || !app.allowed(&req.client) {
        return err(StatusCode::FORBIDDEN, s.closed_text(&settings).unwrap_or_else(|| lanusb_core::tr!("questo client non è ammesso a questo programma", "this client is not allowed to use this program").to_string()));
    }
    if !s.cfg.gather_facts {
        // Prove e dispositivi finti: non si apre nulla davvero.
        return Ok(Json(LaunchOutcome::Attached { pid: 0 }));
    }
    if s.cfg.launch_via_agent {
        let rx = {
            let mut l = s.launches.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            l.next_id += 1;
            let id = l.next_id;
            l.pending.push_back((id, app));
            let (tx, rx) = tokio::sync::oneshot::channel();
            l.waiting.insert(id, tx);
            rx
        };
        s.launch_ready.notify_waiters();
        return match tokio::time::timeout(Duration::from_secs(20), rx).await {
            Ok(Ok(Ok(o))) => Ok(Json(o)),
            Ok(Ok(Err(e))) => err(StatusCode::INTERNAL_SERVER_ERROR, lanusb_core::tr!(format!("il programma non si apre sul server: {e}"), format!("the program does not open on the server: {e}"))),
            _ => err(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessuno ha fatto l'accesso a Windows sul server: serve un utente collegato per aprire i programmi", "nobody is signed in to Windows on the server: a signed-in user is needed to open programs")),
        };
    }
    match tokio::task::spawn_blocking(move || apphost::launch(&app)).await {
        Ok(Ok(o)) => {
            tracing::info!("App remota {id} aperta per {}: {o:?}", req.client);
            Ok(Json(o))
        }
        Ok(Err(e)) => err(StatusCode::INTERNAL_SERVER_ERROR, lanusb_core::tr!(format!("il programma non si apre sul server: {e}"), format!("the program does not open on the server: {e}"))),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

fn loopback_only(addr: &SocketAddr) -> Result<(), (StatusCode, Json<ApiError>)> {
    if addr.ip().is_loopback() {
        Ok(())
    } else {
        Err((StatusCode::FORBIDDEN, Json(ApiError { error: lanusb_core::tr!("disponibile solo sul server", "only available on the server").into() })))
    }
}

/// L'agente della sessione utente chiede la prossima apertura (attesa
/// fino a 25 s; 204 se non c'è nulla).
async fn agent_next_launch(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> axum::response::Response {
    if let Err(e) = loopback_only(&addr) {
        return e.into_response();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    loop {
        let notified = s.launch_ready.notified();
        if let Some((id, app)) = s.launches.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pending.pop_front() {
            return Json(serde_json::json!({ "id": id, "app": app })).into_response();
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return StatusCode::NO_CONTENT.into_response();
        }
    }
}

async fn agent_launch_result(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Path(id): Path<u64>,
    Json(r): Json<Result<LaunchOutcome, String>>,
) -> StatusCode {
    if loopback_only(&addr).is_err() {
        return StatusCode::FORBIDDEN;
    }
    if let Some(tx) = s.launches.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting.remove(&id) {
        let _ = tx.send(r);
    }
    StatusCode::NO_CONTENT
}

// ------------------------------------------------------------ app remota dal vivo

#[derive(serde::Deserialize)]
struct ViewQuery {
    #[serde(default)]
    client: String,
    /// Il client sa mostrare più finestre (dalla 0.3.5): `multi=1` o `true`.
    #[serde(default, deserialize_with = "flag")]
    multi: bool,
    /// Il client sa ricomporre le zone cambiate (dalla 0.3.9).
    #[serde(default, deserialize_with = "flag")]
    patches: bool,
}

/// Interruttore nell'indirizzo: 1/0, true/false, yes/no.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let s = <String as serde::Deserialize>::deserialize(d)?;
    Ok(matches!(s.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

/// Una postazione apre la finestra di un programma (WebSocket): riceve le
/// immagini e manda mouse e tastiera.
async fn view_app(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path(id): Path<String>,
    Query(q): Query<ViewQuery>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> axum::response::Response {
    let client = who.map(|w| w.0.name).unwrap_or(q.client);
    let client = if client.trim().is_empty() { "server".to_string() } else { client };
    let Some((_, app, settings)) = s.app_config(&id) else {
        return (StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!("programma non più offerto da questo PC", "program no longer offered by this PC").into() })).into_response();
    };
    if settings.mode == lanusb_core::model::Mode::Disabled || !s.may_use(&settings, &client) || !app.allowed(&client) {
        return (StatusCode::FORBIDDEN, Json(ApiError { error: lanusb_core::tr!("questo client non è ammesso a questo programma", "this client is not allowed to use this program").into() })).into_response();
    }
    let hub = s.remote.get_or_create(&id, app);
    if hub.needs_host() {
        s.start_remote_host(&hub);
    }
    let (multi, patches) = (q.multi, q.multi && q.patches);
    ws.on_upgrade(move |sock| remote_viewer(s, hub, client, multi, patches, sock))
}

async fn remote_viewer(s: Arc<Server>, hub: Arc<crate::remote::RemoteHub>, client: String, multi: bool, patches: bool, sock: axum::extract::ws::WebSocket) {
    use axum::extract::ws::Message;
    use futures_util::{SinkExt, StreamExt};
    use tokio::sync::broadcast::error::RecvError;
    let (vid, mut sub) = hub.join_with(&client, patches);
    tracing::info!("App remota «{}»: {client} guarda", hub.app.name);
    let (mut tx, mut rx) = sock.split();
    let state = |hub: &crate::remote::RemoteHub| Message::Text(serde_json::to_string(&hub.state_for(vid)).unwrap_or_default().into());
    // Prima si segna visto, poi si legge lo stato: un cambiamento che arriva
    // mentre lo si manda (il programma che parte) non va perso.
    sub.changed.borrow_and_update();
    let mut ok = tx.send(state(&hub)).await.is_ok();
    // Ai client di prima solo la finestra principale, senza numero.
    // Le zone solo a chi le sa ricomporre.
    let pass = |f: bytes::Bytes| match () {
        _ if !multi => crate::remote::legacy_frame(&f, hub.main_window()),
        _ if !patches && crate::remote::is_patch(&f) => None,
        _ => Some(f),
    };
    for f in std::mem::take(&mut sub.first) {
        if let Some(f) = pass(f) {
            ok = ok && tx.send(Message::Binary(f)).await.is_ok();
        }
    }
    while ok {
        tokio::select! {
            f = sub.frames.recv() => match f {
                Ok(f) => {
                    if let Some(f) = pass(f) {
                        ok = tx.send(Message::Binary(f)).await.is_ok();
                    }
                }
                // Immagini perse per la rete lenta: le zone dopo non
                // basterebbero, servono immagini intere.
                Err(RecvError::Lagged(_)) => hub.refresh(),
                Err(RecvError::Closed) => break,
            },
            c = sub.changed.changed() => {
                if c.is_err() {
                    break;
                }
                ok = tx.send(state(&hub)).await.is_ok();
            }
            m = rx.next() => match m {
                Some(Ok(Message::Text(t))) => {
                    if let Ok(msg) = serde_json::from_str::<crate::remote::Input>(&t) {
                        hub.input(vid, msg);
                    }
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    tracing::info!("App remota «{}»: {client} ha chiuso", hub.app.name);
    if hub.leave(vid) == 0 {
        tokio::spawn(async move {
            tokio::time::sleep(hub.linger()).await;
            if s.remote.remove_if_idle(&hub) {
                tracing::info!("App remota «{}»: trasmissione fermata", hub.app.name);
            }
        });
    }
}

/// Programmi trasmessi ora: chi guarda e chi comanda.
async fn live_apps(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    let v: Vec<_> = s.remote.status().into_iter().map(|(app, viewers, controller)| serde_json::json!({ "app": app, "viewers": viewers, "controller": controller })).collect();
    Json(serde_json::Value::Array(v))
}

/// L'agente chiede la prossima trasmissione da avviare (attesa fino a
/// 25 s; 204 se non c'è nulla).
async fn agent_next_stream(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> axum::response::Response {
    if let Err(e) = loopback_only(&addr) {
        return e.into_response();
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(25);
    loop {
        let notified = s.stream_ready.notified();
        if let Some(r) = s.streams.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop_front() {
            return Json(r).into_response();
        }
        if tokio::time::timeout_at(deadline, notified).await.is_err() {
            return StatusCode::NO_CONTENT.into_response();
        }
    }
}

/// L'agente trasmette la finestra (immagini) e riceve l'input.
async fn agent_stream(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Path((hub, gen)): Path<(String, u64)>,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> axum::response::Response {
    if let Err(e) = loopback_only(&addr) {
        return e.into_response();
    }
    let Some(hub) = s.remote.get(&hub) else {
        return (StatusCode::GONE, Json(ApiError { error: lanusb_core::tr!("nessuno guarda più questo programma", "nobody is watching this program any more").into() })).into_response();
    };
    let Some(mut input) = hub.attach_host(gen) else {
        return (StatusCode::GONE, Json(ApiError { error: lanusb_core::tr!("trasmissione superata", "stream superseded").into() })).into_response();
    };
    ws.on_upgrade(move |sock| async move {
        use axum::extract::ws::Message;
        use crate::remote::{HostMsg, HostOut};
        use futures_util::{SinkExt, StreamExt};
        let (mut tx, mut rx) = sock.split();
        loop {
            tokio::select! {
                m = input.recv() => match m {
                    Some(m) => {
                        if tx.send(Message::Text(serde_json::to_string(&m).unwrap_or_default().into())).await.is_err() {
                            break;
                        }
                    }
                    None => break, // nessuno guarda più
                },
                m = rx.next() => match m {
                    Some(Ok(Message::Binary(b))) => {
                        if !hub.host_out(gen, HostOut::Frame(b)) {
                            break;
                        }
                    }
                    Some(Ok(Message::Text(t))) => {
                        if let Ok(m) = serde_json::from_str::<HostMsg>(&t) {
                            hub.host_out(gen, HostOut::Msg(m));
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    _ => {}
                },
            }
        }
        let _ = tx.close().await;
        hub.host_ended(gen, None);
    })
}

impl Server {
    /// Avvia la cattura della finestra: nell'agente della sessione utente
    /// (Windows), oppure qui (Debian, prove).
    fn start_remote_host(self: &Arc<Self>, hub: &Arc<crate::remote::RemoteHub>) {
        if !self.cfg.launch_via_agent {
            // Senza dati veri del sistema (prove, principale finto): finestra finta.
            crate::remote::start_in_process(hub.clone(), !self.cfg.gather_facts);
            return;
        }
        let gen = hub.host_starting();
        self.streams.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push_back(StreamRequest { hub: hub.id.clone(), gen, app: hub.app.clone() });
        self.stream_ready.notify_waiters();
        let hub = hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(20)).await;
            if hub.host_unclaimed(gen) {
                hub.host_ended(gen, Some(lanusb_core::tr!("nessuno ha fatto l'accesso a Windows sul server: serve un utente collegato per mostrare i programmi", "nobody is signed in to Windows on the server: a signed-in user is needed to show programs").into()));
            }
        });
    }

    /// Input ricevuto dalla finestra finta (prove).
    pub fn remote_mock_input(&self, id: &str) -> Vec<crate::remote::ViewerMsg> {
        self.remote.get(id).map(|h| h.mock_log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()).unwrap_or_default()
    }

    /// Programmi trasmessi ora e quante postazioni li guardano.
    pub fn remote_viewers(&self) -> Vec<(String, usize)> {
        self.remote.status().into_iter().map(|(a, v, _)| (a, v.len())).collect()
    }
}

impl Server {
    /// Nessuna postazione sta usando un dispositivo (per aggiornare).
    pub fn is_idle(&self) -> bool {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.values().all(|e| e.arbiter.holder_client().is_none()) && !self.jobs.busy() && self.remote.status().is_empty()
    }
}

fn no_updater<T>() -> ApiResult<T> {
    err(StatusCode::NOT_FOUND, lanusb_core::tr!("aggiornamenti non attivi su questo PC", "updates not active on this PC"))
}

async fn update_status(State(s): State<Arc<Server>>) -> ApiResult<lanusb_core::update::UpdateStatus> {
    match &s.updater {
        Some(u) => Ok(Json(u.status())),
        None => no_updater(),
    }
}

/// Pacchetto per le postazioni: trasmesso a pezzi dal disco (non resta in
/// memoria, anche con più postazioni che si aggiornano insieme) e riprendibile.
async fn update_package(State(s): State<Arc<Server>>, Path(target): Path<String>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let t: Option<lanusb_core::update::PackageTarget> = serde_json::from_value(serde_json::Value::String(target)).ok();
    match t.and_then(|t| s.updater.as_ref()?.package(t)) {
        Some((p, _)) => {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            crate::transfer::serve_file(&p, &name, Some("application/octet-stream"), &headers, false).await
        }
        None => (StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!("pacchetto non disponibile", "package not available").into() })).into_response(),
    }
}

async fn update_check(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> ApiResult<lanusb_core::update::UpdateStatus> {
    loopback_only(&addr)?;
    let Some(u) = s.updater.clone() else { return no_updater() };
    if let Err(e) = u.check().await {
        return err(StatusCode::BAD_GATEWAY, format!("{e:#}"));
    }
    Ok(Json(u.status()))
}

async fn update_install(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> ApiResult<lanusb_core::update::UpdateStatus> {
    loopback_only(&addr)?;
    let Some(u) = s.updater.clone() else { return no_updater() };
    match u.install_now() {
        Ok(()) => Ok(Json(u.status())),
        Err(e) => err(StatusCode::CONFLICT, format!("{e:#}")),
    }
}

/// Da una versione di prova all'ultima ufficiale, dopo un backup completo.
async fn update_back(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> ApiResult<serde_json::Value> {
    loopback_only(&addr)?;
    let Some(u) = s.updater.clone() else { return no_updater() };
    let parts: Vec<String> = crate::server_admin::PARTS.iter().map(|(p, _)| p.to_string()).collect();
    let (dir, manifest) = (s.cfg.data_dir.clone(), s.backup_manifest(&parts));
    let saved = tokio::task::spawn_blocking(move || crate::server_admin::save_backup(&dir, manifest)).await.ok().flatten();
    let Some(saved) = saved else {
        return err(StatusCode::INTERNAL_SERVER_ERROR, lanusb_core::tr!("il backup delle impostazioni non è riuscito: non cambio versione", "the settings backup failed: not changing version"));
    };
    match u.go_back() {
        Ok(v) => Ok(Json(serde_json::json!({ "version": v, "backup": saved }))),
        Err(e) => err(StatusCode::CONFLICT, format!("{e:#}")),
    }
}

async fn update_settings(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(new): Json<lanusb_core::update::UpdateSettings>,
) -> ApiResult<lanusb_core::update::UpdateStatus> {
    loopback_only(&addr)?;
    let Some(u) = s.updater.clone() else { return no_updater() };
    match u.set_settings(new) {
        Ok(()) => Ok(Json(u.status())),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")),
    }
}

// ------------------------------------------------- lavori AutoShare

use crate::jobs::{JobDevice, JobKind, JobView, ScanRequest};
use lanusb_core::autoshare::jobs::JobId;

impl Server {
    fn job_device(key: &DeviceKey, e: &DeviceEntry) -> JobDevice {
        JobDevice {
            key: key.clone(),
            name: e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone()),
            busid: e.info.busid.clone(),
            scanner_id: e.settings.scanner_id.clone(),
            printer_queue: e.settings.printer_queue.clone(),
            print_presets: e.settings.print_presets.clone(),
            paused: e.arbiter.holder_client().is_some(),
        }
    }

    /// Dispositivi che eseguono lavori adesso (collegati, in AutoShare).
    fn job_devices(&self) -> Vec<JobDevice> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices
            .iter()
            .filter(|(_, e)| e.online && e.settings.mode == Mode::AutoShare && (matches!(e.kind, DeviceKind::Scanner | DeviceKind::Printer) || e.can_scan()))
            .map(|(k, e)| Self::job_device(k, e))
            .collect()
    }

    fn job_target(&self, key: &str, client: &str, kind: JobKind) -> Result<(JobDevice, lanusb_core::model::Priority), (StatusCode, Json<ApiError>)> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let key = DeviceKey(key.to_string());
        let fail = |c: StatusCode, m: String| (c, Json(ApiError { error: m }));
        let e = g.devices.get(&key).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device").into()))?;
        if e.settings.mode != Mode::AutoShare {
            return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è condiviso dal server", "the device is not shared by the server").into()));
        }
        let ok_kind = match kind {
            JobKind::Scan => e.can_scan(),
            JobKind::Print => e.kind == DeviceKind::Printer,
        };
        if !ok_kind {
            return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è {}", e.info.description, if kind == JobKind::Scan { "uno scanner" } else { "una stampante" }), format!("{} is not {}", e.info.description, if kind == JobKind::Scan { "a scanner" } else { "a printer" }))));
        }
        if client.trim().is_empty() {
            return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome client mancante", "client name missing").into()));
        }
        if !self.may_use(&e.settings, client) {
            return Err(fail(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {client} non è ammesso per questo dispositivo"), format!("client {client} is not allowed for this device"))).to_string()));
        }
        Ok((Self::job_device(&key, e), e.settings.priority_of(client)))
    }

    /// Stampanti su cui può stampare il telefono `client`.
    pub fn portal_printers(&self, client: &str) -> Vec<serde_json::Value> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices
            .iter()
            .filter(|(_, e)| e.online && e.kind == DeviceKind::Printer && e.settings.mode == Mode::AutoShare && e.settings.printer_queue.is_some() && self.may_use(&e.settings, client))
            .map(|(k, e)| serde_json::json!({ "key": k.0, "name": e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone()) }))
            .collect()
    }

    /// Foto da stampare mandata da un telefono (bloccante: scrive su disco).
    pub fn portal_print(&self, key: &str, client: &str, name: &str, settings: lanusb_core::autoshare::print::PrintSettings, data: &[u8]) -> Result<JobView, ApiErr> {
        let (dev, prio) = self.job_target(key, client, JobKind::Print)?;
        self.jobs.print(&dev, client, prio, name, settings, data, self.now()).or_else(|e| jobs_err(e).map(|Json(v)| v))
    }

    pub fn job(&self, id: &str) -> Option<JobView> {
        self.jobs.get(lanusb_core::autoshare::jobs::JobId(uuid::Uuid::parse_str(id).ok()?))
    }

    pub fn post(&self) -> &Arc<crate::post::PostOffice> {
        &self.post
    }

    /// Scatto in studio visto da un telefono o tablet ammesso alla fotocamera:
    /// (chiave, nome della fotocamera).
    pub fn portal_studio(&self, client: &str) -> Option<(String, String)> {
        let key = self.tether.open_key()?;
        self.camera_target(&key, Some(client)).ok()?;
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.clone()))?;
        Some((key, e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone())))
    }

    pub fn tether(&self) -> &crate::tether::Tether {
        &self.tether
    }

    pub fn clip(&self) -> &Arc<crate::clip::hub::Hub> {
        &self.clip
    }

    pub fn desk(&self) -> &Arc<crate::desk::hub::Hub> {
        &self.desk
    }

    /// PC a cui un telefono può mandare qualcosa (e se sono accesi).
    pub fn post_people(&self) -> Vec<(String, bool)> {
        let here = crate::client::default_client_name();
        let mut names: Vec<String> = self.clients().into_iter().filter(|c| c.status == lanusb_core::identity::ClientStatus::Approved).map(|c| c.name).collect();
        if !names.iter().any(|n| n.eq_ignore_ascii_case(&here)) {
            names.insert(0, here);
        }
        names.into_iter().map(|n| (n.clone(), self.post.is_online(&n))).collect()
    }

    /// Avvenimento per un lavoro finito o che aspetta l'originale.
    fn job_event(&self, id: lanusb_core::autoshare::jobs::JobId) {
        use crate::events::EventKind;
        use lanusb_core::autoshare::jobs::JobState;
        let Some(j) = self.jobs.get(id) else { return };
        let job = id.0.to_string();
        let kind = match &j.state {
            JobState::Done => EventKind::JobDone { client: j.client.clone(), job, title: j.title.clone(), scan: j.kind == crate::jobs::JobKind::Scan },
            JobState::Failed { error } => EventKind::JobFailed { client: j.client.clone(), job, title: j.title.clone(), error: error.clone() },
            JobState::WaitingConfirm => EventKind::JobWaitingConfirm { client: j.client.clone(), job, title: j.title.clone() },
            _ => return,
        };
        self.events.push(&j.device, &j.device_name, kind);
    }

    /// Scansioni che arrivano in cima alla coda e aspettano "originale
    /// posizionato": avvenimento (e notifica) una volta per lavoro.
    fn spawn_job_watcher(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let s = self.clone();
        tokio::spawn(async move {
            let mut told: std::collections::HashSet<lanusb_core::autoshare::jobs::JobId> = Default::default();
            loop {
                let changed = s.jobs.changed.notified();
                let waiting: Vec<_> = s
                    .job_devices()
                    .iter()
                    .flat_map(|d| s.jobs.list(&d.key))
                    .filter(|j| j.state == lanusb_core::autoshare::jobs::JobState::WaitingConfirm)
                    .map(|j| j.id)
                    .collect();
                for id in &waiting {
                    if told.insert(*id) {
                        s.job_event(*id);
                    }
                }
                told.retain(|id| waiting.contains(id));
                tokio::select! {
                    _ = changed => {}
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
            }
        })
    }

    /// Stampanti AutoShare: ogni minuto lo stato della coda; un avviso nuovo
    /// (carta finita, inceppamento, consumabile) diventa un avvenimento,
    /// notificato a chi ha stampato per ultimo con LanUSB.
    fn spawn_printer_watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let s = self.clone();
        tokio::spawn(async move {
            let mut seen: HashMap<DeviceKey, std::collections::BTreeMap<String, String>> = HashMap::new();
            loop {
                let queues: Vec<(DeviceKey, String, String)> = {
                    let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    g.devices
                        .iter()
                        // In prestito in USB fisico la coda del server risulta spenta: niente avvisi.
                        .filter(|(_, e)| e.online && e.settings.mode == Mode::AutoShare && e.kind == DeviceKind::Printer && e.arbiter.holder_client().is_none())
                        .filter_map(|(k, e)| {
                            let name = e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
                            e.settings.printer_queue.clone().map(|q| (k.clone(), q, name))
                        })
                        .collect()
                };
                seen.retain(|k, _| queues.iter().any(|q| &q.0 == k));
                for (key, queue, name) in queues {
                    let Some(st) = crate::supplies::printer_status(&queue).await else { continue };
                    let now = crate::supplies::alerts(&st);
                    let before = seen.insert(key.clone(), now.clone());
                    // Alla prima lettura niente avvisi per lo stato che c'era già.
                    let Some(before) = before else { continue };
                    for (reason, text) in now.iter().filter(|(r, _)| !before.contains_key(*r)) {
                        // Chi stampa adesso, o chi ha stampato per ultimo.
                        let client = s.jobs.list(&key).into_iter().find(|j| j.kind == crate::jobs::JobKind::Print).map(|j| j.client).unwrap_or_default();
                        tracing::warn!("stampante {name}: {text}");
                        s.events.push(&key.0, &name, crate::events::EventKind::PrinterAlert { client, reason: reason.clone(), text: text.clone() });
                    }
                }
                // Ogni minuto (nelle prove, con l'aggiornamento rapido, prima).
                tokio::time::sleep((s.cfg.refresh * 30).min(Duration::from_secs(60))).await;
            }
        })
    }

    /// Coda di stampa del dispositivo: (coda, nome, in prestito USB fisico).
    fn print_queue_target(&self, key: &str) -> Result<(String, String, bool), ApiErr> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let fail = |c: StatusCode, m: &str| (c, Json(ApiError { error: m.to_string() }));
        let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        let q = e
            .settings
            .printer_queue
            .clone()
            .ok_or_else(|| fail(StatusCode::CONFLICT, lanusb_core::tr!("nessuna coda di stampa impostata per il dispositivo", "no print queue set for the device")))?;
        let name = e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
        Ok((q, name, e.arbiter.holder_client().is_some()))
    }

    /// La coda del sistema è in pausa?
    async fn queue_paused(&self, queue: &str) -> bool {
        if !self.cfg.gather_facts {
            return false;
        }
        if cfg!(windows) {
            let q = queue.to_string();
            return tokio::task::spawn_blocking(move || lanusb_core::spooler::windows_queue_state(&q)).await.ok().flatten().is_some_and(|st| st.reasons.iter().any(|r| r == "paused"));
        }
        crate::supplies::printer_status(queue).await.is_some_and(|st| st.reasons.iter().any(|r| r == "paused"))
    }

    async fn print_queue_view(&self, key: &str, by: Option<&str>) -> Result<crate::printq::QueueView, ApiErr> {
        let (queue, name, loaned) = self.print_queue_target(key)?;
        let (sp, q2) = (self.cfg.spooler.clone(), queue.clone());
        let jobs = tokio::task::spawn_blocking(move || sp.jobs(&q2))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() })))?
            .map_err(|e| (StatusCode::BAD_GATEWAY, Json(ApiError { error: lanusb_core::tr!(format!("coda di stampa non letta: {e}"), format!("print queue not read: {e}")) })))?;
        let queue_paused = self.queue_paused(&queue).await;
        let autoshare = self.jobs.print_refs();
        let mut w = self.print_watch.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(crate::printq::view(&mut w, crate::printq::ViewInput { queue: &queue, device_name: &name, jobs, now: unix_now(), by, autoshare: &autoshare, loaned, queue_paused }))
    }

    /// Controllo delle code di stampa del sistema: i lavori rimasti in errore
    /// (stampante spenta o scollegata, porta USB sparita durante un prestito)
    /// ripartono da soli quando la stampante è di nuovo collegata.
    fn spawn_print_queue_watch(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let s = self.clone();
        tokio::spawn(async move {
            // Code che non si leggono (es. CUPS assente): si riprova più tardi.
            let mut skip: HashMap<String, std::time::Instant> = HashMap::new();
            loop {
                let targets: Vec<(String, String, bool)> = {
                    let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut v: Vec<(String, String, bool)> = Vec::new();
                    for e in g.devices.values().filter(|e| e.kind == DeviceKind::Printer) {
                        let Some(q) = e.settings.printer_queue.clone() else { continue };
                        if v.iter().any(|(x, _, _)| *x == q) {
                            continue;
                        }
                        let name = e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
                        v.push((q, name, e.online && e.arbiter.holder_client().is_none()));
                    }
                    v
                };
                skip.retain(|_, t| t.elapsed() < Duration::from_secs(300));
                for (queue, name, ready) in targets {
                    if skip.contains_key(&queue) {
                        continue;
                    }
                    let (sp, q2) = (s.cfg.spooler.clone(), queue.clone());
                    let jobs = match tokio::task::spawn_blocking(move || sp.jobs(&q2)).await {
                        Ok(Ok(j)) => j,
                        _ => {
                            skip.insert(queue, std::time::Instant::now());
                            continue;
                        }
                    };
                    let restart = {
                        let mut w = s.print_watch.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                        crate::printq::auto_restarts(&mut w, &queue, &jobs, unix_now(), ready)
                    };
                    for id in restart {
                        let doc = jobs.iter().find(|j| j.id == id).map(|j| j.document.clone()).unwrap_or_default();
                        let (sp, q2) = (s.cfg.spooler.clone(), queue.clone());
                        match tokio::task::spawn_blocking(move || sp.control(&q2, id, lanusb_core::spooler::JobAction::Restart)).await {
                            Ok(Ok(())) => tracing::warn!("stampante {name}: «{doc}» era fermo in errore nella coda «{queue}», rimandato in stampa"),
                            Ok(Err(e)) => tracing::warn!("stampante {name}: «{doc}» fermo in errore, non rimandato: {e}"),
                            Err(_) => {}
                        }
                    }
                }
                tokio::time::sleep((s.cfg.refresh * 10).clamp(Duration::from_millis(500), Duration::from_secs(15))).await;
            }
        })
    }

    /// Lavoratore: avvia i lavori pronti e li esegue in parallelo tra
    /// dispositivi diversi (uno alla volta per dispositivo).
    fn spawn_job_worker(self: &Arc<Self>) -> tokio::task::JoinHandle<()> {
        let s = self.clone();
        tokio::spawn(async move {
            loop {
                let ready = s.jobs.start_ready(&s.job_devices(), s.now());
                for (dev, id, spec) in ready {
                    let s2 = s.clone();
                    tokio::spawn(async move {
                        tracing::info!("AutoShare: avvio lavoro {} su {}", id.0, dev.name);
                        let s3 = s2.clone();
                        let d2 = dev.clone();
                        let r = tokio::task::spawn_blocking(move || s3.jobs.execute(&d2, id, &spec)).await.unwrap_or_else(|e| Err(e.to_string()));
                        s2.jobs.finish(&dev.key, id, r, s2.now());
                        s2.job_event(id);
                    });
                }
                let changed = s.jobs.changed.notified();
                tokio::select! {
                    _ = changed => {}
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
            }
        })
    }
}

#[derive(serde::Deserialize)]
struct EventsQuery {
    #[serde(default)]
    since: u64,
    /// Secondi di attesa se non c'è niente di nuovo (massimo 30).
    #[serde(default)]
    wait: u64,
    client: Option<String>,
    /// Livello degli avvenimenti che la postazione conosce: 0 fino alla
    /// 0.3.8 (non sa scartare quelli nuovi), 1 dalla 0.3.9 (avvisi delle
    /// stampanti e tipi futuri ignorati), 2 dalla 0.4.3 (l'agente risponde
    /// alla raccolta dei log).
    #[serde(default)]
    ext: u32,
}

async fn list_events(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<EventsQuery>) -> Json<crate::events::EventPage> {
    let me = requester(&who, q.client.as_deref());
    if let Some(c) = me.as_deref().filter(|_| q.ext >= 2) {
        s.logs.listening(c);
    }
    let mut page = s.events.since(q.since, Duration::from_secs(q.wait.min(30)), me.as_deref()).await;
    if q.ext < 1 {
        use crate::events::EventKind as K;
        page.events.retain(|e| !matches!(e.kind, K::PrinterAlert { .. } | K::Plugged | K::Unplugged | K::Motion { .. } | K::Guest { .. }));
    }
    if q.ext < 2 {
        page.events.retain(|e| !matches!(e.kind, crate::events::EventKind::LogRequest { .. }));
    }
    Json(page)
}

/// Chi fa la richiesta: la postazione riconosciuta, oppure (dallo stesso
/// PC) il nome indicato; `None` come "operatore" se non lo indica.
/// Secondi Unix adesso.
fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn requester(who: &Option<axum::Extension<AuthClient>>, declared: Option<&str>) -> Option<String> {
    match who {
        Some(w) => Some(w.0.name.clone()),
        None => declared.map(str::to_string).filter(|c| !c.is_empty()),
    }
}

fn jobs_err<T>(e: crate::jobs::JobsError) -> ApiResult<T> {
    use crate::jobs::JobsError as E;
    use lanusb_core::autoshare::jobs::JobError as J;
    let code = match &e {
        E::Invalid(_) => StatusCode::BAD_REQUEST,
        E::Unknown | E::Job(J::Unknown) => StatusCode::NOT_FOUND,
        E::Job(J::NotOwner) => StatusCode::FORBIDDEN,
        E::Job(_) => StatusCode::CONFLICT,
        E::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    err(code, e.to_string())
}

async fn submit_scan(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Json(r): Json<ScanRequest>) -> ApiResult<JobView> {
    let client = requester(&who, Some(&r.client)).unwrap_or_default();
    let (dev, prio) = s.job_target(&key, &client, JobKind::Scan)?;
    match s.jobs.scan(&dev, &client, prio, r.settings, s.now()) {
        Ok(v) => {
            tracing::info!("AutoShare: {client} chiede {} su {}", v.title, dev.name);
            Ok(Json(v))
        }
        Err(e) => jobs_err(e),
    }
}

#[derive(serde::Deserialize, serde::Serialize, Default)]
pub struct PrintQuery {
    #[serde(default)]
    pub client: String,
    pub name: String,
    /// Impostazioni di stampa in JSON.
    #[serde(default)]
    pub settings: Option<String>,
}

async fn submit_print(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path(key): Path<String>,
    Query(q): Query<PrintQuery>,
    body: axum::body::Bytes,
) -> ApiResult<JobView> {
    let client = requester(&who, Some(&q.client)).unwrap_or_default();
    let (dev, prio) = s.job_target(&key, &client, JobKind::Print)?;
    let settings: lanusb_core::autoshare::print::PrintSettings = match q.settings.as_deref().map(serde_json::from_str).transpose() {
        Ok(x) => x.unwrap_or_default(),
        Err(e) => return err(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("impostazioni di stampa non valide: {e}"), format!("invalid print settings: {e}"))),
    };
    let s2 = s.clone();
    let name = q.name.clone();
    let now = s.now();
    match tokio::task::spawn_blocking(move || s2.jobs.print(&dev, &client, prio, &name, settings, &body, now)).await {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => jobs_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Le ultime stampe (dalla 0.4.4): le proprie, o di tutti se scelto.
async fn prints_list(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> Json<serde_json::Value> {
    let r = &s.jobs.reprints;
    Json(serde_json::json!({ "conf": r.conf(), "can_change": may_manage(&s, &addr, &who).is_ok(), "prints": r.list(who.as_ref().map(|w| w.0.name.as_str())) }))
}

async fn prints_conf(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(c): Json<crate::reprint::Conf>) -> ApiResult<crate::reprint::Conf> {
    let by = may_manage(&s, &addr, &who)?;
    s.jobs.reprints.set_conf(c);
    let c = s.jobs.reprints.conf();
    tracing::info!("ristampa: {} giorni, {} (da {})", c.days, if c.everyone { "di tutti" } else { "ognuno le sue" }, by.as_deref().unwrap_or("server"));
    Ok(Json(c))
}

#[derive(serde::Deserialize)]
struct PrintAgain {
    #[serde(default)]
    client: String,
    copies: Option<u32>,
}

fn print_kept(s: &Server, id: uuid::Uuid, who: &Option<axum::Extension<AuthClient>>) -> Result<(crate::reprint::Print, PathBuf), ApiErr> {
    s.jobs.reprints.get(id, who.as_ref().map(|w| w.0.name.as_str())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("questa stampa non c'è più", "this print is no longer there")))
}

/// Ristampa: stessa stampante e stesse impostazioni, con le copie chieste.
async fn prints_again(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>, Json(r): Json<PrintAgain>) -> ApiResult<JobView> {
    let (p, path) = print_kept(&s, id, &who)?;
    let client = requester(&who, Some(&r.client)).unwrap_or_default();
    let (dev, prio) = s.job_target(&p.device, &client, JobKind::Print)?;
    let settings = lanusb_core::autoshare::print::PrintSettings { copies: r.copies.unwrap_or(p.settings.copies), ..p.settings };
    let now = s.now();
    let done = tokio::task::spawn_blocking(move || s.jobs.print(&dev, &client, prio, &p.name, settings, &std::fs::read(path)?, now)).await;
    match done {
        Ok(Ok(v)) => Ok(Json(v)),
        Ok(Err(e)) => jobs_err(e),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn prints_remove(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>) -> ApiResult<bool> {
    print_kept(&s, id, &who)?;
    Ok(Json(s.jobs.reprints.remove(id, who.as_ref().map(|w| w.0.name.as_str()))))
}

async fn prints_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>, headers: axum::http::HeaderMap) -> Result<axum::response::Response, ApiErr> {
    let (p, path) = print_kept(&s, id, &who)?;
    Ok(crate::transfer::serve_file(&path, &p.name, None, &headers, true).await)
}

async fn prints_thumb(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>) -> Result<axum::response::Response, ApiErr> {
    let (_, path) = print_kept(&s, id, &who)?;
    Ok(crate::thumb::serve(path, 1).await)
}

async fn list_jobs(State(s): State<Arc<Server>>, Path(key): Path<String>) -> Json<Vec<JobView>> {
    Json(s.jobs.list(&DeviceKey(key)))
}

/// Stato della stampante e livelli dei consumabili (inchiostro, nastro), letti
/// dalla coda di stampa del sistema. Vuoto se la coda non li riporta.
async fn printer_supplies(State(s): State<Arc<Server>>, Path(key): Path<String>) -> ApiResult<crate::supplies::PrinterStatus> {
    let queue = {
        let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match g.devices.get(&DeviceKey(key)) {
            Some(e) => e.settings.printer_queue.clone(),
            None => return err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")),
        }
    };
    let Some(queue) = queue else { return Ok(Json(Default::default())) };
    Ok(Json(crate::supplies::printer_status(&queue).await.unwrap_or_default()))
}

/// Coda di stampa del sistema del dispositivo (vedi [`crate::printq`]).
async fn print_queue(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<JobClientQuery>) -> ApiResult<crate::printq::QueueView> {
    let by = requester(&who, q.client.as_deref());
    s.print_queue_view(&key, by.as_deref()).await.map(Json)
}

/// Elimina un lavoro dalla coda del sistema: il proprietario, l'operatore del
/// server o, se il lavoro è bloccato, qualsiasi postazione.
async fn print_queue_delete(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path((key, id)): Path<(String, u32)>,
    Query(q): Query<JobClientQuery>,
) -> ApiResult<crate::printq::QueueView> {
    use lanusb_core::spooler::{JobAction, JobProblem};
    let by = requester(&who, q.client.as_deref());
    let v = s.print_queue_view(&key, by.as_deref()).await?;
    let Some(j) = v.jobs.iter().find(|j| j.id == id).cloned() else {
        return err(StatusCode::NOT_FOUND, lanusb_core::tr!("il lavoro non è più in coda", "the job is no longer in the queue"));
    };
    if !j.can_delete {
        return err(
            StatusCode::FORBIDDEN,
            lanusb_core::tr!(
                "il lavoro è di un'altra postazione: si può eliminare solo quando è bloccato",
                "the job belongs to another workstation: it can only be deleted when it is stuck"
            ),
        );
    }
    // Stampa AutoShare: si annulla (chi la segue la toglie anche dalla coda
    // del sistema, e la coda AutoShare va avanti).
    if let Some(jid) = j.lanusb_job {
        let _ = s.jobs.cancel(jid, None, s.now());
    }
    let (sp, queue) = (s.cfg.spooler.clone(), v.queue.clone());
    let r = tokio::task::spawn_blocking(move || sp.control(&queue, id, JobAction::Delete)).await.unwrap_or_else(|e| Err(lanusb_core::backend::BackendError::Unavailable(e.to_string())));
    let who_did = by.clone().unwrap_or_else(|| lanusb_core::tr!("operatore del server", "server operator").into());
    match r {
        Ok(()) => tracing::info!("coda «{}»: lavoro {id} «{}» eliminato da {who_did}", v.queue, j.document),
        Err(e) => {
            // Sparito nel frattempo (stampato o tolto): va bene così.
            let still = s.print_queue_view(&key, by.as_deref()).await.map(|v| v.jobs.iter().any(|x| x.id == id)).unwrap_or(true);
            if still && j.lanusb_job.is_none() {
                tracing::warn!("coda «{}»: lavoro {id} non eliminato: {e}", v.queue);
                return err(StatusCode::BAD_GATEWAY, lanusb_core::tr!(format!("il sistema non ha eliminato il lavoro: {e}"), format!("the system did not delete the job: {e}")));
            }
        }
    }
    // Windows ci mette un attimo: si aspetta che sparisca o resti «in eliminazione».
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(400)).await;
        match s.print_queue_view(&key, by.as_deref()).await {
            Ok(v) if v.jobs.iter().all(|x| x.id != id || x.problem == Some(JobProblem::Deleting)) => return Ok(Json(v)),
            Ok(_) => {}
            Err(e) => return Err(e),
        }
    }
    s.print_queue_view(&key, by.as_deref()).await.map(Json)
}

#[derive(serde::Serialize)]
struct UnblockResult {
    /// Cosa è stato fatto, per la postazione.
    done: Vec<String>,
    queue: crate::printq::QueueView,
}

/// «Sblocca»: coda in pausa ripresa, lavori fermi per un errore passato
/// rimandati, lavori rimasti «in eliminazione» tolti a forza.
async fn print_queue_unblock(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<JobClientQuery>) -> ApiResult<UnblockResult> {
    use lanusb_core::spooler::{JobAction, JobProblem};
    let by = requester(&who, q.client.as_deref());
    let v = s.print_queue_view(&key, by.as_deref()).await?;
    if v.loaned {
        return err(
            StatusCode::CONFLICT,
            lanusb_core::tr!("la stampante è in prestito in USB fisico: la coda riparte quando torna al server", "the printer is lent in physical USB: the queue restarts when it comes back to the server"),
        );
    }
    if by.is_some() && !v.can_unblock {
        return err(StatusCode::CONFLICT, lanusb_core::tr!("la coda non è bloccata", "the queue is not stuck"));
    }
    let who_did = by.clone().unwrap_or_else(|| lanusb_core::tr!("operatore del server", "server operator").into());
    let sp = s.cfg.spooler.clone();
    let queue = v.queue.clone();
    let jobs = v.jobs.clone();
    let paused = v.paused;
    let done = tokio::task::spawn_blocking(move || {
        let mut done = Vec::new();
        if paused {
            match sp.resume(&queue) {
                Ok(()) => done.push(lanusb_core::tr!("coda ripresa", "queue resumed").to_string()),
                Err(e) => done.push(lanusb_core::tr!(format!("coda non ripresa: {e}"), format!("queue not resumed: {e}"))),
            }
        }
        // Rimasti «in eliminazione»: solo fermando lo spooler.
        let deleting: Vec<u32> = jobs.iter().filter(|j| j.problem == Some(JobProblem::Deleting)).map(|j| j.id).collect();
        if !deleting.is_empty() {
            match sp.purge_stuck(&queue, &deleting) {
                Ok(()) => done.push(match deleting.len() {
                    1 => lanusb_core::tr!("tolto il documento rimasto «in eliminazione» (servizio di stampa riavviato)", "removed the document stuck “deleting” (print service restarted)").to_string(),
                    n => lanusb_core::tr!(format!("tolti {n} documenti rimasti «in eliminazione» (servizio di stampa riavviato)"), format!("removed {n} documents stuck “deleting” (print service restarted)")),
                }),
                Err(e) => done.push(lanusb_core::tr!(format!("lavori «in eliminazione» non tolti: {e}"), format!("jobs “deleting” not removed: {e}"))),
            }
        }
        for j in &jobs {
            let Some(p) = j.problem else { continue };
            let action = match p {
                JobProblem::Paused => Some(JobAction::Resume),
                // Ristampa dall'inizio solo se non ha stampato nulla (niente doppioni).
                p if (p.restartable() || p == JobProblem::NoProgress) && j.pages_printed == 0 => Some(JobAction::Restart),
                _ => None,
            };
            match action {
                Some(a) => match sp.control(&queue, j.id, a) {
                    Ok(()) => done.push(lanusb_core::tr!(format!("«{}» rimandato in stampa", j.document), format!("“{}” sent to print again", j.document))),
                    Err(e) => done.push(lanusb_core::tr!(format!("«{}» non rimandato: {e}", j.document), format!("“{}” not sent again: {e}", j.document))),
                },
                None if p != JobProblem::Deleting => done.push(format!(
                    "«{}»: {} — {}",
                    j.document,
                    j.problem_text.clone().unwrap_or_default(),
                    lanusb_core::tr!("serve un intervento sulla stampante, oppure eliminalo", "the printer needs attention, or delete it")
                )),
                None => {}
            }
        }
        done
    })
    .await
    .unwrap_or_default();
    tracing::info!("coda «{}» sbloccata da {who_did}: {}", v.queue, if done.is_empty() { "niente da fare".to_string() } else { done.join(" · ") });
    let queue = s.print_queue_view(&key, by.as_deref()).await?;
    Ok(Json(UnblockResult { done, queue }))
}

async fn get_job(State(s): State<Arc<Server>>, Path(id): Path<uuid::Uuid>) -> ApiResult<JobView> {
    match s.jobs.get(JobId(id)) {
        Some(v) => Ok(Json(v)),
        None => err(StatusCode::NOT_FOUND, lanusb_core::tr!("lavoro sconosciuto", "unknown job")),
    }
}

#[derive(serde::Deserialize, Default)]
struct JobClientQuery {
    #[serde(default)]
    client: Option<String>,
}

async fn confirm_job(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>, Query(q): Query<JobClientQuery>) -> ApiResult<JobView> {
    let by = requester(&who, q.client.as_deref());
    if let Err(e) = s.jobs.confirm(JobId(id), by.as_deref()) {
        return jobs_err(e);
    }
    get_job(State(s), Path(id)).await
}

async fn cancel_job(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>, Query(q): Query<JobClientQuery>) -> ApiResult<JobView> {
    let by = requester(&who, q.client.as_deref());
    if let Err(e) = s.jobs.cancel(JobId(id), by.as_deref(), s.now()) {
        return jobs_err(e);
    }
    get_job(State(s), Path(id)).await
}

async fn job_result(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<uuid::Uuid>, Query(q): Query<JobClientQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let by = requester(&who, q.client.as_deref());
    let files = match s.jobs.results(JobId(id), by.as_deref()) {
        Ok(x) => x,
        Err(e) => return jobs_err::<()>(e).unwrap_err().into_response(),
    };
    // Più foto: tutte insieme in uno ZIP (anche per i client più vecchi).
    if files.len() > 1 {
        let entries = files.into_iter().filter_map(|(path, _)| Some(crate::transfer::ZipEntry { name: path.file_name()?.to_string_lossy().into_owned(), path })).collect();
        return crate::transfer::zip_response(entries, &crate::jobs::zip_name(JobId(id)));
    }
    send_result(files.into_iter().next(), &headers).await
}

/// Una sola delle foto separate (la prima è la 1).
async fn job_result_one(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((id, n)): Path<(uuid::Uuid, usize)>, Query(q): Query<JobClientQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let by = requester(&who, q.client.as_deref());
    match s.jobs.results(JobId(id), by.as_deref()) {
        Ok(f) => send_result(n.checked_sub(1).and_then(|n| f.into_iter().nth(n)), &headers).await,
        Err(e) => jobs_err::<()>(e).unwrap_err().into_response(),
    }
}

/// Formati di carta della stampante (dalla 0.4.4), per impaginare le foto.
async fn print_caps(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<JobClientQuery>) -> ApiResult<lanusb_core::autoshare::print::PrintCaps> {
    let client = requester(&who, q.client.as_deref()).unwrap_or_default();
    let (dev, _) = s.job_target(&key, &client, JobKind::Print)?;
    let Some(queue) = dev.printer_queue else { return Ok(Json(Default::default())) };
    Ok(Json(tokio::task::spawn_blocking(move || s.jobs.print_caps(&queue)).await.unwrap_or_default()))
}

/// Risoluzioni, area e originali dello scanner, come li dichiara il driver.
async fn scan_caps(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<JobClientQuery>) -> ApiResult<lanusb_core::autoshare::scan::ScanCaps> {
    let client = requester(&who, q.client.as_deref()).unwrap_or_default();
    let (dev, _) = s.job_target(&key, &client, JobKind::Scan)?;
    Ok(Json(tokio::task::spawn_blocking(move || s.jobs.scan_caps(&dev)).await.unwrap_or_default()))
}

async fn send_result(file: Option<(PathBuf, &'static str)>, headers: &axum::http::HeaderMap) -> axum::response::Response {
    let Some((path, mime)) = file else { return (StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!("file non trovato", "file not found").into() })).into_response() };
    if !path.is_file() {
        return (StatusCode::GONE, Json(ApiError { error: lanusb_core::tr!("file non più disponibile", "file no longer available").into() })).into_response();
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Le scansioni TIFF viaggiano compresse (vedi transfer::Compressible).
    crate::transfer::serve_file(&path, &name, Some(mime), headers, false).await
}

// ------------------------------------------------------------ cartelle di scambio

#[derive(serde::Deserialize, Default)]
struct ExchangeQuery {
    client: Option<String>,
    /// Foto di una stampa: in una cartella a parte, così non coprono i file
    /// del client con lo stesso nome (dalla 0.4.4).
    #[serde(default)]
    batch: Option<String>,
    /// Caricamento a blocchi: posizione del blocco e misura del file intero.
    #[serde(default)]
    offset: Option<u64>,
    #[serde(default)]
    total: Option<u64>,
}

impl Server {
    fn exchange_dir(&self, who: &Option<axum::Extension<AuthClient>>, q: &ExchangeQuery) -> Result<PathBuf, (StatusCode, Json<ApiError>)> {
        let client = requester(who, q.client.as_deref())
            .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(ApiError { error: lanusb_core::tr!("nome client mancante", "client name missing").into() })))?;
        let fail = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() }));
        let dir = crate::exchange::dir_for(&crate::exchange::root(&self.cfg.data_dir), &client).map_err(fail)?;
        match q.batch.as_deref() {
            None => Ok(dir),
            Some(b) if (8..=40).contains(&b.len()) && b.bytes().all(|c| c.is_ascii_alphanumeric()) => crate::exchange::batch_dir(&dir, b).map_err(fail),
            Some(_) => Err((StatusCode::BAD_REQUEST, Json(ApiError { error: "batch".into() }))),
        }
    }
}

#[derive(serde::Deserialize)]
struct PrintWizardReq {
    /// File già caricato nella cartella di scambio del client.
    #[serde(default)]
    name: String,
    /// Più foto insieme (dalla 0.4.4).
    #[serde(default)]
    names: Vec<String>,
}

/// «Stampa con LanUSB»: la finestra «Stampa immagini» di Windows per una
/// foto della cartella di scambio, come programma remoto per quel client.
async fn print_wizard(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<ExchangeQuery>, Json(r): Json<PrintWizardReq>) -> ApiResult<serde_json::Value> {
    if !cfg!(windows) && s.cfg.gather_facts {
        return err(StatusCode::NOT_IMPLEMENTED, lanusb_core::tr!("«Stampa immagini» è di Windows: il server non è un PC Windows", "\"Print Pictures\" is a Windows feature: the server is not a Windows PC"));
    }
    let client = requester(&who, q.client.as_deref()).unwrap_or_default();
    let dir = s.exchange_dir(&who, &q)?;
    let names = if r.names.is_empty() { vec![r.name] } else { r.names };
    let mut files = Vec::new();
    for n in &names {
        let f = exchange_file(&dir, n)?;
        if !f.is_file() {
            return err(StatusCode::NOT_FOUND, lanusb_core::tr!("file non trovato nella cartella di scambio", "file not found in the exchange folder"));
        }
        files.push(f.to_string_lossy().into_owned());
    }
    if q.batch.is_some() && files.iter().map(|f| f.len() + 3).sum::<usize>() > 20_000 {
        files = vec![dir.to_string_lossy().into_owned()];
    }
    let me = std::env::current_exe().map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() })))?;
    // Senza console: lanusbw.exe accanto a lanusb.exe.
    let exe = Some(me.with_file_name("lanusbw.exe")).filter(|p| p.is_file()).unwrap_or(me);
    let app = RemoteAppConfig {
        name: lanusb_core::tr!("Stampa immagini", "Print Pictures").into(),
        exe: exe.to_string_lossy().into_owned(),
        args: std::iter::once("print-wizard".into()).chain(q.batch.is_some().then(|| "--clean".into())).chain(files).collect(),
        mode: lanusb_core::autoshare::remoteapp::RemoteAppMode::Hidden,
        allowed_clients: vec![client.clone()],
        ..RemoteAppConfig::default()
    };
    let id = format!("print-{}", &lanusb_core::identity::random_nonce()[..12]);
    tracing::info!("Stampa immagini di {} per {client}", if names.len() == 1 { names[0].clone() } else { format!("{} foto", names.len()) });
    {
        let mut w = s.print_watch.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        names.iter().for_each(|n| w.wizard_opened(n, &client));
    }
    s.adhoc_apps.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id.clone(), app);
    Ok(Json(serde_json::json!({ "id": id })))
}

fn exchange_file(dir: &std::path::Path, name: &str) -> Result<PathBuf, (StatusCode, Json<ApiError>)> {
    crate::exchange::safe_file_name(name)
        .map(|n| dir.join(n))
        .ok_or_else(|| (StatusCode::BAD_REQUEST, Json(ApiError { error: lanusb_core::tr!("nome di file non valido", "invalid file name").into() })))
}

async fn exchange_list(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<ExchangeQuery>) -> ApiResult<crate::exchange::Listing> {
    let dir = s.exchange_dir(&who, &q)?;
    let files = crate::exchange::list(&dir).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() })))?;
    Ok(Json(crate::exchange::Listing { path: dir.display().to_string(), files }))
}

async fn exchange_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(name): Path<String>, Query(q): Query<ExchangeQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    match s.exchange_dir(&who, &q).and_then(|d| exchange_file(&d, &name)) {
        Ok(p) => crate::transfer::serve_file(&p, &name, Some("application/octet-stream"), &headers, false).await,
        Err(e) => e.into_response(),
    }
}

async fn exchange_put(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path(name): Path<String>,
    Query(q): Query<ExchangeQuery>,
    body: axum::body::Body,
) -> ApiResult<crate::exchange::FileEntry> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let dir = s.exchange_dir(&who, &q)?;
    let path = exchange_file(&dir, &name)?;
    let io = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() }));
    // Si scrive a parte e si rinomina alla fine: il programma non vede mai
    // un file a metà.
    let part = dir.join(format!(".{name}.part"));
    // A blocchi (dalla 0.4.4): i file grossi riprendono da dove erano.
    if let (Some(offset), Some(total)) = (q.offset, q.total) {
        return exchange_chunk(&part, &path, name, offset, total, body).await;
    }
    let written = async {
        let mut f = tokio::fs::File::create(&part).await.map_err(io)?;
        let mut stream = body.into_data_stream();
        let mut size = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| (StatusCode::BAD_REQUEST, Json(ApiError { error: e.to_string() })))?;
            size += chunk.len() as u64;
            if size > crate::exchange::MAX_UPLOAD as u64 {
                return Err((StatusCode::PAYLOAD_TOO_LARGE, Json(ApiError { error: lanusb_core::tr!("file troppo grande (massimo 1 GB)", "file too large (1 GB at most)").into() })));
            }
            f.write_all(&chunk).await.map_err(io)?;
        }
        f.flush().await.map_err(io)?;
        drop(f);
        tokio::fs::rename(&part, &path).await.map_err(io)?;
        Ok(size)
    }
    .await;
    // Interrotto, troppo grande o disco pieno: niente file a metà.
    let size = written.inspect_err(|_| {
        let _ = std::fs::remove_file(&part);
    })?;
    let modified = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    Ok(Json(crate::exchange::FileEntry { name, size, modified }))
}

/// Un blocco di un file: risponde con quanto è arrivato finora (409 e la
/// misura giusta se il blocco non è quello atteso).
async fn exchange_chunk(part: &std::path::Path, path: &std::path::Path, name: String, offset: u64, total: u64, body: axum::body::Body) -> ApiResult<crate::exchange::FileEntry> {
    use tokio::io::AsyncWriteExt;
    let io = |e: std::io::Error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: e.to_string() }));
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if total > crate::exchange::MAX_CHUNKED {
        return err(StatusCode::PAYLOAD_TOO_LARGE, lanusb_core::tr!("file troppo grande (massimo 8 GB)", "file too large (8 GB at most)"));
    }
    if crate::portal::free_space(part.parent().unwrap_or(part)).is_some_and(|f| f < total.saturating_sub(offset) + (256 << 20)) {
        return err(StatusCode::INSUFFICIENT_STORAGE, lanusb_core::tr!("spazio finito sul server", "server disk is full"));
    }
    let data = axum::body::to_bytes(body, crate::post::MAX_CHUNK).await.map_err(|e| (StatusCode::BAD_REQUEST, Json(ApiError { error: e.to_string() })))?;
    let have = if offset == 0 { 0 } else { tokio::fs::metadata(part).await.map(|m| m.len()).unwrap_or(0) };
    if have == offset && offset + data.len() as u64 <= total {
        let mut f = if offset == 0 { tokio::fs::File::create(part).await } else { tokio::fs::OpenOptions::new().append(true).open(part).await }.map_err(io)?;
        f.write_all(&data).await.map_err(io)?;
        f.flush().await.map_err(io)?;
        drop(f);
        let size = offset + data.len() as u64;
        if size == total {
            tokio::fs::rename(part, path).await.map_err(io)?;
        }
        return Ok(Json(crate::exchange::FileEntry { name, size, modified: now() }));
    }
    // Non è il blocco atteso: chi manda riparte da qui.
    Ok(Json(crate::exchange::FileEntry { name, size: have, modified: now() }))
}

async fn exchange_delete(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(name): Path<String>, Query(q): Query<ExchangeQuery>) -> Result<StatusCode, (StatusCode, Json<ApiError>)> {
    let dir = s.exchange_dir(&who, &q)?;
    let path = exchange_file(&dir, &name)?;
    tokio::fs::remove_file(&path).await.map_err(|e| (StatusCode::NOT_FOUND, Json(ApiError { error: e.to_string() })))?;
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------- chiavette e dischi

#[derive(serde::Deserialize, Default)]
struct FilesQuery {
    #[serde(default)]
    client: Option<String>,
    /// Volume (partizione) del disco: 0 = il primo.
    #[serde(default)]
    vol: usize,
    /// Percorso nel volume, con `/`.
    #[serde(default)]
    path: String,
    /// Rinomina / sposta: nuovo percorso nel volume.
    #[serde(default)]
    to: Option<String>,
    /// Elimina anche una cartella piena.
    #[serde(default)]
    recursive: bool,
    /// Caricamento a blocchi: posizione del blocco nel file (dalla 0.3.9).
    #[serde(default)]
    offset: Option<u64>,
    /// Ultimo blocco: il file è completo.
    #[serde(default)]
    done: bool,
    /// Dimensione finale del file (per controllare subito lo spazio).
    #[serde(default)]
    size: Option<u64>,
    /// Data del file sul PC da cui arriva (secondi dal 1970).
    #[serde(default)]
    mtime: Option<u64>,
    /// Da aprire nel browser invece di scaricare (anteprima).
    #[serde(default)]
    inline: bool,
    /// Miniatura: 0 = subito, 1 = nitida, 2 = anteprima intera (negativi).
    #[serde(default)]
    level: u8,
    /// ZIP: più percorsi, uno per riga.
    #[serde(default)]
    paths: Option<String>,
}

type ApiErr = (StatusCode, Json<ApiError>);

fn api_err(code: StatusCode, msg: impl Into<String>) -> ApiErr {
    (code, Json(ApiError { error: msg.into() }))
}

impl Server {
    /// Prima di passare un disco a una postazione in USB fisico: dati in
    /// sospeso scritti e volumi smontati sul principale.
    fn release_disk(&self, busid: &str) {
        if !self.cfg.gather_facts {
            return;
        }
        let info = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            g.devices.values().find(|e| e.info.busid == busid && e.kind == DeviceKind::Storage).map(|e| e.info.clone())
        };
        if let Some(info) = info {
            match crate::storage::eject(&crate::storage::Ident::host(&info), false) {
                Ok(done) => tracing::info!("{}: smontato prima del passaggio ({done})", info.description),
                Err(e) => tracing::warn!("{}: smontaggio prima del passaggio non riuscito: {e}", info.description),
            }
            self.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        }
    }

    /// Disco `key` in AutoShare per la postazione `client`; `write`: per
    /// modificare (non in sola lettura). Restituisce dispositivo e sola lettura.
    /// Nome del dispositivo come lo vedono i client.
    fn device_name(&self, key: &str) -> Option<String> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.to_string()))?;
        let n = e.settings.display_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
        Some(crate::bluetooth::safe_name(&n)).filter(|n| !n.is_empty())
    }

    fn disk(&self, key: &str, client: Option<&str>, write: bool) -> Result<(UsbDeviceInfo, bool), ApiErr> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        if e.kind != DeviceKind::Storage {
            return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è una chiavetta o un disco", e.info.description), format!("{} is not a USB drive or disk", e.info.description))));
        }
        if e.settings.mode != Mode::AutoShare {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("il disco non è condiviso dal server", "the disk is not shared by the server")));
        }
        if !e.online {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("il disco non è collegato al server", "the disk is not plugged into the server")));
        }
        if let Some(c) = client {
            if !self.may_use(&e.settings, c) {
                return Err(api_err(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questo disco"), format!("client {c} is not allowed for this disk"))).to_string()));
            }
        }
        if write && e.settings.read_only {
            return Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("disco in sola lettura (impostazione del server)", "read-only disk (setting of the server)")));
        }
        Ok((e.info.clone(), e.settings.read_only))
    }

    /// Volumi montati del disco (sul principale si montano se serve).
    fn disk_volumes(&self, key: &str, info: &UsbDeviceInfo) -> Vec<crate::storage::Volume> {
        if !self.cfg.gather_facts {
            return vec![crate::storage::mock_volume(&self.cfg.data_dir, &info.busid)];
        }
        if let Some((t, v)) = self.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(key) {
            if t.elapsed() < Duration::from_secs(15) && v.iter().all(|v| v.mount.exists()) && !v.is_empty() {
                return v
                    .iter()
                    .cloned()
                    .map(|mut v| {
                        if let Some((total, free)) = crate::storage::space(&v.mount) {
                            (v.total, v.free) = (total, free);
                        }
                        v
                    })
                    .collect();
            }
        }
        let v = crate::storage::volumes(&crate::storage::Ident::host(info), true);
        self.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(key.to_string(), (std::time::Instant::now(), v.clone()));
        v
    }

    /// Percorso sul principale per `q.path` (o `rel`) nel volume `q.vol`.
    async fn disk_path(self: &Arc<Self>, key: &str, who: &Option<axum::Extension<AuthClient>>, q: &FilesQuery, write: bool, rel: Option<&str>, must_exist: bool) -> Result<(PathBuf, PathBuf), ApiErr> {
        let client = requester(who, q.client.as_deref());
        let (info, _) = self.disk(key, client.as_deref(), write)?;
        let (me, key2) = (self.clone(), key.to_string());
        let vols = tokio::task::spawn_blocking(move || me.disk_volumes(&key2, &info)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let vol = vols.get(q.vol).ok_or_else(|| {
            api_err(
                StatusCode::SERVICE_UNAVAILABLE,
                lanusb_core::tr!("nessun volume leggibile sul disco (formato non riconosciuto dal server?)", "no readable volume on the disk (format not recognised by the server?)"),
            )
        })?;
        let p = crate::storage::resolve(&vol.mount, rel.unwrap_or(&q.path), must_exist).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("percorso non trovato", "path not found")))?;
        Ok((vol.mount.clone(), p))
    }
}

/// Come staccare e riattaccare il cavo (vedi [`crate::restart`]). Solo se
/// nessuno lo tiene in USB fisico: chi lo usa perderebbe il lavoro.
async fn restart_device(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let by = requester(&who, q.client.as_deref());
    let _turn = ONE.try_lock().map_err(|_| api_err(StatusCode::CONFLICT, lanusb_core::tr!("un altro riavvio è già in corso", "another restart is already running")))?;
    let (info, kind, name) = {
        let now = s.now();
        let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.clone())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        if !e.online {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è collegato al server", "the device is not plugged into the server")));
        }
        if let Some(c) = by.as_deref() {
            if e.settings.mode == Mode::Disabled || !s.may_use(&e.settings, c) {
                return Err(api_err(StatusCode::FORBIDDEN, s.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!("questo client non può usare il dispositivo", "this client cannot use the device").to_string())));
            }
        }
        if let Some(h) = e.arbiter.snapshot(now).holder {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!(format!("lo sta usando {}: va prima rilasciato", h.client), format!("{} is using it: release it first", h.client))));
        }
        (e.info.clone(), e.kind, e.settings.display_name.clone().unwrap_or_else(|| e.info.description.clone()))
    };
    let (me, busid) = (s.clone(), info.busid.clone());
    let _ = tokio::task::spawn_blocking(move || me.disktest.free(&busid)).await;
    if !s.cfg.gather_facts {
        return Ok(Json(serde_json::json!({ "done": "mock" })));
    }
    let me = s.clone();
    let done = tokio::task::spawn_blocking(move || {
        let id = crate::storage::Ident::host(&info);
        if kind == DeviceKind::Storage {
            // Prima si scrivono i dati in sospeso: con file aperti ci si ferma.
            crate::storage::eject(&id, false)?;
        }
        // Non insieme ai comandi che condividono i dispositivi.
        let _turn = me.apply_turn.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        crate::restart::restart(&id)
    })
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    s.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);
    let by = by.unwrap_or_else(|| lanusb_core::tr!("operatore del server", "server operator").into());
    match done {
        Ok(d) => {
            tracing::info!("{name}: riavviato da {by}: {d}");
            Ok(Json(serde_json::json!({ "done": d })))
        }
        Err(e) => {
            tracing::warn!("{name}: riavvio chiesto da {by} non riuscito: {e}");
            Err(api_err(StatusCode::CONFLICT, e))
        }
    }
}

// ------------------------------------------------- porte seriali (0.4.4)

#[derive(serde::Deserialize, Default)]
struct SerialQuery {
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    since: u64,
    #[serde(default)]
    wait: u64,
}

#[derive(serde::Deserialize)]
struct SerialOpen {
    #[serde(flatten)]
    line: crate::serialmon::Line,
    /// Quale porta, se il dispositivo ne ha più d'una.
    #[serde(default)]
    port: String,
}

#[derive(serde::Deserialize)]
struct SerialSend {
    /// In base64.
    #[serde(default)]
    data: String,
    /// Riavvia la scheda (impulso su DTR).
    #[serde(default)]
    reset: bool,
}

impl Server {
    /// Il dispositivo, se ha una seriale che questo client può usare adesso.
    fn serial_target(&self, key: &str, who: &Option<axum::Extension<AuthClient>>, client: Option<&str>) -> Result<(lanusb_core::model::UsbDeviceInfo, String), ApiErr> {
        let by = requester(who, client).unwrap_or_else(|| lanusb_core::tr!("server", "server").into());
        let now = self.now();
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.into())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        if !e.has_serial() || e.settings.mode != Mode::AutoShare {
            return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("non è una porta seriale condivisa", "not a shared serial port")));
        }
        if requester(who, client).is_some_and(|c| !self.may_use(&e.settings, &c)) {
            return Err(api_err(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!("questo client non può usare il dispositivo", "this client cannot use the device").to_string())));
        }
        if !e.online {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è collegato al server", "the device is not plugged into the server")));
        }
        if let Some(h) = e.arbiter.snapshot(now).holder {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!(format!("lo sta usando {} in USB fisico", h.client), format!("{} is using it as physical USB", h.client))));
        }
        Ok((e.info.clone(), by))
    }
}

async fn serial_read(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<SerialQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (info, by) = s.serial_target(&key, &who, q.client.as_deref())?;
    let page = s.serial.page(&key, &by, q.since, Duration::from_secs(q.wait.min(30))).await;
    // L'elenco delle porte serve solo prima di aprire.
    let ports = if page.open {
        vec![page.path.clone()]
    } else if !s.cfg.gather_facts {
        vec!["demo".into()]
    } else {
        tokio::task::spawn_blocking(move || crate::serial::ports_here(info.vid.unwrap_or(0), info.pid.unwrap_or(0), &info.busid)).await.unwrap_or_default()
    };
    let mut v = serde_json::to_value(page).unwrap_or_default();
    v["ports"] = serde_json::json!(ports);
    Ok(Json(v))
}

async fn serial_open(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<SerialQuery>, Json(o): Json<SerialOpen>) -> Result<StatusCode, ApiErr> {
    let (info, by) = s.serial_target(&key, &who, q.client.as_deref())?;
    o.line.check().map_err(|e| api_err(StatusCode::BAD_REQUEST, e))?;
    tokio::task::spawn_blocking(move || {
        if !s.cfg.gather_facts {
            return s.serial.open(&key, &info.busid, "demo", &o.line, &by, || Ok(Box::new(crate::serialmon::Fake::new())));
        }
        let ports = crate::serial::ports_here(info.vid.unwrap_or(0), info.pid.unwrap_or(0), &info.busid);
        let path = match (o.port.as_str(), ports.as_slice()) {
            (_, []) => return Err(lanusb_core::tr!("il server non vede la porta seriale: manca il driver della scheda, o è appena stata collegata", "the server does not see the serial port: the board driver is missing, or it was just plugged in").into()),
            ("", [one]) => one.clone(),
            ("", many) => return Err(lanusb_core::tr!(format!("scegli la porta: {}", many.join(", ")), format!("choose the port: {}", many.join(", ")))),
            (want, many) if many.iter().any(|p| p == want) => want.into(),
            _ => return Err(lanusb_core::tr!("porta sconosciuta", "unknown port").into()),
        };
        tracing::info!("seriale {path} a {} baud per {by}", o.line.baud);
        s.serial.open(&key, &info.busid, &path, &o.line, &by, || crate::serialmon::system(&path, &o.line))
    })
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(|()| StatusCode::NO_CONTENT)
    .map_err(|e| api_err(StatusCode::CONFLICT, e))
}

async fn serial_send(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<SerialQuery>, Json(b): Json<SerialSend>) -> Result<StatusCode, ApiErr> {
    use base64::Engine;
    let (_, by) = s.serial_target(&key, &who, q.client.as_deref())?;
    let data = base64::engine::general_purpose::STANDARD.decode(&b.data).ok().filter(|d| d.len() <= crate::serialmon::MAX_SEND).ok_or_else(|| api_err(StatusCode::BAD_REQUEST, "data"))?;
    let r = if b.reset { s.serial.reset(&key, &by) } else { s.serial.send(&key, &by, data) };
    r.map(|()| StatusCode::NO_CONTENT).map_err(|e| api_err(StatusCode::CONFLICT, e))
}

async fn serial_close(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<SerialQuery>) -> Result<StatusCode, ApiErr> {
    s.serial_target(&key, &who, q.client.as_deref())?;
    let _ = tokio::task::spawn_blocking(move || s.serial.close(&key)).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn storage_info(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> ApiResult<crate::storage::StorageInfo> {
    let client = requester(&who, q.client.as_deref());
    let (info, read_only) = s.disk(&key, client.as_deref(), false)?;
    let me = s.clone();
    let volumes = tokio::task::spawn_blocking(move || me.disk_volumes(&key, &info)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(crate::storage::StorageInfo { volumes, read_only }))
}

#[derive(serde::Deserialize)]
struct DiskTest {
    /// MB da provare; niente = tutto lo spazio libero.
    #[serde(default)]
    mb: Option<u64>,
}

async fn disktest_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> ApiResult<crate::disktest::Status> {
    s.disk(&key, requester(&who, q.client.as_deref()).as_deref(), false)?;
    Ok(Json(s.disktest.status(&key)))
}

async fn disktest_start(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>, Json(b): Json<DiskTest>) -> ApiResult<crate::disktest::Status> {
    let (info, _) = s.disk(&key, requester(&who, q.client.as_deref()).as_deref(), true)?;
    let (mount, _) = s.disk_path(&key, &who, &q, true, Some(""), true).await?;
    // Il server avviato da una chiavetta: riempirla lo fermerebbe.
    let system = std::fs::canonicalize(&s.cfg.data_dir).is_ok_and(|d| std::fs::canonicalize(&mount).is_ok_and(|m| d.starts_with(m)));
    if system {
        return err(StatusCode::CONFLICT, lanusb_core::tr!("su questo disco c'è il server stesso: non si può provare da qui", "the server itself runs from this disk: it cannot be tested from here"));
    }
    let mut plan = crate::disktest::Plan { mount, mb: b.mb, full: b.mb.is_none(), fake: None };
    if !s.cfg.gather_facts {
        plan.mb = Some(b.mb.unwrap_or(192).min(192));
        plan.fake = std::env::var("LANUSB_MOCK_DISK").ok().and_then(|v| v.parse().ok());
    }
    let me = s.clone();
    let key2 = key.clone();
    let r = tokio::task::spawn_blocking(move || me.disktest.start(&key2, &info.busid, plan)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    tracing::info!("prova del disco {key}: {}", r.as_ref().map_or_else(Clone::clone, |x| format!("{} MB", x.total)));
    r.map(Json).map_err(|e| api_err(StatusCode::CONFLICT, e))
}

async fn disktest_stop(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> ApiResult<bool> {
    s.disk(&key, requester(&who, q.client.as_deref()).as_deref(), true)?;
    s.disktest.stop(&key);
    Ok(Json(true))
}

async fn storage_list(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> ApiResult<crate::storage::Listing> {
    let (_, p) = s.disk_path(&key, &who, &q, false, None, true).await?;
    let entries = tokio::task::spawn_blocking(move || crate::storage::list(&p)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let entries = entries.map_err(|e| api_err(StatusCode::BAD_REQUEST, e.to_string()))?;
    let path = crate::storage::clean_rel(&q.path).unwrap_or_default().join("/");
    Ok(Json(crate::storage::Listing { path, entries }))
}

async fn storage_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let p = match s.disk_path(&key, &who, &q, false, None, true).await {
        Ok((_, p)) => p,
        Err(e) => return e.into_response(),
    };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::transfer::serve_file(&p, &name, None, &headers, q.inline).await
}

/// Miniatura di una foto del disco (vedi [`crate::thumb`]).
async fn storage_thumb(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> axum::response::Response {
    match s.disk_path(&key, &who, &q, false, None, true).await {
        Ok((_, p)) => crate::thumb::serve(p, q.level).await,
        Err(e) => e.into_response(),
    }
}

/// Più file o cartelle del disco in un unico ZIP, creato mentre si scarica.
async fn storage_zip(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> axum::response::Response {
    let list: Vec<String> = q.paths.as_deref().unwrap_or(&q.path).lines().map(str::to_string).filter(|l| !l.trim().is_empty()).collect();
    let mut targets = Vec::new();
    for rel in list.iter().map(String::as_str).chain(list.is_empty().then_some("")) {
        match s.disk_path(&key, &who, &q, false, Some(rel), true).await {
            Ok(x) => targets.push(x),
            Err(e) => return e.into_response(),
        }
    }
    let name = match targets.as_slice() {
        [(root, p)] if p != root => format!("{}.zip", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into())),
        _ => format!("{}.zip", s.device_name(&key).unwrap_or_else(|| "disco".into())),
    };
    let r = tokio::task::spawn_blocking(move || {
        let mut entries = Vec::new();
        for (root, p) in &targets {
            // Ogni elemento entra con il suo nome (la cartella con quello che contiene).
            let base = p.parent().filter(|_| p != root).unwrap_or(root);
            crate::transfer::collect(base, p, &mut entries, 200_000)?;
        }
        Ok::<_, std::io::Error>(entries)
    })
    .await;
    match r {
        Ok(Ok(entries)) => {
            tracing::info!("ZIP di {} elementi dal disco {key}", entries.len());
            crate::transfer::zip_response(entries, &name)
        }
        Ok(Err(e)) => api_err(StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Quanto di un caricamento a blocchi è già arrivato (per riprenderlo).
async fn storage_part(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (_, path) = s.disk_path(&key, &who, &q, true, None, false).await?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let have = tokio::fs::metadata(path.with_file_name(format!("{name}.lanusb-part"))).await.map(|m| m.len()).unwrap_or(0);
    Ok(Json(serde_json::json!({ "have": have })))
}

async fn storage_put(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path(key): Path<String>,
    Query(q): Query<FilesQuery>,
    headers: axum::http::HeaderMap,
    body: axum::body::Body,
) -> ApiResult<crate::storage::Entry> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    let (_, path) = s.disk_path(&key, &who, &q, true, None, false).await?;
    if path.is_dir() {
        return err(StatusCode::CONFLICT, lanusb_core::tr!("esiste già una cartella con questo nome", "a folder with this name already exists"));
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // Spazio: si controlla subito, se la dimensione è nota.
    let len: Option<u64> = q.size.or_else(|| headers.get(axum::http::header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok())).map(|n| n.saturating_sub(q.offset.unwrap_or(0)));
    if let (Some(len), Some((_, free))) = (len, path.parent().and_then(crate::storage::space)) {
        if len > free {
            return err(StatusCode::INSUFFICIENT_STORAGE, lanusb_core::tr!(format!("spazio insufficiente sul disco: liberi {} MB", free >> 20), format!("not enough space on the disk: {} MB free", free >> 20)));
        }
    }
    let io = |e: std::io::Error| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    // Si scrive a parte e si rinomina alla fine: nessuno vede un file a metà.
    let part = path.with_file_name(format!("{name}.lanusb-part"));
    // A blocchi (dalla 0.3.9): il blocco va in coda a quello che c'è già,
    // che deve essere lungo esattamente `offset` (altrimenti si dice al
    // client da dove ripartire).
    let mut size = 0u64;
    let mut f = match q.offset {
        None | Some(0) => tokio::fs::File::create(&part).await.map_err(io)?,
        Some(off) => {
            let have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
            if have != off {
                return Err((StatusCode::CONFLICT, Json(ApiError { error: lanusb_core::tr!(format!("il caricamento va ripreso da {have} byte"), format!("the upload must resume from byte {have}")) })));
            }
            size = have;
            tokio::fs::OpenOptions::new().append(true).open(&part).await.map_err(io)?
        }
    };
    let mut stream = body.into_data_stream();
    while let Some(chunk) = stream.next().await {
        let r = match chunk {
            Ok(c) => {
                size += c.len() as u64;
                f.write_all(&c).await.map_err(|e| e.to_string())
            }
            Err(e) => Err(e.to_string()),
        };
        if let Err(e) = r {
            drop(f);
            let _ = tokio::fs::remove_file(&part).await;
            return err(StatusCode::BAD_REQUEST, e);
        }
    }
    if q.offset.is_some() && !q.done {
        // Blocco intermedio: il file resta a parte.
        f.flush().await.map_err(io)?;
        return Ok(Json(crate::storage::Entry { name, dir: false, size, modified: 0 }));
    }
    f.sync_all().await.map_err(io)?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let modified = q.mtime.filter(|t| *t <= now + 86_400).unwrap_or(now);
    if q.mtime.is_some() {
        // Se il disco non lo permette pazienza: il file c'è.
        let _ = f.into_std().await.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(modified));
    } else {
        drop(f);
    }
    let _ = tokio::fs::remove_file(&path).await;
    tokio::fs::rename(&part, &path).await.map_err(io)?;
    Ok(Json(crate::storage::Entry { name, dir: false, size, modified }))
}

async fn storage_delete(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<StatusCode, ApiErr> {
    let (root, p) = s.disk_path(&key, &who, &q, true, None, true).await?;
    if std::fs::canonicalize(&p).ok() == std::fs::canonicalize(&root).ok() {
        return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("non si può eliminare tutto il disco", "the whole disk cannot be deleted")));
    }
    let r = if p.is_dir() {
        if q.recursive {
            tokio::fs::remove_dir_all(&p).await
        } else {
            tokio::fs::remove_dir(&p).await.map_err(|e| {
                if p.read_dir().is_ok_and(|mut d| d.next().is_some()) {
                    std::io::Error::other(lanusb_core::tr!("la cartella non è vuota", "the folder is not empty"))
                } else {
                    e
                }
            })
        }
    } else {
        tokio::fs::remove_file(&p).await
    };
    r.map_err(|e| api_err(StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn storage_mkdir(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<StatusCode, ApiErr> {
    let (_, p) = s.disk_path(&key, &who, &q, true, None, false).await?;
    tokio::fs::create_dir(&p).await.map_err(|e| api_err(StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::CREATED)
}

async fn storage_rename(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<StatusCode, ApiErr> {
    let to = q.to.clone().ok_or_else(|| api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("nuovo nome mancante", "new name missing")))?;
    let (_, from) = s.disk_path(&key, &who, &q, true, None, true).await?;
    let (_, dest) = s.disk_path(&key, &who, &q, true, Some(&to), false).await?;
    if dest.exists() {
        return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("esiste già un elemento con questo nome", "an item with this name already exists")));
    }
    tokio::fs::rename(&from, &dest).await.map_err(|e| api_err(StatusCode::CONFLICT, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Rimozione sicura dal principale: dopo si può staccare il disco.
/// Divide `/api/v1/devices/K/dav/V/resto` in prefisso e `/resto`.
fn dav_split(path: &str) -> Option<(&str, &str)> {
    let i = path.find("/dav/")? + 5;
    let end = path[i..].find('/').map_or(path.len(), |j| i + j);
    Some((&path[..end], if end == path.len() { "/" } else { &path[end..] }))
}

/// AutoShare: il disco come cartella WebDAV, per collegarlo sulla
/// postazione come unità di rete. La postazione ci arriva dal proprio
/// LanUSB (`lanusb drive`), che aggiunge l'accesso: il volume si vede a
/// partire da `/`.
async fn storage_dav(
    State(s): State<Arc<Server>>,
    who: Option<axum::Extension<AuthClient>>,
    Path(params): Path<HashMap<String, String>>,
    Query(q): Query<HashMap<String, String>>,
    mut req: axum::extract::Request,
) -> axum::response::Response {
    if !s.settings.services.webdav {
        return api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("unità di rete spente nelle impostazioni del server", "network drives are off in the server settings")).into_response();
    }
    let key = params.get("key").cloned().unwrap_or_default();
    let vol: usize = match params.get("vol").and_then(|v| v.parse().ok()) {
        Some(v) => v,
        None => return api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("volume sconosciuto", "unknown volume")).into_response(),
    };
    let client = requester(&who, q.get("client").map(String::as_str));
    let (info, read_only) = match s.disk(&key, client.as_deref(), false) {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let (me, key2) = (s.clone(), key.clone());
    let vols = tokio::task::spawn_blocking(move || me.disk_volumes(&key2, &info)).await.unwrap_or_default();
    let Some(mount) = vols.get(vol).map(|v| v.mount.clone()) else {
        return api_err(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun volume leggibile sul disco", "no readable volume on the disk")).into_response();
    };
    // Il volume parte da `/`: così i percorsi delle risposte sono quelli
    // che vede la postazione.
    let Some(rest) = dav_split(req.uri().path()).map(|(_, r)| r.to_string()) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    *req.uri_mut() = match rest.parse() {
        Ok(u) => u,
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    if let Some(d) = req.headers().get("destination").and_then(|v| v.to_str().ok()) {
        let path = d.split_once("://").map_or(d, |(_, r)| r.find('/').map_or("/", |i| &r[i..]));
        let dest = dav_split(path).map_or(path, |(_, r)| r).to_string();
        if let Ok(v) = axum::http::HeaderValue::from_str(&dest) {
            req.headers_mut().insert("destination", v);
        }
    }
    let methods = if read_only { dav_server::DavMethodSet::WEBDAV_RO } else { dav_server::DavMethodSet::WEBDAV_RW };
    let dav = dav_server::DavHandler::builder()
        .filesystem(dav_server::localfs::LocalFs::new(&mount, true, false, cfg!(target_os = "macos")))
        .locksystem(dav_server::fakels::FakeLs::new())
        .methods(methods)
        .hide_symlinks(true)
        .build_handler();
    let write = !matches!(req.method().as_str(), "GET" | "HEAD" | "OPTIONS" | "PROPFIND" | "LOCK" | "UNLOCK");
    let resp = dav.handle(req).await;
    if write && resp.status().is_success() {
        s.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);
    }
    resp.map(axum::body::Body::new)
}

async fn storage_eject(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<FilesQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    let (info, _) = s.disk(&key, client.as_deref(), false)?;
    s.volumes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&key);
    let (me, busid) = (s.clone(), info.busid.clone());
    let _ = tokio::task::spawn_blocking(move || me.disktest.free(&busid)).await;
    if !s.cfg.gather_facts {
        return Ok(Json(serde_json::json!({ "done": "mock" })));
    }
    let done = tokio::task::spawn_blocking(move || crate::storage::eject(&crate::storage::Ident::host(&info), true))
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| api_err(StatusCode::CONFLICT, e))?;
    tracing::info!("rimozione sicura di {key} chiesta da {}: {done}", client.unwrap_or_default());
    Ok(Json(serde_json::json!({ "done": done })))
}

// ------------------------------------------------------------ webcam

#[derive(serde::Deserialize, Default)]
struct VideoQuery {
    #[serde(default)]
    client: Option<String>,
    /// Immagini al secondo massime per questa postazione (rete lenta).
    #[serde(default)]
    fps: Option<u32>,
    /// Codec che la postazione sa decodificare («hevc,h264»; vuoto = MJPEG).
    #[serde(default)]
    accept: Option<String>,
    /// Altezza massima utile (es. la webcam virtuale arriva a 2160).
    #[serde(default)]
    max_h: Option<u32>,
    /// Identifica questa visione per il riscontro.
    #[serde(default)]
    sid: Option<String>,
    /// adaptive=0: sempre il flusso originale.
    #[serde(default)]
    adaptive: Option<String>,
}

#[derive(serde::Deserialize)]
struct FeedbackBody {
    sid: String,
    #[serde(flatten)]
    feedback: crate::video::Feedback,
}

impl Server {
    /// Si aggancia al flusso della webcam `key` (AutoShare, postazione ammessa).
    fn watch_camera(&self, key: &str, client: Option<&str>) -> Result<crate::video::Viewer, (StatusCode, Json<ApiError>)> {
        let fail = |c: StatusCode, m: String| (c, Json(ApiError { error: m }));
        // Finestra di un programma (chi chiede l'ha controllato `watch_blocking`).
        if crate::cast::is_key(key) {
            let feed = self.cast.feed(key).map_err(|e| fail(StatusCode::NOT_FOUND, e))?;
            return self.video.watch(&format!("cam:{key}"), || Ok(crate::video::Source::External(feed))).map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e));
        }
        // Fotocamera di un telefono (pagina web).
        if crate::portal::Portal::is_live_key(key) {
            let feed = self.portal.video_feed(key).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("il telefono non sta mandando la fotocamera", "the phone is not sending its camera").into()))?;
            return self.video.watch(&format!("cam:{key}"), || Ok(crate::video::Source::External(feed))).map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e));
        }
        // Fotocamera: il mirino dal vivo (gphoto2) fa da webcam, nello stesso
        // flusso della finestra «Foto e scatto».
        let still = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.get(&DeviceKey(key.to_string())).is_some_and(|e| e.kind == DeviceKind::StillCamera);
        if still {
            let t = self.camera_target(key, client)?;
            return self.video.watch(&format!("ptp:{key}"), || Ok(crate::camera::live_source(&t))).map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e));
        }
        let (desc, busid, camera_id, video_mode) = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device").into()))?;
            if e.kind != DeviceKind::Webcam {
                return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è una webcam", e.info.description), format!("{} is not a webcam", e.info.description))));
            }
            if e.settings.mode != Mode::AutoShare {
                return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("la webcam non è condivisa dal server", "the webcam is not shared by the server").into()));
            }
            if !e.online {
                return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("la webcam non è collegata al server", "the webcam is not plugged into the server").into()));
            }
            if let Some(c) = client {
                if !self.may_use(&e.settings, c) {
                    return Err(fail(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questa webcam"), format!("client {c} is not allowed for this webcam"))).to_string()));
                }
            }
            (e.info.description.clone(), e.info.busid.clone(), e.settings.camera_id.clone(), e.settings.video_mode.clone())
        };
        let mock = !self.cfg.gather_facts;
        let hubs = self.video.clone();
        self.video
            .watch(&format!("cam:{key}"), || {
                // Luminosità, contrasto... scelti dalla finestra: la webcam li
                // dimentica quando si scollega.
                if !mock {
                    if let Some(node) = crate::video::camera_node(&busid, camera_id.as_deref()) {
                        crate::camctl::apply(&node, &self.cam_controls.get(key));
                    }
                }
                crate::video::camera_source(&desc, &busid, camera_id.as_deref(), mock, video_mode.as_deref()).map(|c| {
                    hubs.set_modes(&format!("cam:{key}"), c.modes, c.chosen);
                    c.source
                })
            })
            .map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e))
    }

    /// Si aggancia all'ingresso audio del dispositivo `key` (AutoShare,
    /// postazione ammessa).
    fn listen_audio(&self, key: &str, client: Option<&str>, format: lanusb_core::audio::AudioFormat) -> Result<crate::audio::Listener, (StatusCode, Json<ApiError>)> {
        let fail = |c: StatusCode, m: String| (c, Json(ApiError { error: m }));
        // Microfono di un telefono (pagina web).
        if crate::portal::Portal::is_live_key(key) {
            let (feed, rate) = self.portal.audio_feed(key).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("il telefono non sta mandando il microfono", "the phone is not sending its microphone").into()))?;
            return self.audio.listen(key, format, || Ok(crate::audio::Source::External { feed, rate })).map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e));
        }
        let (desc, busid, audio_id) = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device").into()))?;
            if !e.has_audio() {
                return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non ha un ingresso audio", e.info.description), format!("{} has no audio input", e.info.description))));
            }
            if e.settings.mode != Mode::AutoShare {
                return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è condiviso dal server (AutoShare)", "the device is not shared by the server (AutoShare)").into()));
            }
            if !e.online {
                return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("il dispositivo non è collegato al server", "the device is not plugged into the server").into()));
            }
            if let Some(c) = client {
                if !self.may_use(&e.settings, c) {
                    return Err(fail(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questo dispositivo"), format!("client {c} is not allowed for this device"))).to_string()));
                }
            }
            (e.info.description.clone(), e.info.busid.clone(), e.settings.audio_id.clone())
        };
        let mock = !self.cfg.gather_facts;
        self.audio.listen(key, format, || crate::audio::audio_source(&desc, &busid, audio_id.as_deref(), mock, &format)).map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, e))
    }

    /// Ingressi audio attivi e quante postazioni ascoltano.
    pub fn audio_listeners(&self) -> Vec<(String, usize)> {
        self.audio.listeners()
    }

    /// Codec scelto nelle impostazioni della webcam.
    fn video_codec_setting(&self, key: &str) -> Option<lanusb_core::abr::VideoCodec> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices.get(&DeviceKey(key.to_string())).and_then(|e| e.settings.video_codec.as_deref().and_then(lanusb_core::abr::VideoCodec::parse))
    }

    /// Flussi video attivi e quante postazioni guardano.
    pub fn video_viewers(&self) -> Vec<(String, usize)> {
        self.video.viewers()
    }
}

impl Server {
    /// Fotocamera in AutoShare, con i controlli d'accesso.
    fn camera_target(&self, key: &str, client: Option<&str>) -> Result<crate::camera::Target, (StatusCode, Json<ApiError>)> {
        let fail = |c: StatusCode, m: String| (c, Json(ApiError { error: m }));
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device").into()))?;
        if e.kind != DeviceKind::StillCamera {
            return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è una fotocamera", e.info.description), format!("{} is not a camera", e.info.description))));
        }
        if e.settings.mode != Mode::AutoShare {
            return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("la fotocamera non è condivisa in AutoShare", "the camera is not shared with AutoShare").into()));
        }
        if !e.online {
            return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("la fotocamera non è collegata al server", "the camera is not plugged into the server").into()));
        }
        if let Some(c) = client {
            if !self.may_use(&e.settings, c) {
                return Err(fail(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questa fotocamera"), format!("client {c} is not allowed for this camera"))).to_string()));
            }
        }
        // In USB fisico la fotocamera è sulla postazione, non sul server.
        if let Some(h) = e.arbiter.snapshot(self.now()).holder {
            return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!(format!("la fotocamera è in USB fisico su {}", h.client), format!("the camera is in physical USB on {}", h.client))));
        }
        Ok(crate::camera::target(&e.info.busid))
    }
}

#[derive(serde::Deserialize, Default)]
struct CameraQuery {
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    path: String,
}

/// Prima di usare la fotocamera con gphoto2 la visione dal vivo deve
/// lasciarla: si ferma se nessuno guarda, altrimenti si spiega.
async fn camera_free(s: &Arc<Server>, key: &str) -> Result<(), (StatusCode, Json<ApiError>)> {
    s.video.free(&format!("ptp:{key}")).await.map_err(|n| {
        (StatusCode::CONFLICT, Json(ApiError { error: lanusb_core::tr!(format!("visione dal vivo aperta su {n} postazioni: chiudila e riprova"), format!("live view open on {n} workstations: close it and try again")) }))
    })
}

#[derive(serde::Deserialize, Default)]
struct LiveQuery {
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    fps: Option<u32>,
    /// Una sola immagine (o l'errore spiegato), per controllare.
    #[serde(default, deserialize_with = "flag")]
    once: bool,
}

async fn camera_live(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<LiveQuery>) -> axum::response::Response {
    let t = match s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if !crate::camera::installed().await {
        return camera_fail(crate::camera::missing());
    }
    if s.tether.is_on(&key) {
        return camera_fail(lanusb_core::tr!("la fotocamera è in uso per lo scatto in studio", "the camera is in use for studio shooting").into());
    }
    let mut viewer = match s.video.watch(&format!("ptp:{key}"), || Ok(crate::camera::live_source(&t))) {
        Ok(v) => v,
        Err(e) => return camera_fail(e),
    };
    if !q.once {
        return mjpeg_response(viewer, q.fps);
    }
    match tokio::time::timeout(Duration::from_secs(18), viewer.next()).await {
        Ok(Some(f)) => ([(axum::http::header::CONTENT_TYPE, "image/jpeg")], f.data).into_response(),
        _ => camera_fail(viewer.error().unwrap_or_else(|| lanusb_core::tr!("la fotocamera non manda la visione dal vivo", "the camera sends no live view").into())),
    }
}

async fn camera_info(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>) -> ApiResult<crate::camera::CameraInfo> {
    let t = s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    if let Some(i) = s.tether.as_camera(&key) {
        return Ok(Json(i));
    }
    camera_free(&s, &key).await?;
    Ok(Json(crate::camera::info(&t).await))
}

/// Impostazioni di scatto (ISO, tempo, diaframma...).
async fn camera_settings(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>) -> axum::response::Response {
    let t = match s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = camera_free(&s, &key).await {
        return e.into_response();
    }
    match crate::camera::settings(&t).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => camera_fail(e),
    }
}

/// Cambia le impostazioni di scatto: `{"iso": "400", "shutterspeed": "1/250"}`.
async fn camera_set_settings(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>, Json(changes): Json<std::collections::BTreeMap<String, String>>) -> axum::response::Response {
    let t = match s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if let Some(bad) = changes.keys().find(|k| !crate::camera::SETTINGS.contains(&k.as_str())) {
        return (StatusCode::BAD_REQUEST, Json(ApiError { error: format!("{}: {bad}", lanusb_core::tr!("impostazione sconosciuta", "unknown setting")) })).into_response();
    }
    if let Err(e) = camera_free(&s, &key).await {
        return e.into_response();
    }
    match crate::camera::set_settings(&t, &changes).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => camera_fail(e),
    }
}

fn camera_fail(e: String) -> axum::response::Response {
    (StatusCode::SERVICE_UNAVAILABLE, Json(ApiError { error: e })).into_response()
}

fn attachment(name: &str) -> String {
    let safe: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || ".-_".contains(c) { c } else { '_' }).collect();
    format!("attachment; filename=\"{safe}\"")
}

async fn camera_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let t = match s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if let Some(p) = s.tether.here(&key, &q.path) {
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        return crate::transfer::serve_file(&p, &name, None, &headers, false).await;
    }
    if let Err(e) = camera_free(&s, &key).await {
        return e.into_response();
    }
    match crate::camera::file(&t, &q.path).await {
        Ok((body, name)) => ([(axum::http::header::CONTENT_TYPE, crate::camera::mime_for(&name).to_string()), (axum::http::header::CONTENT_DISPOSITION, attachment(&name))], body).into_response(),
        Err(e) => camera_fail(e),
    }
}

async fn camera_capture(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let t = match s.camera_target(&key, client.as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = camera_free(&s, &key).await {
        return e.into_response();
    }
    match crate::camera::capture(&t).await {
        Ok((bytes, name)) => {
            s.tether.push(&key, &name, &bytes);
            tracing::info!("fotocamera {key}: scatto per {} ({name}, {} byte)", client.as_deref().unwrap_or("?"), bytes.len());
            ([(axum::http::header::CONTENT_TYPE, crate::camera::mime_for(&name).to_string()), (axum::http::header::CONTENT_DISPOSITION, attachment(&name))], bytes).into_response()
        }
        Err(e) => camera_fail(e),
    }
}

#[derive(serde::Deserialize, Default)]
struct StudioQuery {
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    rev: u64,
    #[serde(default)]
    wait: u64,
    /// Sessione nuova, senza le foto di prima.
    #[serde(default, deserialize_with = "flag")]
    fresh: bool,
    /// Miniatura (1) o foto intera anche dai negativi digitali (2).
    thumb: Option<u8>,
}

/// Scatto in studio (dalla 0.4.4): comincia, segue, smette.
async fn studio_start(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<StudioQuery>) -> ApiResult<crate::tether::Page> {
    let client = requester(&who, q.client.as_deref());
    let t = s.camera_target(&key, client.as_deref())?;
    if !crate::camera::installed().await {
        return err(StatusCode::SERVICE_UNAVAILABLE, crate::camera::missing());
    }
    camera_free(&s, &key).await?;
    let was = s.tether.is_on(&key);
    let busid = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.get(&DeviceKey(key.clone())).map(|e| e.info.busid.clone()).unwrap_or_default();
    s.tether.start(&key, &busid, t, q.fresh).map_err(|e| api_err(StatusCode::CONFLICT, e))?;
    if !was {
        tracing::info!("fotocamera {key}: scatto in studio aperto da {}", client.as_deref().unwrap_or("?"));
    }
    Ok(Json(s.tether.page(&key, 0, Duration::ZERO).await))
}

async fn studio_page(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<StudioQuery>) -> ApiResult<crate::tether::Page> {
    s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    Ok(Json(s.tether.page(&key, q.rev, Duration::from_secs(q.wait.min(25))).await))
}

async fn studio_stop(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<StudioQuery>) -> ApiResult<bool> {
    s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    s.tether.stop(&key);
    Ok(Json(true))
}

async fn studio_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, name)): Path<(String, String)>, Query(q): Query<StudioQuery>, headers: axum::http::HeaderMap) -> Result<axum::response::Response, ApiErr> {
    s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    let p = s.tether.file(&key, &name).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("foto non trovata", "photo not found")))?;
    Ok(match q.thumb {
        Some(l) => crate::thumb::serve(p, l).await,
        None => crate::transfer::serve_file(&p, &name, None, &headers, true).await,
    })
}

/// Sceglie una foto, o toglie la scelta (`true`/`false`).
async fn studio_pick(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, name)): Path<(String, String)>, Query(q): Query<StudioQuery>, Json(on): Json<bool>) -> ApiResult<bool> {
    s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    Ok(Json(s.tether.pick(&key, &name, on)))
}

async fn studio_remove(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, name)): Path<(String, String)>, Query(q): Query<StudioQuery>) -> ApiResult<bool> {
    s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref())?;
    Ok(Json(s.tether.remove(&key, &name)))
}

async fn camera_preview(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<CameraQuery>) -> axum::response::Response {
    let t = match s.camera_target(&key, requester(&who, q.client.as_deref()).as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if let Err(e) = camera_free(&s, &key).await {
        return e.into_response();
    }
    match crate::camera::preview(&t).await {
        Ok(jpeg) => ([(axum::http::header::CONTENT_TYPE, "image/jpeg"), (axum::http::header::CACHE_CONTROL, "no-store")], jpeg).into_response(),
        Err(e) => camera_fail(e),
    }
}

/// La ricerca della videocamera lancia ffmpeg: fuori dal thread delle richieste.
async fn watch_blocking(s: &Arc<Server>, key: &str, who: &Option<axum::Extension<AuthClient>>, client: Option<String>) -> Result<crate::video::Viewer, (StatusCode, Json<ApiError>)> {
    // Le finestre dei programmi sono solo per i telefoni autorizzati.
    if crate::cast::is_key(key) && !who.as_ref().is_some_and(|w| s.portal.is_phone(&w.0.id)) {
        return Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("i programmi si guardano solo dai telefoni autorizzati", "programs can only be watched from authorised phones")));
    }
    let (s, key) = (s.clone(), key.to_string());
    tokio::task::spawn_blocking(move || s.watch_camera(&key, client.as_deref()))
        .await
        .unwrap_or_else(|e| Err((StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: lanusb_core::tr!(format!("errore interno: {e}"), format!("internal error: {e}")) }))))
}

async fn video_stream(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<VideoQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    // Dallo stesso PC (127.0.0.1 col nome del server): niente rete da
    // risparmiare, si manda l'originale senza ricodificare.
    let same_pc = addr.ip().is_loopback() && client.as_deref().is_none_or(|c| c.eq_ignore_ascii_case(&s.cfg.name));
    let viewer = match watch_blocking(&s, &key, &who, client.clone()).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    let adaptive = !matches!(q.adaptive.as_deref(), Some("0" | "false" | "no"));
    // La fotocamera (mirino dal vivo) resta com'è.
    let still = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.get(&DeviceKey(key.clone())).is_some_and(|e| e.kind == DeviceKind::StillCamera);
    if still || !adaptive || same_pc {
        return mjpeg_response(viewer, q.fps);
    }
    let (accept, accept_sw) = q.accept.as_deref().map(lanusb_core::abr::VideoCodec::parse_accept).unwrap_or_default();
    let opts = crate::video::SendOpts {
        accept,
        accept_sw,
        wanted: s.video_codec_setting(&key),
        max_height: q.max_h.filter(|h| *h > 0),
        max_fps: q.fps.filter(|f| *f > 0),
        sid: q.sid.map(|sid| format!("{}|{sid}", client.as_deref().unwrap_or(""))),
        adaptive,
        client: client.unwrap_or_else(|| "?".into()),
    };
    let rx = crate::video::adaptive_stream(s.video.clone(), format!("cam:{key}"), viewer, opts);
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (Ok::<_, std::convert::Infallible>(b), rx)) });
    (
        [
            (axum::http::header::CONTENT_TYPE, format!("multipart/x-mixed-replace; boundary={}", crate::video::BOUNDARY)),
            (axum::http::header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

#[derive(serde::Deserialize, Default)]
struct AudioQuery {
    #[serde(default)]
    client: Option<String>,
    #[serde(default)]
    rate: Option<u32>,
    #[serde(default)]
    channels: Option<u16>,
    #[serde(default)]
    bits: Option<u16>,
    /// «pcm»: solo i campioni, senza intestazione WAV.
    #[serde(default)]
    format: Option<String>,
}

/// L'ingresso audio come WAV senza fine (lo aprono OBS, VLC, ffmpeg e i
/// browser); con `format=pcm` solo i campioni (microfono virtuale).
async fn audio_stream(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<AudioQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let format = lanusb_core::audio::AudioFormat::from_query(q.rate, q.channels, q.bits);
    let listener = {
        let (s, key) = (s.clone(), key.clone());
        match tokio::task::spawn_blocking(move || s.listen_audio(&key, client.as_deref(), format)).await {
            Ok(Ok(l)) => l,
            Ok(Err(e)) => return e.into_response(),
            Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, Json(ApiError { error: lanusb_core::tr!(format!("errore interno: {e}"), format!("internal error: {e}")) })).into_response(),
        }
    };
    let raw = q.format.as_deref() == Some("pcm");
    let header = (!raw).then(|| bytes::Bytes::copy_from_slice(&format.wav_header()));
    let stream = futures_util::stream::unfold((listener, header), |(mut l, header)| async move {
        if let Some(h) = header {
            return Some((Ok::<_, std::convert::Infallible>(h), (l, None)));
        }
        l.next().await.map(|b| (Ok(b), (l, None)))
    });
    (
        [
            (axum::http::header::CONTENT_TYPE, if raw { format!("audio/L{};rate={};channels={}", format.bits, format.rate, format.channels) } else { "audio/wav".to_string() }),
            (axum::http::header::CACHE_CONTROL, "no-store".to_string()),
            (axum::http::HeaderName::from_static("x-lanusb-audio"), format!("rate={};channels={};bits={}", format.rate, format.channels, format.bits)),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

/// Ingresso scelto, ingressi del server e chi ascolta (per le impostazioni).
async fn audio_info(State(s): State<Arc<Server>>, Path(key): Path<String>) -> Json<serde_json::Value> {
    let listeners = s.audio.listeners().into_iter().find(|(k, _)| *k == key).map(|x| x.1).unwrap_or(0);
    let error = s.audio.error(&key);
    let (audio_id, pro) = {
        let g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices.get(&DeviceKey(key.clone())).map(|e| (e.settings.audio_id.clone(), lanusb_core::audio::is_pro_interface(&e.info))).unwrap_or_default()
    };
    let inputs = tokio::task::spawn_blocking(crate::audio::system_inputs).await.unwrap_or_default();
    Json(serde_json::json!({
        "audio_id": audio_id,
        "inputs": inputs,
        "listeners": listeners,
        "error": error,
        "pro_interface": pro,
        "format": lanusb_core::audio::AudioFormat::default(),
        "ffmpeg": crate::video::find_ffmpeg().is_some(),
    }))
}

/// Riscontro della postazione: quante immagini riesce a mostrare.
async fn video_feedback(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<VideoQuery>, Json(b): Json<FeedbackBody>) -> StatusCode {
    let client = requester(&who, q.client.as_deref());
    s.video.feedback(&format!("{}|{}", client.as_deref().unwrap_or(""), b.sid), b.feedback);
    StatusCode::NO_CONTENT
}

/// Modalità della webcam e codificatori del server (per le impostazioni).
async fn video_modes(State(s): State<Arc<Server>>, Path(key): Path<String>) -> Json<serde_json::Value> {
    let (modes, chosen) = s.video.modes(&format!("cam:{key}")).unwrap_or_default();
    Json(serde_json::json!({
        "modes": modes,
        "chosen": chosen,
        "encoders": s.video.encoders(),
        "ffmpeg": crate::video::find_ffmpeg().is_some(),
    }))
}

impl Server {
    /// Webcam del server per regolazioni e registrazioni: deve esserci, in
    /// AutoShare, collegata e ammessa per `client`. Restituisce nome, porta
    /// e videocamera scelta.
    fn webcam_target(&self, key: &str, client: Option<&str>) -> Result<(String, String, Option<String>), ApiErr> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        if !matches!(e.kind, DeviceKind::Webcam | DeviceKind::StillCamera) {
            return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è una webcam", e.info.description), format!("{} is not a webcam", e.info.description))));
        }
        if e.settings.mode != Mode::AutoShare || !e.online {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("la webcam non è condivisa dal server o non è collegata", "the webcam is not shared by the server or not plugged in")));
        }
        if let Some(c) = client {
            if !self.may_use(&e.settings, c) {
                return Err(api_err(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questa webcam"), format!("client {c} is not allowed for this webcam"))).to_string()));
            }
        }
        let name = e.settings.display_name.clone().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
        Ok((name, e.info.busid.clone(), e.settings.camera_id.clone()))
    }

    fn controls_view(&self, key: &str, client: Option<&str>) -> Result<serde_json::Value, ApiErr> {
        let (_, busid, camera_id) = self.webcam_target(key, client)?;
        let (modes, chosen) = self.video.modes(&format!("cam:{key}")).unwrap_or_default();
        let video_mode = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).devices.get(&DeviceKey(key.to_string())).and_then(|e| e.settings.video_mode.clone());
        let node = if self.cfg.gather_facts { crate::video::camera_node(&busid, camera_id.as_deref()) } else { None };
        let (controls, error) = match node.as_deref().map(crate::camctl::list) {
            Some(Ok(c)) => (c, None),
            Some(Err(e)) => (Vec::new(), Some(e)),
            None => (Vec::new(), None),
        };
        Ok(serde_json::json!({
            "supported": !controls.is_empty(),
            "controls": controls,
            "error": error,
            "modes": modes,
            "chosen": chosen,
            "video_mode": video_mode,
        }))
    }
}

/// Regolazioni della webcam (luminosità, contrasto...) e modalità.
async fn video_controls(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<VideoQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    match tokio::task::spawn_blocking(move || s.controls_view(&key, client.as_deref())).await {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct ControlBody {
    #[serde(default)]
    id: Option<u32>,
    #[serde(default)]
    value: Option<i32>,
    /// Tutte ai valori della webcam.
    #[serde(default)]
    reset: bool,
}

async fn video_set_control(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<VideoQuery>, Json(b): Json<ControlBody>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let r = tokio::task::spawn_blocking(move || -> Result<serde_json::Value, ApiErr> {
        let (name, busid, camera_id) = s.webcam_target(&key, client.as_deref())?;
        let node = crate::video::camera_node(&busid, camera_id.as_deref()).ok_or_else(|| api_err(StatusCode::CONFLICT, lanusb_core::tr!("la webcam non si trova sul server", "the webcam is not found on the server")))?;
        if b.reset {
            for c in crate::camctl::list(&node).map_err(|e| api_err(StatusCode::SERVICE_UNAVAILABLE, e))? {
                let _ = crate::camctl::set(&node, c.id, c.default);
            }
            s.cam_controls.clear(&key);
            tracing::info!("webcam {name}: regolazioni ai valori della webcam ({})", client.as_deref().unwrap_or("server"));
        } else if let (Some(id), Some(value)) = (b.id, b.value) {
            crate::camctl::set(&node, id, value).map_err(|e| api_err(StatusCode::BAD_REQUEST, e))?;
            s.cam_controls.put(&key, id, value);
        }
        s.controls_view(&key, client.as_deref())
    })
    .await;
    match r {
        Ok(Ok(v)) => Json(v).into_response(),
        Ok(Err(e)) => e.into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(serde::Deserialize)]
struct ModeBody {
    /// «1920x1080», «3840x2160@30», «max_fps» o vuoto (automatica).
    #[serde(default)]
    mode: Option<String>,
}

/// Modalità della webcam scelta dalla finestra «Guarda live»: si salva e la
/// cattura riparte (chi guarda si ricollega da solo).
async fn video_set_mode(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<VideoQuery>, Json(b): Json<ModeBody>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let (name, _, _) = match s.webcam_target(&key, client.as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    if s.recordings.list(&key, None).iter().any(|r| r.recording) {
        return api_err(StatusCode::CONFLICT, lanusb_core::tr!("c'è una registrazione in corso: fermala prima di cambiare modalità", "a recording is running: stop it before changing mode")).into_response();
    }
    let mode = b.mode.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    {
        let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let inner = &mut *g;
        let Some(e) = inner.devices.get_mut(&DeviceKey(key.clone())) else {
            return api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")).into_response();
        };
        let new = DeviceSettings { video_mode: mode.clone(), ..e.settings.clone() };
        if let Err(io) = inner.store.set(DeviceKey(key.clone()), new.clone()) {
            return api_err(StatusCode::INTERNAL_SERVER_ERROR, lanusb_core::tr!(format!("salvataggio non riuscito: {io}"), format!("saving failed: {io}"))).into_response();
        }
        e.settings = new;
    }
    tracing::info!("webcam {name}: modalità {} scelta da {}", mode.as_deref().unwrap_or("automatica"), client.as_deref().unwrap_or("server"));
    s.video.restart(&format!("cam:{key}"));
    StatusCode::NO_CONTENT.into_response()
}

#[derive(serde::Deserialize, Default)]
struct RecQuery {
    #[serde(default)]
    client: Option<String>,
    /// Time-lapse: un'immagine ogni tot secondi.
    #[serde(default)]
    every: Option<f32>,
    /// Si ferma da sola dopo tanti minuti.
    #[serde(default)]
    minutes: Option<u32>,
    /// Solo quando qualcosa si muove: sensibilità da 1 a 3.
    #[serde(default)]
    motion: Option<u8>,
}

async fn recordings_list(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<RecQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let dir = s.recordings.dir().to_path_buf();
    let free = tokio::task::spawn_blocking(move || crate::storage::space(&dir).or_else(|| dir.parent().and_then(crate::storage::space))).await.ok().flatten();
    Json(serde_json::json!({ "recordings": s.recordings.list(&key, client.as_deref()), "free": free.map(|f| f.1), "max_days": crate::record::MAX_AGE_DAYS, "max_used": crate::record::MAX_USED_PERCENT })).into_response()
}

async fn recording_start(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<RecQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let (name, _, _) = match s.webcam_target(&key, client.as_deref()) {
        Ok(t) => t,
        Err(e) => return e.into_response(),
    };
    let Some(exe) = crate::video::find_ffmpeg() else {
        return api_err(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("ffmpeg manca sul server", "ffmpeg is missing on the server")).into_response();
    };
    let viewer = match watch_blocking(&s, &key, &who, client.clone()).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    // Un avviso al minuto basta, anche se il movimento va e viene.
    let (s2, k2, n2, c2, last) = (s.clone(), key.clone(), name.clone(), client.clone().unwrap_or_default(), Mutex::new(None::<std::time::Instant>));
    let on_move = move || {
        let mut l = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if l.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
            *l = Some(std::time::Instant::now());
            s2.events.push(&k2, &n2, crate::events::EventKind::Motion { client: c2.clone() });
        }
    };
    match s.recordings.start((&key, &name, client.as_deref().unwrap_or("")), viewer, &exe, crate::record::Plan::new(q.every, q.minutes).with_motion(q.motion), on_move) {
        Ok(v) => Json(v).into_response(),
        Err(e) => api_err(StatusCode::CONFLICT, e).into_response(),
    }
}

async fn recording_stop(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, id)): Path<(String, String)>, Query(q): Query<RecQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    match s.recordings.stop(&key, &id, client.as_deref()).await {
        Some(v) => Json(v).into_response(),
        None => api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("registrazione sconosciuta", "unknown recording")).into_response(),
    }
}

async fn recording_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, id)): Path<(String, String)>, Query(q): Query<RecQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    match s.recordings.file(&key, &id, client.as_deref()) {
        Some((path, name)) => crate::transfer::serve_file(&path, &name, Some("video/x-matroska"), &headers, false).await,
        None => api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("registrazione sconosciuta o ancora in corso", "unknown recording or still running")).into_response(),
    }
}

async fn recording_delete(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, id)): Path<(String, String)>, Query(q): Query<RecQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    if s.recordings.delete(&key, &id, client.as_deref()).await {
        StatusCode::NO_CONTENT.into_response()
    } else {
        api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("registrazione sconosciuta", "unknown recording")).into_response()
    }
}

/// Le immagini di chi guarda, come flusso MJPEG (anche nel browser).
fn mjpeg_response(viewer: crate::video::Viewer, fps: Option<u32>) -> axum::response::Response {
    let min_gap = fps.filter(|f| *f > 0).map(|f| Duration::from_millis(1000 / f.min(120) as u64));
    let stream = futures_util::stream::unfold((viewer, None::<std::time::Instant>), move |(mut v, mut last)| async move {
        loop {
            let frame = v.next().await?;
            if let (Some(gap), Some(t)) = (min_gap, last) {
                if t.elapsed() < gap {
                    continue;
                }
            }
            last = Some(std::time::Instant::now());
            return Some((Ok::<_, std::convert::Infallible>(crate::video::multipart_part(&frame.data)), (v, last)));
        }
    });
    (
        [
            (axum::http::header::CONTENT_TYPE, format!("multipart/x-mixed-replace; boundary={}", crate::video::BOUNDARY)),
            (axum::http::header::CACHE_CONTROL, "no-store".to_string()),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response()
}

async fn video_snapshot(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<VideoQuery>) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    let mut viewer = match watch_blocking(&s, &key, &who, client.clone()).await {
        Ok(v) => v,
        Err(e) => return e.into_response(),
    };
    match tokio::time::timeout(Duration::from_secs(18), viewer.next()).await {
        Ok(Some(f)) => ([(axum::http::header::CONTENT_TYPE, "image/jpeg")], f.data).into_response(),
        _ => {
            let msg = viewer.error().unwrap_or_else(|| lanusb_core::tr!("nessuna immagine dalla webcam", "no image from the webcam").into());
            (StatusCode::SERVICE_UNAVAILABLE, Json(ApiError { error: msg })).into_response()
        }
    }
}

// ------------------------------------------- identità e approvazione

/// Percorsi aperti a tutti: servono per presentarsi.
const PUBLIC_PATHS: [&str; 5] = ["/api/v1/hello", "/api/v1/pair", "/api/v1/auth", "/api/v1/m/pair", "/api/v1/m/me"];

/// Richiesta fatta da un browser. Da 127.0.0.1 si fidano solo i programmi di
/// LanUSB (finestra, agente, comandi), che non mandano queste intestazioni:
/// una pagina web aperta sul server (CSRF, DNS rebinding) deve abbinarsi
/// come ogni altra postazione.
fn from_browser(h: &axum::http::HeaderMap) -> bool {
    h.contains_key(axum::http::header::ORIGIN) || h.contains_key("sec-fetch-mode") || h.contains_key("sec-fetch-site")
}

async fn require_auth(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    mut req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path();
    // Un tunnel o un proxy su questo PC fa sembrare vicino chi è lontano: da
    // lì niente fiducia, e la pagina dei clienti ha la sua porta.
    let relayed = addr.ip().is_loopback() && crate::portal::guests::forwarded(req.headers());
    if relayed && (crate::portal::guests::public_path(path) || crate::portal::tablets::public_path(path)) {
        return (StatusCode::FORBIDDEN, Json(ApiError { error: format!("http://127.0.0.1:{}", crate::portal::guests::OUTSIDE_PORT) })).into_response();
    }
    if PUBLIC_PATHS.contains(&path) || crate::portal::guests::public_path(path) || crate::portal::tablets::public_path(path) || (s.cfg.trust_loopback && addr.ip().is_loopback() && !relayed && !from_browser(req.headers())) {
        return next.run(req).await;
    }
    // Telefono o tablet della pagina web: solo i suoi percorsi.
    if s.settings.services.portal && crate::portal::cookie(req.headers()).is_some() && !req.headers().contains_key(axum::http::header::AUTHORIZATION) {
        let Some(who) = s.portal.check(req.headers(), addr.ip()) else {
            return (StatusCode::UNAUTHORIZED, Json(ApiError { error: lanusb_core::tr!("questo telefono non è (più) autorizzato dal server", "this phone is not (or no longer) authorised by the server").into() })).into_response();
        };
        if !crate::portal::phone_path(path) {
            return (StatusCode::FORBIDDEN, Json(ApiError { error: lanusb_core::tr!("non disponibile dalla pagina per telefoni", "not available from the phone page").into() })).into_response();
        }
        // Contro le pagine di altri siti: le modifiche portano un'intestazione
        // che un altro sito non può aggiungere senza permesso.
        let ws = req.headers().contains_key(axum::http::header::UPGRADE);
        if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD && !ws && !req.headers().contains_key("x-lanusb") {
            return (StatusCode::FORBIDDEN, Json(ApiError { error: "x-lanusb".into() })).into_response();
        }
        req.extensions_mut().insert(who);
        return next.run(req).await;
    }
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    match token.and_then(|t| s.check_token(&t, addr.ip())) {
        Some(who) => {
            s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).client_ips.insert(who.name.clone(), addr.ip());
            req.extensions_mut().insert(who);
            next.run(req).await
        }
        None => (StatusCode::UNAUTHORIZED, Json(ApiError { error: lanusb_core::tr!("client non riconosciuto: serve l'abbinamento approvato dal server", "client not recognised: a pairing approved by the server is needed").into() })).into_response(),
    }
}

/// Scanner offerto con eSCL (vedi [`crate::escl`]).
pub(crate) struct EsclDevice {
    pub key: String,
    pub name: String,
    pub feeder: bool,
}

impl Server {
    pub fn name(&self) -> String {
        self.cfg.name.clone()
    }

    pub fn portal(&self) -> &Arc<crate::portal::Portal> {
        &self.portal
    }

    pub fn guests(&self) -> &crate::portal::guests::Guests {
        &self.guests
    }

    pub fn hotspot(&self) -> &crate::portal::hotspot::Hotspot {
        &self.hotspot
    }

    pub fn portal_enabled(&self) -> bool {
        self.settings.services.portal
    }

    pub fn portal_http_port(&self) -> u16 {
        self.settings.ports.control
    }

    pub fn portal_https_port(&self) -> u16 {
        self.settings.ports.portal
    }

    /// Tutti i dispositivi condivisi, con chi li sta usando: solo da vedere.
    pub fn portal_status(&self, client: Option<&str>) -> Vec<serde_json::Value> {
        let now = self.now();
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut v: Vec<DeviceView> = g.devices.iter().filter(|(_, e)| e.settings.mode != Mode::Disabled && client.is_none_or(|c| e.settings.is_allowed(c))).map(|(k, e)| self.device_view(k, e, now)).collect();
        v.sort_by_key(|d| (d.group.is_none(), d.group.clone(), d.name.to_lowercase()));
        v.into_iter()
            .map(|d| {
                serde_json::json!({ "name": d.name, "kind": d.kind, "online": d.online, "group": d.group, "note": d.note, "queue": d.state.queue.len(),
                    "holder": d.state.holder.map(|h| h.client), "closed": d.closed.then(|| d.hours.map(|h| h.text())).flatten() })
            })
            .collect()
    }

    /// Webcam e microfoni che un telefono può guardare e ascoltare: quelli
    /// condivisi dal server (ammessi per `client`) e quelli degli altri telefoni.
    pub fn portal_sources(&self, client: Option<&str>) -> serde_json::Value {
        let mut video = Vec::new();
        let mut audio = Vec::new();
        {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            for (k, e) in g.devices.iter() {
                if !e.online || e.settings.mode != Mode::AutoShare || client.is_some_and(|c| !self.may_use(&e.settings, c)) {
                    continue;
                }
                let name = e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
                let sv = services(e);
                if sv.iter().any(|x| x == "video") {
                    video.push(serde_json::json!({ "key": k.0, "name": name }));
                }
                if sv.iter().any(|x| x == "audio") {
                    audio.push(serde_json::json!({ "key": k.0, "name": name }));
                }
            }
        }
        for d in self.portal.device_views() {
            let item = serde_json::json!({ "key": d.key.0, "name": d.name, "phone": true });
            if d.kind == DeviceKind::Webcam {
                video.push(item);
            } else {
                audio.push(item);
            }
        }
        serde_json::json!({ "video": video, "audio": audio, "windows": self.cast.sources(), "server": self.cfg.name })
    }

    fn escl_entries(&self) -> Vec<EsclDevice> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.devices
            .iter()
            .filter(|_| self.settings.services.escl)
            .filter(|(_, e)| e.online && e.settings.escl && e.settings.mode == Mode::AutoShare && e.can_scan())
            .map(|(k, e)| {
                let name = e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone());
                let low = name.to_lowercase();
                // Alimentatore: multifunzione con fax o scanner documentali.
                let feeder = e.functions().contains(&lanusb_core::model::Function::Fax) || ["adf", "feeder", "scansnap", "fi-", "ds-", "ads-", "imageformula", "mfc-"].iter().any(|w| low.contains(w));
                EsclDevice { key: k.0.clone(), name, feeder }
            })
            .collect()
    }

    pub(crate) fn escl_device(&self, id: &str) -> Option<EsclDevice> {
        self.escl_entries().into_iter().find(|d| crate::escl::escl_id(&d.key) == id)
    }

    pub(crate) fn escl_announce(&self) -> Vec<crate::escl::Announce> {
        self.escl_entries().into_iter().map(|d| crate::escl::Announce { id: crate::escl::escl_id(&d.key), name: d.name, key: d.key, feeder: d.feeder }).collect()
    }

    pub(crate) fn escl_submit(&self, key: &str, client: &str, settings: lanusb_core::autoshare::scan::ScanSettings) -> Result<JobId, String> {
        let (dev, prio) = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let k = DeviceKey(key.to_string());
            let e = g.devices.get(&k).ok_or_else(|| lanusb_core::tr!("dispositivo sconosciuto", "unknown device").to_string())?;
            (Self::job_device(&k, e), e.settings.priority_of(client))
        };
        self.jobs.scan(&dev, client, prio, settings, self.now()).map(|v| v.id).map_err(|e| e.to_string())
    }

    /// Capacità vere dello scanner, per dichiararle in rete (bloccante la
    /// prima volta).
    pub(crate) fn escl_caps(&self, key: &str) -> lanusb_core::autoshare::scan::ScanCaps {
        let dev = {
            let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let k = DeviceKey(key.to_string());
            g.devices.get(&k).map(|e| Self::job_device(&k, e))
        };
        dev.map(|d| self.jobs.scan_caps(&d)).unwrap_or_default()
    }

    pub(crate) fn escl_job(&self, id: JobId) -> Option<JobView> {
        self.jobs.get(id)
    }

    pub(crate) fn escl_confirm(&self, id: JobId, client: &str) -> bool {
        self.jobs.confirm(id, Some(client)).is_ok()
    }

    pub(crate) fn escl_cancel(&self, id: JobId, client: &str) {
        let _ = self.jobs.cancel(id, Some(client), self.now());
    }

    /// La pagina `n` (da 0) di una scansione.
    pub(crate) fn escl_result(&self, id: JobId, client: &str, n: usize) -> Option<(PathBuf, &'static str)> {
        self.jobs.results(id, Some(client)).ok()?.into_iter().nth(n).filter(|(p, _)| p.is_file())
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    fn check_token(&self, token: &str, ip: IpAddr) -> Option<AuthClient> {
        let now = std::time::Instant::now();
        let mut a = self.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let a = &mut *a;
        let t = a.tokens.get_mut(token)?;
        if t.expires < now || t.ip != ip {
            a.tokens.remove(token);
            return None;
        }
        // Approvazione tolta nel frattempo: l'accesso finisce subito.
        let Some(rec) = a.registry.get(&t.client_id).filter(|r| r.status == ClientStatus::Approved).cloned() else {
            a.tokens.remove(token);
            return None;
        };
        t.expires = now + TOKEN_TTL;
        a.registry.touch(&rec.id, &ip.to_string(), &lanusb_core::time::now_rfc3339());
        Some(AuthClient { id: rec.id, name: rec.name })
    }

    fn hello(&self, nonce: &str) -> Hello {
        let challenge = identity::random_nonce();
        let now = std::time::Instant::now();
        {
            let mut a = self.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            a.challenges.retain(|_, t| now.duration_since(*t) < CHALLENGE_TTL);
            // Pieno (qualcuno chiede /hello di continuo): via la sfida più vecchia, non tutte,
            // così gli abbinamenti in corso non falliscono.
            if a.challenges.len() >= 10_000 {
                if let Some(old) = a.challenges.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone()) {
                    a.challenges.remove(&old);
                }
            }
            a.challenges.insert(challenge.clone(), now);
        }
        let id = self.identity.id();
        Hello {
            signature: self.identity.sign(&identity::hello_message(&id, nonce, &challenge)),
            id,
            name: self.cfg.name.clone(),
            public_key: self.identity.public_hex(),
            version: env!("CARGO_PKG_VERSION").into(),
            challenge,
        }
    }

    /// Risposta alla ricerca in rete.
    pub fn discovery_reply(&self, nonce: &str, port: u16) -> DiscoveryReply {
        let id = self.identity.id();
        DiscoveryReply {
            signature: self.identity.sign(&identity::discover_message(&id, nonce, &self.cfg.name, port)),
            id,
            name: self.cfg.name.clone(),
            public_key: self.identity.public_hex(),
            port,
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    /// Postazioni conosciute (per l'agente e la riga di comando del principale).
    pub fn clients(&self) -> Vec<ClientRecord> {
        self.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner).registry.list()
    }

    /// Approva una postazione (identificativo, inizio o nome); restituisce
    /// quelle sostituite perché con lo stesso nome.
    pub fn approve_client(&self, q: &str) -> Option<Vec<ClientRecord>> {
        let mut a = self.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let id = a.registry.find(q)?.id.clone();
        let removed = a.registry.approve(&id).unwrap_or_default();
        for r in &removed {
            Self::revoke_tokens(&mut a, &r.id);
        }
        if let Some(c) = a.registry.get(&id) {
            tracing::info!("client «{}» ({}) approvato", c.name, c.id);
        }
        Some(removed)
    }

    /// Rifiuta: gli accessi in corso finiscono subito.
    pub fn reject_client(&self, q: &str) -> bool {
        let mut a = self.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(id) = a.registry.find(q).map(|c| c.id.clone()) else { return false };
        a.registry.reject(&id);
        Self::revoke_tokens(&mut a, &id);
        tracing::info!("client {id} rifiutato");
        true
    }

    fn revoke_tokens(a: &mut AuthState, id: &str) {
        a.tokens.retain(|_, t| t.client_id != id);
    }
}

#[derive(serde::Deserialize)]
struct HelloQuery {
    nonce: String,
}

async fn hello(State(s): State<Arc<Server>>, Query(q): Query<HelloQuery>) -> ApiResult<Hello> {
    if q.nonce.is_empty() || q.nonce.len() > 128 {
        return err(StatusCode::BAD_REQUEST, lanusb_core::tr!("sfida non valida", "invalid challenge"));
    }
    Ok(Json(s.hello(&q.nonce)))
}

async fn pair(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Json(r): Json<PairRequest>) -> ApiResult<PairResponse> {
    let now = lanusb_core::time::now_rfc3339();
    let out = s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner).registry.pair(&s.identity, &r.client_id, &r.public_key, &r.name, &r.signature, &addr.ip().to_string(), &now);
    match out {
        Ok(PairOutcome::New(c)) => {
            tracing::info!("nuovo client «{}» ({}, {}) chiede di collegarsi · codice {}", c.name, c.id, c.last_ip, c.code);
            Ok(Json(PairResponse { status: c.status, code: c.code, name: c.name }))
        }
        Ok(PairOutcome::Known(c)) => Ok(Json(PairResponse { status: c.status, code: c.code, name: c.name })),
        Err(e) => err(StatusCode::BAD_REQUEST, e.to_string()),
    }
}

async fn auth(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Json(r): Json<AuthRequest>) -> ApiResult<AuthResponse> {
    let now = std::time::Instant::now();
    let mut a = s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // La sfida vale una volta sola.
    match a.challenges.remove(&r.challenge) {
        Some(t) if now.duration_since(t) < CHALLENGE_TTL => {}
        _ => return err(StatusCode::UNAUTHORIZED, lanusb_core::tr!("sfida scaduta: riprovare", "challenge expired: try again")),
    }
    let Some(rec) = a.registry.get(&r.client_id).cloned() else {
        return err(StatusCode::UNAUTHORIZED, lanusb_core::tr!("client sconosciuto: va prima abbinato al server", "unknown client: it must first be paired with the server"));
    };
    let ok = identity::public_from_hex(&rec.public_key).is_some_and(|pk| identity::verify(&pk, &identity::auth_message(&s.identity.id(), &rec.id, &r.challenge), &r.signature));
    if !ok {
        tracing::warn!("firma non valida per il client {} da {}", rec.id, addr.ip());
        return err(StatusCode::UNAUTHORIZED, lanusb_core::tr!("firma non valida", "invalid signature"));
    }
    match rec.status {
        ClientStatus::Approved => {
            let token = format!("{}{}", identity::random_nonce(), identity::random_nonce());
            a.tokens.retain(|_, t| t.expires > now);
            a.tokens.insert(token.clone(), TokenInfo { client_id: rec.id.clone(), ip: addr.ip(), expires: now + TOKEN_TTL });
            a.registry.touch(&rec.id, &addr.ip().to_string(), &lanusb_core::time::now_rfc3339());
            Ok(Json(AuthResponse { token, expires_in_secs: TOKEN_TTL.as_secs(), name: rec.name }))
        }
        ClientStatus::Pending => err(StatusCode::FORBIDDEN, lanusb_core::tr!(format!("in attesa di approvazione sul server (codice {})", rec.code), format!("waiting for approval on the server (code {})", rec.code))),
        ClientStatus::Rejected => err(StatusCode::FORBIDDEN, lanusb_core::tr!("questo client è stato rifiutato dal server", "this client was refused by the server")),
    }
}

/// Nomi dei client approvati, per le regole di un dispositivo.
async fn client_names(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> ApiResult<Vec<String>> {
    may_manage(&s, &addr, &who)?;
    Ok(Json(s.clients().into_iter().filter(|c| c.status == lanusb_core::identity::ClientStatus::Approved).map(|c| c.name).collect()))
}

// ------------------------------------------------------------ pacchetto dei log

#[derive(serde::Deserialize)]
struct LogStart {
    #[serde(default)]
    client: String,
    /// Chi lo chiede manda anche i log della sua finestra.
    #[serde(default)]
    uploads: bool,
    #[serde(default)]
    send: bool,
}

// ------------------------------------------------- invia a un PC (0.4.4)

#[derive(serde::Deserialize, Default)]
struct PostQuery {
    client: Option<String>,
    #[serde(default)]
    wait: u64,
    #[serde(default)]
    offset: u64,
    /// Schede di rete di chi chiede, per poterlo accendere a distanza.
    macs: Option<String>,
}

fn sender(who: &Option<axum::Extension<AuthClient>>, declared: Option<&str>) -> Result<String, ApiErr> {
    requester(who, declared).ok_or_else(|| api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome client mancante", "client name missing")))
}

/// Appunti condivisi: dove collegarsi e chi li ha accesi.
async fn clip_info(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "port": s.tunnel_port(), "online": s.clip.online() }))
}

/// Posta di chi chiede, e a chi può scrivere.
async fn post_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<PostQuery>) -> ApiResult<serde_json::Value> {
    let me = sender(&who, q.client.as_deref())?;
    if let Some(m) = &q.macs {
        s.macs.learn(&me, &m.split(',').map(str::to_string).collect::<Vec<_>>());
    }
    let mail = s.post.get(&me, Duration::from_secs(q.wait.min(30))).await;
    let here = crate::client::default_client_name();
    let mut names: Vec<String> = s.clients().into_iter().filter(|c| c.status == lanusb_core::identity::ClientStatus::Approved).map(|c| c.name).collect();
    if !names.iter().any(|n| n.eq_ignore_ascii_case(&here)) {
        names.insert(0, here.clone());
    }
    let people: Vec<serde_json::Value> = names
        .into_iter()
        .filter(|n| !n.eq_ignore_ascii_case(&me))
        .map(|n| serde_json::json!({ "online": s.post.is_online(&n), "server": n.eq_ignore_ascii_case(&here), "wake": !s.macs.get(&n).is_empty(), "name": n }))
        // Telefoni autorizzati: lo trovano nella loro pagina.
        .chain(s.portal.mail_names().into_iter().map(|n| serde_json::json!({ "online": s.post.is_online(&n), "phone": true, "name": n })))
        .collect();
    Ok(Json(serde_json::json!({ "inbox": mail.inbox, "sent": mail.sent, "people": people })))
}

async fn post_new(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(n): Json<crate::post::NewParcel>) -> ApiResult<crate::post::Parcel> {
    let me = sender(&who, Some(&n.client))?;
    s.post.create(&me, n).map(Json).map_err(|e| api_err(StatusCode::BAD_REQUEST, e))
}

async fn post_put(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<PostQuery>, body: axum::body::Bytes) -> axum::response::Response {
    let me = match sender(&who, q.client.as_deref()) {
        Ok(m) => m,
        Err(e) => return e.into_response(),
    };
    let s2 = s.clone();
    match tokio::task::spawn_blocking(move || s2.post.put(&id, &me, q.offset, &body)).await {
        Ok(Ok(size)) => Json(serde_json::json!({ "size": size })).into_response(),
        Ok(Err(Ok(size))) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": "offset", "size": size }))).into_response(),
        Ok(Err(Err(e))) => api_err(StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn post_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<PostQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let file = sender(&who, q.client.as_deref()).ok().and_then(|me| s.post.open(&id, &me));
    match file {
        Some((path, name)) => crate::transfer::serve_file(&path, &name, None, &headers, true).await,
        None => api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("consegna non trovata", "delivery not found")).into_response(),
    }
}

async fn post_done(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<PostQuery>) -> ApiResult<serde_json::Value> {
    let me = sender(&who, q.client.as_deref())?;
    Ok(Json(serde_json::json!({ "ok": s.post.received(&id, &me) })))
}

async fn post_cancel(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<PostQuery>) -> ApiResult<serde_json::Value> {
    let me = sender(&who, q.client.as_deref())?;
    if s.post.cancel(&id, &me) {
        Ok(Json(serde_json::json!({ "ok": true })))
    } else {
        err(StatusCode::NOT_FOUND, lanusb_core::tr!("consegna non trovata", "delivery not found"))
    }
}

// ------------------------------------------------- accensione e prova della rete

#[derive(serde::Deserialize)]
struct UsageQuery {
    #[serde(default)]
    days: Option<u32>,
}

/// Statistiche d'uso degli ultimi giorni (di serie 30).
async fn usage_rows(State(s): State<Arc<Server>>, Query(q): Query<UsageQuery>) -> Json<serde_json::Value> {
    let today = crate::usage::today();
    let from = crate::usage::days_before(&today, q.days.unwrap_or(30).clamp(1, 400) - 1);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let rows = s.events.usage.rows(&from, &today, now);
    Json(serde_json::json!({ "from": from, "to": today, "rows": rows }))
}

/// Schede di rete del server: i client le ricordano per accenderlo.
async fn wake_info() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "macs": tokio::task::spawn_blocking(crate::lan::macs).await.unwrap_or_default() }))
}

#[derive(serde::Deserialize)]
struct WakeReq {
    name: String,
}

/// Accende un PC abbinato (che deve averlo acceso nel BIOS).
async fn wake_pc(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<WakeReq>) -> ApiResult<serde_json::Value> {
    let macs = s.macs.get(&r.name);
    tracing::info!("accensione a distanza di {} chiesta da {}", r.name, requester(&who, None).unwrap_or_else(|| "questo PC".into()));
    match tokio::task::spawn_blocking(move || crate::lan::wake(&macs)).await {
        Ok(Ok(n)) => Ok(Json(serde_json::json!({ "sent": n }))),
        Ok(Err(e)) => err(StatusCode::CONFLICT, e.to_string()),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

/// Dati a perdere per misurare la rete, al massimo per 20 secondi.
async fn probe_down() -> axum::response::Response {
    let end = std::time::Instant::now() + Duration::from_secs(20);
    let s = futures_util::stream::unfold(crate::lan::Noise::default(), move |mut n| async move { (std::time::Instant::now() < end).then(|| (Ok::<_, std::io::Error>(n.chunk(256 << 10)), n)) });
    // Già «compresso»: nessuno strato lo ricomprime.
    ([(axum::http::header::CONTENT_TYPE, "image/jpeg"), (axum::http::header::CACHE_CONTROL, "no-store, no-transform")], axum::body::Body::from_stream(s)).into_response()
}

async fn probe_up(body: axum::body::Body) -> StatusCode {
    use futures_util::StreamExt;
    let mut s = body.into_data_stream();
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while let Some(Ok(_)) = s.next().await {
        if std::time::Instant::now() > end {
            break;
        }
    }
    StatusCode::NO_CONTENT
}

async fn log_start(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<LogStart>) -> ApiResult<serde_json::Value> {
    may_manage(&s, &addr, &who)?;
    let by = requester(&who, Some(&r.client)).unwrap_or_else(|| s.cfg.name.clone());
    match s.start_log_pack(&by, r.uploads, r.send) {
        Ok(id) => Ok(Json(serde_json::json!({ "id": id }))),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn log_status(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> ApiResult<serde_json::Value> {
    may_manage(&s, &addr, &who)?;
    let d = s.logs.dest();
    Ok(Json(serde_json::json!({ "pack": s.logs.current(), "dest": d.ready().then_some(&d.repo), "last_sent": d.last_sent })))
}

#[derive(serde::Deserialize)]
struct LogFrom {
    client: Option<String>,
}

/// Log di un PC: li manda chiunque sia abbinato, se il server li ha chiesti.
async fn log_put(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<LogFrom>, Json(logs): Json<crate::logpack::PcLogs>) -> ApiResult<serde_json::Value> {
    let from = requester(&who, q.client.as_deref()).unwrap_or_else(|| s.cfg.name.clone());
    let s2 = s.clone();
    match tokio::task::spawn_blocking(move || s2.logs.put(&id, &from, &logs)).await.unwrap_or_else(|e| Err(e.to_string())) {
        Ok(true) => Ok(Json(serde_json::json!({ "ok": true }))),
        Ok(false) => err(StatusCode::GONE, lanusb_core::tr!("raccolta dei log già finita", "log collection already finished")),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn log_file(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, headers: axum::http::HeaderMap) -> axum::response::Response {
    if let Err(e) = may_manage(&s, &addr, &who) {
        return e.into_response();
    }
    let Some(p) = s.logs.file(&id) else {
        return api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("pacchetto non più disponibile", "package no longer available")).into_response();
    };
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::transfer::serve_file(&p, &name, Some("application/zip"), &headers, false).await
}

fn log_dest_json(s: &Server) -> serde_json::Value {
    let d = s.logs.dest();
    serde_json::json!({ "repo": d.repo, "token_set": !d.token.is_empty(), "auto": d.auto, "last_sent": d.last_sent })
}

async fn log_dest_get(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    Ok(Json(log_dest_json(&s)))
}

#[derive(serde::Deserialize)]
struct LogDestPut {
    repo: String,
    /// Vuoto: resta quello salvato.
    #[serde(default)]
    token: String,
    #[serde(default)]
    auto: crate::logpack::Auto,
}

async fn log_dest_put(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<LogDestPut>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    s.logs.set_dest(&r.repo, &r.token, r.auto).await.map_err(|e| api_err(StatusCode::BAD_REQUEST, e))?;
    tracing::info!("invio dei log: {}", if r.repo.trim().is_empty() { "spento" } else { "impostato" });
    Ok(Json(log_dest_json(&s)))
}

async fn list_clients(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> ApiResult<Vec<ClientRecord>> {
    loopback_only(&addr)?;
    Ok(Json(s.clients()))
}

fn find_client(s: &Server, q: &str) -> Result<String, (StatusCode, Json<ApiError>)> {
    s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner).registry.find(q).map(|c| c.id.clone()).ok_or((StatusCode::NOT_FOUND, Json(ApiError { error: lanusb_core::tr!(format!("nessun client «{q}»"), format!("no client “{q}”")) })))
}

async fn approve_client(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(q): Path<String>) -> ApiResult<Vec<ClientRecord>> {
    loopback_only(&addr)?;
    match s.approve_client(&q) {
        Some(removed) => Ok(Json(removed)),
        None => err(StatusCode::NOT_FOUND, lanusb_core::tr!(format!("nessun client «{q}»"), format!("no client “{q}”"))),
    }
}

async fn reject_client(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(q): Path<String>) -> StatusCode {
    if loopback_only(&addr).is_err() {
        return StatusCode::FORBIDDEN;
    }
    if s.reject_client(&q) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn remove_client(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(q): Path<String>) -> StatusCode {
    if loopback_only(&addr).is_err() {
        return StatusCode::FORBIDDEN;
    }
    let Ok(id) = find_client(&s, &q) else { return StatusCode::NOT_FOUND };
    let mut a = s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let gone = a.registry.remove(&id);
    Server::revoke_tokens(&mut a, &id);
    drop(a);
    // Quello che lo aspettava non deve andare a un altro con lo stesso nome.
    if let Some(c) = gone {
        s.post.drop_person(&c.name);
    }
    s.clip.kick(&id);
    s.desk.kick(&id);
    s.cast.kick(&id);
    tracing::info!("client {id} dimenticato");
    StatusCode::NO_CONTENT
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct RenameRequest {
    pub name: String,
}

async fn rename_client(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(q): Path<String>, Json(r): Json<RenameRequest>) -> StatusCode {
    if loopback_only(&addr).is_err() {
        return StatusCode::FORBIDDEN;
    }
    if r.name.trim().is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    let Ok(id) = find_client(&s, &q) else { return StatusCode::NOT_FOUND };
    s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner).registry.rename(&id, &r.name);
    // Si ricollega con il nome nuovo.
    s.clip.kick(&id);
    s.desk.kick(&id);
    s.cast.kick(&id);
    StatusCode::NO_CONTENT
}

// ------------------------------------------------- tunnel USB/IP cifrato

impl Server {
    fn locals(&self) -> std::collections::HashSet<String> {
        self.local_clients.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    fn tunnel_port(&self) -> Option<u16> {
        Some(self.tunnel_port.load(std::sync::atomic::Ordering::Relaxed)).filter(|p| *p != 0)
    }
}

/// Accetta i tunnel USB/IP cifrati delle postazioni abbinate.
pub async fn serve_tunnel(server: Arc<Server>, listener: tokio::net::TcpListener) {
    if let Ok(a) = listener.local_addr() {
        server.tunnel_port.store(a.port(), std::sync::atomic::Ordering::Relaxed);
        tracing::info!("tunnel USB/IP cifrato sulla porta {}", a.port());
    }
    crate::tunnel::serve(Arc::new(TunnelGate(server)), listener).await
}

struct TunnelGate(Arc<Server>);

impl TunnelGate {
    /// Nome della postazione, se è approvata e la firma è sua.
    fn approved(&self, p: &crate::tunnel::ClientProof, hash: &[u8]) -> Result<String, String> {
        let s = &self.0;
        let a = s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let rec = a.registry.get(&p.id).filter(|r| r.status == ClientStatus::Approved).ok_or_else(|| lanusb_core::tr!("client non abbinato o non approvato", "client not paired or not approved").to_string())?;
        let key = identity::public_from_hex(&rec.public_key).ok_or(lanusb_core::tr!("chiave del client non valida", "invalid client key"))?;
        let msg = crate::tunnel::client_message(&s.identity.id(), &p.id, &p.session, &p.busid, hash);
        if !identity::verify(&key, &msg, &p.sig) {
            return Err(lanusb_core::tr!("firma del client non valida", "invalid client signature").into());
        }
        Ok(rec.name.clone())
    }
}

struct TunnelGuard {
    server: Arc<Server>,
    busid: String,
    id: u64,
}

impl Drop for TunnelGuard {
    fn drop(&mut self) {
        let mut g = self.server.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(v) = g.tunnels.get_mut(&self.busid) {
            v.retain(|t| t.id != self.id);
            if v.is_empty() {
                g.tunnels.remove(&self.busid);
            }
        }
    }
}

impl crate::tunnel::Gate for TunnelGate {
    fn identity(&self) -> &Identity {
        &self.0.identity
    }

    fn clip(&self, p: &crate::tunnel::ClientProof, hash: &[u8], peer: IpAddr) -> Result<(Arc<crate::clip::hub::Hub>, String, String), String> {
        let s = &self.0;
        if let Some(n) = p.busid.strip_prefix(crate::tunnel::CLIP_LOCAL) {
            // Agente di questo PC (chi è qui può già comandare il server).
            if !peer.is_loopback() || n.is_empty() || n.len() > 64 {
                return Err(lanusb_core::tr!("solo da questo PC", "only from this PC").into());
            }
            return Ok((s.clip.clone(), String::new(), n.into()));
        }
        Ok((s.clip.clone(), p.id.clone(), self.approved(p, hash)?))
    }

    fn desk(&self, p: &crate::tunnel::ClientProof, hash: &[u8], peer: IpAddr) -> Result<(Arc<crate::desk::hub::Hub>, String, String), String> {
        let s = &self.0;
        if let Some(n) = p.busid.strip_prefix(crate::desk::BUSID_LOCAL) {
            if !peer.is_loopback() || n.is_empty() || n.len() > 64 {
                return Err(lanusb_core::tr!("solo da questo PC", "only from this PC").into());
            }
            return Ok((s.desk.clone(), String::new(), n.into()));
        }
        Ok((s.desk.clone(), p.id.clone(), self.approved(p, hash)?))
    }

    fn cast(&self, p: &crate::tunnel::ClientProof, hash: &[u8], peer: IpAddr) -> Result<(Arc<crate::cast::Hub>, String, String), String> {
        let s = &self.0;
        if let Some(n) = p.busid.strip_prefix(crate::cast::BUSID_LOCAL) {
            if !peer.is_loopback() || n.is_empty() || n.len() > 64 {
                return Err(lanusb_core::tr!("solo da questo PC", "only from this PC").into());
            }
            return Ok((s.cast.clone(), String::new(), n.into()));
        }
        Ok((s.cast.clone(), p.id.clone(), self.approved(p, hash)?))
    }

    fn admit(&self, p: &crate::tunnel::ClientProof, hash: &[u8], peer: IpAddr) -> Result<crate::tunnel::Admission, String> {
        let s = &self.0;
        // Chi è: postazione approvata, firma con la chiave dell'abbinamento.
        let name = self.approved(p, hash)?;
        // Cosa: il dispositivo deve essere suo in questo momento.
        let mut g = s.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let inner = &mut *g;
        let e = inner.devices.values().find(|e| e.info.busid == p.busid && e.online).ok_or_else(|| lanusb_core::tr!("dispositivo non collegato al server", "device not plugged into the server").to_string())?;
        if e.arbiter.holder_session() != Some(p.session) || e.arbiter.holder_client() != Some(name.as_str()) {
            return Err(lanusb_core::tr!(format!("{} non è assegnato a {name} in questo momento", e.info.description), format!("{} is not assigned to {name} right now", e.info.description)));
        }
        inner.client_ips.insert(name.clone(), peer);
        inner.next_tunnel += 1;
        let id = inner.next_tunnel;
        let stop = tokio_util::sync::CancellationToken::new();
        inner.tunnels.entry(p.busid.clone()).or_default().push(TunnelEntry { id, client: name, session: p.session, stop: stop.clone() });
        Ok(crate::tunnel::Admission {
            usbip: SocketAddr::from(([127, 0, 0, 1], USBIP_PORT)),
            stop,
            guard: Box::new(TunnelGuard { server: s.clone(), busid: p.busid.clone(), id }),
        })
    }
}

/// Avvia server HTTP e riconciliatore sull'indirizzo indicato.
pub async fn serve(server: Arc<Server>, listener: tokio::net::TcpListener, shutdown: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = server.spawn_reconciler(stop.clone());
    server.spawn_facts(stop.clone());
    server.spawn_bluetooth(stop.clone());
    tokio::spawn(server.clone().keep_internet(stop.clone()));
    let (g, end) = (server.clone(), stop.clone());
    tokio::spawn(async move {
        // Le foto dei clienti scadute si cancellano anche se nessuno guarda.
        while !end.load(std::sync::atomic::Ordering::Relaxed) {
            let g = g.clone();
            let _ = tokio::task::spawn_blocking(move || {
                g.guests().sweep();
                g.jobs.reprints.sweep();
                g.tether.sweep();
            })
            .await;
            tokio::time::sleep(Duration::from_secs(900)).await;
        }
    });
    let update_task = server.updater.as_ref().map(|u| {
        let s2 = server.clone();
        u.spawn(move || s2.is_idle())
    });
    let job_worker = server.spawn_job_worker();
    let job_watcher = server.spawn_job_watcher();
    let printer_watch = server.spawn_printer_watch();
    let print_queue_watch = server.spawn_print_queue_watch();
    let discovery_task = match server.cfg.discovery_port {
        Some(port) => {
            let http_port = listener.local_addr()?.port();
            match crate::discovery::responder(server.clone(), port, http_port).await {
                Ok(t) => Some(t),
                Err(e) => {
                    tracing::warn!("ricerca in rete non attiva (porta UDP {port}): {e}");
                    None
                }
            }
        }
        None => None,
    };
    let hooks_task = crate::hooks::spawn(server.clone(), stop.clone());
    let guests_task = crate::portal::guests::outside(server.clone());
    let hotspot_task = crate::portal::hotspot::spawn(server.clone());
    let rec_cleaner = server.recordings.spawn_cleaner(stop.clone());
    let escl_task = tokio::spawn(crate::escl::announce(server.clone(), listener.local_addr()?.port(), stop.clone()));
    if server.cfg.gather_facts {
        server.spawn_auto_backup(stop.clone());
        server.spawn_auto_logs(stop.clone());
    }
    // Pagina per telefoni e tablet in HTTPS (fotocamera e microfono del
    // browser). Con i dispositivi finti solo se chiesta (prove).
    let portal_task = if server.settings.services.portal && (server.cfg.gather_facts || std::env::var_os("LANUSB_PORTAL_HTTPS").is_some()) {
        // Parte se c'è un telefono collegato, o quando qualcuno apre la pagina.
        server.portal.https_can();
        let (s, ip) = (server.clone(), listener.local_addr()?.ip());
        Some(tokio::spawn(async move {
            s.portal.https_wanted().await;
            s.serve_portal_https(ip).await;
        }))
    } else {
        None
    };
    let app = server.router().into_make_service_with_connect_info::<SocketAddr>();
    let res = axum::serve(crate::net::quick(listener), app).with_graceful_shutdown(shutdown).await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    escl_task.abort();
    guests_task.abort();
    hotspot_task.abort();
    if let Some(t) = portal_task {
        t.abort();
    }
    if let Some(t) = update_task {
        t.abort();
    }
    if let Some(t) = discovery_task {
        t.abort();
    }
    job_worker.abort();
    job_watcher.abort();
    printer_watch.abort();
    print_queue_watch.abort();
    rec_cleaner.abort();
    hooks_task.abort();
    server.recordings.stop_all().await;
    let _ = tokio::task::spawn_blocking(move || worker.join()).await;
    res.map_err(Into::into)
}

impl Server {
    /// HTTPS della pagina per telefoni sulla porta delle impostazioni.
    async fn serve_portal_https(self: Arc<Self>, ip: IpAddr) {
        use axum::serve::ListenerExt;
        let (dir, name) = (self.cfg.data_dir.clone(), self.cfg.name.clone());
        let tls = match tokio::task::spawn_blocking(move || crate::portal::tls::Tls::load_or_create(&dir, &name)).await {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                tracing::warn!("pagina telefoni: HTTPS non attivo: {e}");
                return self.portal.https_failed();
            }
            Err(_) => return self.portal.https_failed(),
        };
        let addr = SocketAddr::new(ip, self.settings.ports.portal);
        let first = tokio::net::TcpListener::bind(addr).await;
        self.portal.set_tls(tls.clone());
        let app = self.router().into_make_service_with_connect_info::<SocketAddr>();
        let tcp = match first {
            // Un server che si sta ancora chiudendo: tra poco la lascia.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                tracing::warn!("pagina telefoni: porta {addr} occupata, si riprova");
                crate::net::bind_when_free(addr).await
            }
            r => r,
        };
        let l = match tcp.map_err(anyhow::Error::from).and_then(|t| crate::portal::tls::TlsListener::new(t, tls)) {
            Ok(l) => l,
            Err(e) => return tracing::warn!("pagina telefoni: HTTPS non attivo (porta {addr}): {e}"),
        };
        tracing::info!("pagina telefoni e tablet: https://{addr}/m/");
        if let Err(e) = axum::serve(l.tap_io(|_| {}), app).await {
            tracing::warn!("pagina telefoni: HTTPS fermo: {e}");
        }
    }
}

#[cfg(test)]
mod dav_tests {
    #[test]
    fn dav_paths_start_at_the_volume() {
        assert_eq!(super::dav_split("/api/v1/devices/1-6/dav/0"), Some(("/api/v1/devices/1-6/dav/0", "/")));
        assert_eq!(super::dav_split("/api/v1/devices/1-6/dav/0/Foto/a%20b.jpg"), Some(("/api/v1/devices/1-6/dav/0", "/Foto/a%20b.jpg")));
        assert_eq!(super::dav_split("/x"), None);
    }
}

// ------------------------------------------------------------ Bluetooth

#[derive(serde::Deserialize)]
struct BtQuery {
    client: Option<String>,
    to: Option<String>,
    name: Option<String>,
}

impl Server {
    /// Adattatore Bluetooth `key` in AutoShare per la postazione `client`.
    fn bt_adapter(&self, key: &str, client: Option<&str>) -> Result<String, ApiErr> {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let e = g.devices.get(&DeviceKey(key.to_string())).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("dispositivo sconosciuto", "unknown device")))?;
        if e.kind != DeviceKind::Bluetooth {
            return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!(format!("{} non è un adattatore Bluetooth", e.info.description), format!("{} is not a Bluetooth adapter", e.info.description))));
        }
        if e.settings.mode == Mode::Disabled {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("l'adattatore non è condiviso dal server", "the adapter is not shared by the server")));
        }
        if !e.online {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("l'adattatore non è collegato al server", "the adapter is not plugged into the server")));
        }
        if let Some(h) = e.arbiter.holder_client() {
            return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!(format!("l'adattatore è in USB fisico su {h}: torna disponibile quando lo rilascia"), format!("the adapter is in physical USB use on {h}: available again once released"))));
        }
        if let Some(c) = client {
            if !self.may_use(&e.settings, c) {
                return Err(api_err(StatusCode::FORBIDDEN, self.closed_text(&e.settings).unwrap_or_else(|| lanusb_core::tr!(format!("il client {c} non è ammesso per questo adattatore"), format!("client {c} is not allowed for this adapter"))).to_string()));
            }
        }
        Ok(e.settings.display_name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| e.info.description.clone()))
    }

    /// Ricezione Bluetooth accesa finché un adattatore è condiviso e
    /// collegato; i file arrivati finiscono nel registro.
    pub fn spawn_bluetooth(self: &Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        if !self.cfg.gather_facts {
            return;
        }
        let me = self.clone();
        let events = self.events.clone();
        self.bluetooth.set_on_done(Arc::new(move |j: &crate::bluetooth::SendJob| {
            use crate::events::EventKind;
            let title = format!("{} → {}", j.file, j.to_name);
            let kind = match &j.error {
                None => EventKind::JobDone { client: j.client.clone(), job: j.id.clone(), title, scan: false },
                Some(e) => EventKind::JobFailed { client: j.client.clone(), job: j.id.clone(), title, error: e.clone() },
            };
            events.push("bluetooth", "Bluetooth", kind);
        }));
        let _ = std::thread::Builder::new().name("lanusb-bluetooth".into()).spawn(move || {
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let active = {
                    let g = me.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    g.devices.values().any(|e| e.kind == DeviceKind::Bluetooth && e.online && e.settings.mode != Mode::Disabled && e.arbiter.holder_client().is_none())
                };
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    me.bluetooth.set_receiving(active);
                    for f in me.bluetooth.new_arrivals() {
                        tracing::info!("Bluetooth: nuovo file ricevuto «{f}»");
                    }
                }));
                if r.is_err() {
                    tracing::error!("Bluetooth: errore interno nel controllo della ricezione");
                }
                std::thread::sleep(Duration::from_secs(5));
            }
            me.bluetooth.set_receiving(false);
        });
    }
}

async fn bt_status(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<BtQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    let name = s.bt_adapter(&key, client.as_deref())?;
    let bt = s.bluetooth.clone();
    // Prima volta: elenco dei dispositivi abbinati (veloce, senza ricerca).
    let known = if bt.known().is_empty() && s.cfg.gather_facts {
        let b = bt.clone();
        tokio::task::spawn_blocking(move || b.devices(false)).await.ok().and_then(|r| r.ok()).unwrap_or_default()
    } else {
        bt.known()
    };
    let radio = if s.cfg.gather_facts { tokio::task::spawn_blocking(crate::bluetooth::Bluetooth::radio).await.ok().flatten() } else { None };
    Ok(Json(serde_json::json!({
        "adapter": name,
        "radio": radio,
        "receiving": bt.receiving(),
        "receive_error": bt.receive_error(),
        "devices": known,
        "inbox": bt.inbox(),
        "jobs": bt.jobs(),
        "max_send": crate::bluetooth::MAX_SEND,
    })))
}

async fn bt_scan(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<BtQuery>) -> Result<Json<Vec<crate::bluetooth::BtDevice>>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    s.bt_adapter(&key, client.as_deref())?;
    let bt = s.bluetooth.clone();
    let r = tokio::task::spawn_blocking(move || bt.devices(true)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    r.map(Json).map_err(|e| api_err(StatusCode::SERVICE_UNAVAILABLE, e))
}

async fn bt_send(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<BtQuery>, body: axum::body::Bytes) -> Result<Json<crate::bluetooth::SendJob>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    s.bt_adapter(&key, client.as_deref())?;
    let to = q.to.as_deref().ok_or_else(|| api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("manca il destinatario", "recipient missing")))?;
    let name = q.name.as_deref().unwrap_or("file");
    s.bluetooth.enqueue(client.as_deref().unwrap_or("server"), to, name, Vec::from(body)).map(Json).map_err(|e| api_err(StatusCode::BAD_REQUEST, e))
}

async fn bt_inbox_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, name)): Path<(String, String)>, Query(q): Query<BtQuery>, headers: axum::http::HeaderMap) -> axum::response::Response {
    let client = requester(&who, q.client.as_deref());
    if let Err(e) = s.bt_adapter(&key, client.as_deref()) {
        return e.into_response();
    }
    let Some(p) = s.bluetooth.inbox_file(&name) else {
        return api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("file non trovato", "file not found")).into_response();
    };
    crate::transfer::serve_file(&p, &name, None, &headers, false).await
}

async fn bt_inbox_delete(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path((key, name)): Path<(String, String)>, Query(q): Query<BtQuery>) -> Result<StatusCode, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    s.bt_adapter(&key, client.as_deref())?;
    let p = s.bluetooth.inbox_file(&name).ok_or_else(|| api_err(StatusCode::NOT_FOUND, lanusb_core::tr!("file non trovato", "file not found")))?;
    tokio::fs::remove_file(&p).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    tracing::info!("Bluetooth: «{name}» cancellato da {}", client.as_deref().unwrap_or("server"));
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------ internet condiviso

#[derive(serde::Deserialize, Default)]
struct NetRequest {
    #[serde(default)]
    ssid: String,
    password: Option<String>,
    interface: Option<String>,
    share_internal: Option<bool>,
    client: Option<String>,
}

impl Server {
    /// Schede Wi‑Fi USB in AutoShare (collegate e non prestate) e se la
    /// postazione `client` può usarle.
    fn net_adapters(&self, client: Option<&str>) -> (bool, bool) {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let shared: Vec<&DeviceEntry> = g.devices.values().filter(|e| e.kind == DeviceKind::Network && e.online && e.settings.mode != Mode::Disabled && e.arbiter.holder_client().is_none()).collect();
        let allowed = client.is_none_or(|c| shared.iter().any(|e| self.may_use(&e.settings, c)));
        (!shared.is_empty(), allowed)
    }

    /// Condivisione attiva (scheda USB in AutoShare o connessione interna
    /// condivisa) e permessa a `client`.
    fn net_access(&self, client: Option<&str>) -> Result<(), ApiErr> {
        let (usb, allowed) = self.net_adapters(client);
        if self.internet.share_internal() || (usb && allowed) {
            return Ok(());
        }
        if usb {
            return Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("questa postazione non è ammessa per la scheda Wi‑Fi del server", "this workstation is not allowed for the server's Wi‑Fi adapter")));
        }
        Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("il server non condivide la sua connessione: metti la scheda Wi‑Fi in condivisione o attiva «Condividi internet con i client» sul server, in Strumenti → Internet", "the server does not share its connection: share the Wi‑Fi adapter or turn on “Share internet with clients” on the server, in Tools → Internet")))
    }

    fn known_client_ip(&self, ip: IpAddr) -> bool {
        let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.client_ips.values().any(|x| *x == ip || x.to_canonical() == ip.to_canonical())
    }

    /// Proxy acceso finché c'è qualcosa da condividere.
    async fn keep_internet(self: Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        if !self.cfg.gather_facts {
            return;
        }
        let me = self.clone();
        let allowed: crate::internet::proxy::Allowed = Arc::new(move |ip: IpAddr| ip.is_loopback() || me.known_client_ip(ip));
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            let on = self.internet.share_internal() || self.net_adapters(None).0;
            self.internet.set_active(on, allowed.clone()).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        self.internet.set_active(false, allowed).await;
    }
}

async fn net_status(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<BtQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    let local = who.is_none();
    let (usb, allowed) = s.net_adapters(client.as_deref());
    let access = s.net_access(client.as_deref());
    let net = s.internet.clone();
    let (interfaces, networks, online) = if s.cfg.gather_facts {
        let n = net.clone();
        tokio::task::spawn_blocking(move || (crate::internet::wifi::interfaces(), n.networks(false), n.online())).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    } else {
        (Ok(vec![]), Ok(vec![]), false)
    };
    Ok(Json(serde_json::json!({
        "sharing": s.internet.running(),
        "share_internal": s.internet.share_internal(),
        "usb_adapter": usb,
        "allowed": access.is_ok() || (local && !usb) || allowed,
        "access_error": access.err().map(|e| e.1.0.error),
        "port": crate::internet::port(),
        "proxy_error": s.internet.error(),
        "online": online,
        "connections": s.internet.stats.open.load(std::sync::atomic::Ordering::Relaxed),
        "interfaces": interfaces.as_ref().ok(),
        "networks": networks.as_ref().ok(),
        "wifi_error": interfaces.err().or(networks.err()),
        "local": local,
    })))
}

async fn net_scan(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<BtQuery>) -> Result<Json<Vec<crate::internet::wifi::Network>>, ApiErr> {
    let client = requester(&who, q.client.as_deref());
    if who.is_some() {
        s.net_access(client.as_deref())?;
    }
    let n = s.internet.clone();
    let r = tokio::task::spawn_blocking(move || n.networks(true)).await.map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    r.map(Json).map_err(|e| api_err(StatusCode::SERVICE_UNAVAILABLE, e))
}

async fn net_connect(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<NetRequest>) -> Result<StatusCode, ApiErr> {
    let client = requester(&who, r.client.as_deref());
    if who.is_some() {
        s.net_access(client.as_deref())?;
    }
    tracing::info!("Wi‑Fi: {} chiede la rete «{}»", client.as_deref().unwrap_or("server"), r.ssid);
    let n = s.internet.clone();
    let res = tokio::task::spawn_blocking(move || {
        let x = crate::internet::wifi::connect(&r.ssid, r.password.as_deref(), r.interface.as_deref());
        n.forget_networks();
        x
    })
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    res.map(|_| StatusCode::NO_CONTENT).map_err(|e| api_err(StatusCode::BAD_GATEWAY, e))
}

async fn net_disconnect(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<NetRequest>) -> Result<StatusCode, ApiErr> {
    let client = requester(&who, r.client.as_deref());
    if who.is_some() {
        s.net_access(client.as_deref())?;
    }
    tracing::info!("Wi‑Fi: {} scollega il Wi‑Fi del server", client.as_deref().unwrap_or("server"));
    let n = s.internet.clone();
    let res = tokio::task::spawn_blocking(move || {
        let x = crate::internet::wifi::disconnect(r.interface.as_deref());
        n.forget_networks();
        x
    })
    .await
    .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    res.map(|_| StatusCode::NO_CONTENT).map_err(|e| api_err(StatusCode::BAD_GATEWAY, e))
}

/// Solo dal server stesso: condividere la connessione interna.
async fn net_settings(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<NetRequest>) -> Result<StatusCode, ApiErr> {
    if who.is_some() || !addr.ip().is_loopback() {
        return Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("si cambia solo dal server", "can only be changed on the server")));
    }
    if let Some(on) = r.share_internal {
        s.internet.set_share_internal(on).map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        tracing::info!("internet condiviso: connessione del server condivisa {}", if on { "sì" } else { "no" });
    }
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------------------------------ impostazioni del server

/// Solo dal server stesso (GUI di questo PC), mai da un client abbinato.
fn admin_only(addr: &SocketAddr, who: &Option<axum::Extension<AuthClient>>) -> Result<(), ApiErr> {
    if who.is_some() || !addr.ip().is_loopback() {
        return Err(api_err(StatusCode::FORBIDDEN, lanusb_core::tr!("si cambia solo dal server", "can only be changed on the server")));
    }
    Ok(())
}

fn human_uptime(d: Duration) -> String {
    let m = d.as_secs() / 60;
    let (days, h, m) = (m / 1440, (m / 60) % 24, m % 60);
    if days > 0 {
        lanusb_core::tr!(format!("{days} g {h} h"), format!("{days} d {h} h"))
    } else if h > 0 {
        format!("{h} h {m} min")
    } else {
        format!("{m} min")
    }
}

impl Server {
    fn backup_manifest(&self, parts: &[String]) -> crate::server_admin::Manifest {
        crate::server_admin::Manifest {
            format: 1,
            server: self.cfg.name.clone(),
            id: self.identity.id(),
            version: lanusb_core::update::Version::current().to_string(),
            created: crate::logfile::local_now()[..16].to_string(),
            parts: parts.to_vec(),
        }
    }

    /// Comincia il pacchetto dei log (vedi [`crate::logpack`]).
    pub fn start_log_pack(self: &Arc<Self>, by: &str, by_uploads: bool, send: bool) -> Result<String, String> {
        let known = self.clients().into_iter().filter(|c| c.status == lanusb_core::identity::ClientStatus::Approved).map(|c| (c.name, c.last_seen)).collect();
        self.logs.start(&self.cfg.name, crate::logpack::Ask { by, by_uploads, send, known }, crate::logpack::collect_here(self.cfg.gather_facts), &self.events)
    }

    pub fn log_packs(&self) -> &Arc<crate::logpack::LogPacks> {
        &self.logs
    }

    /// Invio automatico dei log (ogni giorno o settimana, se scelto).
    fn spawn_auto_logs(self: &Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        let s = self.clone();
        tokio::spawn(async move {
            // Il tempo ai client di ricollegarsi dopo l'accensione.
            tokio::time::sleep(Duration::from_secs(600)).await;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let now = unix_now().max(0) as u64;
                if s.logs.auto_due(now) {
                    if let Ok(id) = s.start_log_pack(&s.cfg.name, false, true) {
                        // Non riuscito (es. senza internet): si riprova fra un'ora.
                        if s.logs.finished(&id).await {
                            s.logs.auto_done(now);
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
    }

    /// Backup automatico (ogni giorno o settimana, se scelto).
    fn spawn_auto_backup(self: &Arc<Self>, stop: Arc<std::sync::atomic::AtomicBool>) {
        let s = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(120)).await;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                let s2 = s.clone();
                let _ = tokio::task::spawn_blocking(move || {
                    let all: Vec<String> = crate::server_admin::PARTS.iter().map(|(p, _)| p.to_string()).collect();
                    crate::server_admin::auto_backup_due(&s2.cfg.data_dir, || s2.backup_manifest(&all))
                })
                .await;
                s.post.tidy();
                tokio::time::sleep(Duration::from_secs(3600)).await;
            }
        });
    }
}

async fn admin_get(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    let st = crate::server_admin::ServerSettings::load(&s.cfg.data_dir);
    let cfg = crate::config::InstallConfig::load();
    let clients = {
        let a = s.auth.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = std::time::Instant::now();
        a.tokens.values().filter(|t| t.expires > now).map(|t| t.client_id.as_str()).collect::<std::collections::HashSet<_>>().len()
    };
    let ts = tokio::task::spawn_blocking(crate::server_admin::tailscale_ip).await.ok().flatten();
    let program = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.display().to_string())).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "name": st.name,
        "running_name": s.cfg.name,
        "host": crate::client::default_client_name(),
        "addresses": crate::discovery::local_addresses().iter().map(ToString::to_string).collect::<Vec<_>>(),
        "id": s.identity.id(),
        "version": lanusb_core::update::Version::current().to_string(),
        "uptime": human_uptime(s.started.elapsed()),
        "clients": clients,
        "also_client": cfg.role.as_ref().is_some_and(|r| r.client()),
        "supervised": crate::supervise::is_worker(),
        "restart_pending": st.needs_restart(&s.settings),
        "clients_manage": st.clients_manage,
        "virtual_screen": cfg!(windows).then_some(st.virtual_screen),
        "hooks": st.hooks,
        "ports": { "control": st.ports.control, "tunnel": st.ports.tunnel, "internet": st.ports.internet, "discovery": st.ports.discovery, "portal": st.ports.portal, "usbip": lanusb_core::USBIP_PORT },
        "listen": st.listen,
        "services": st.services,
        "vpn": { "tailscale": { "active": ts.is_some(), "ip": ts }, "networks": cfg.vpn_networks },
        "proxy": { "share": s.internet.share_internal(), "upstream": st.upstream, "upstream_addr": st.upstream_addr },
        "dirs": { "program": program, "data": s.cfg.data_dir.display().to_string(), "logs": crate::logfile::Kind::Service.dir().display().to_string() },
        "logs": { "days": st.log_days, "max_mb": crate::logfile::MAX_FILE >> 20, "level": st.log_level },
        "backup": { "auto": st.auto_backup, "keep": crate::server_admin::KEEP_BACKUPS, "last": st.last_backup },
    })))
}

#[derive(serde::Deserialize)]
struct AdminPut {
    #[serde(flatten)]
    settings: crate::server_admin::ServerSettings,
    /// Solo gli avvisi: il resto delle impostazioni non cambia.
    #[serde(default)]
    only_hooks: bool,
    vpn_networks: Option<Vec<String>>,
    share_internet: Option<bool>,
}

async fn admin_put(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<AdminPut>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    let bad = |e: String| api_err(StatusCode::BAD_REQUEST, e);
    let old = crate::server_admin::ServerSettings::load(&s.cfg.data_dir);
    let mut new = if r.only_hooks { crate::server_admin::ServerSettings { hooks: r.settings.hooks, ..old.clone() } } else { crate::server_admin::ServerSettings { hooks: old.hooks.clone(), ..r.settings } };
    new.name = new.name.trim().to_string();
    new.last_backup = old.last_backup.clone();
    new.validate().map_err(bad)?;
    let mut cfg = crate::config::InstallConfig::load();
    let mut vpn_changed = false;
    if let Some(v) = r.vpn_networks {
        let v: Vec<String> = v.into_iter().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect();
        if let Some(n) = v.iter().find(|n| !lanusb_core::system_changes::valid_network(n)) {
            return Err(bad(lanusb_core::tr!(format!("rete VPN non valida: {n}"), format!("invalid VPN network: {n}"))));
        }
        if v != cfg.vpn_networks {
            cfg.vpn_networks = v;
            vpn_changed = true;
        }
    }
    let ise = |e: std::io::Error| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    new.save(&s.cfg.data_dir).map_err(ise)?;
    if vpn_changed && cfg.role.is_some() {
        cfg.save().map_err(ise)?;
    }
    if let Some(on) = r.share_internet {
        if on != s.internet.share_internal() {
            s.internet.set_share_internal(on).map_err(ise)?;
        }
    }
    crate::logfile::set_max_age_days(new.log_days);
    // Firewall subito (il servizio gira come amministratore).
    if vpn_changed || new.net_ports() != old.net_ports() {
        tokio::task::spawn_blocking(|| {
            for l in crate::server_admin::apply_firewall() {
                tracing::info!("firewall: {l}");
            }
        });
    }
    tracing::info!("impostazioni del server salvate");
    // Schermo virtuale: il servizio ha i permessi per spegnere il dispositivo.
    // Se non riesce, l'agente lo toglie comunque dal desktop.
    let mut warning = None;
    if cfg!(windows) && new.virtual_screen != old.virtual_screen {
        let on = new.virtual_screen;
        let r = tokio::task::spawn_blocking(move || lanusb_core::system_changes::set_virtual_display(&lanusb_core::system_changes::RealSys, on).map_err(|e| e.to_string())).await.unwrap_or_else(|e| Err(e.to_string()));
        tracing::info!("schermo virtuale {}: {r:?}", if on { "riattivato" } else { "disattivato" });
        warning = r.err().map(|e| lanusb_core::tr!(format!("Schermo virtuale: Windows non ha accettato il cambio ({e})"), format!("Virtual screen: Windows did not accept the change ({e})")));
    }
    Ok(Json(serde_json::json!({ "restart": new.needs_restart(&s.settings), "supervised": crate::supervise::is_worker(), "warning": warning })))
}

/// Prova di un avviso prima di salvarlo.
async fn admin_hook_test(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(h): Json<crate::hooks::Hook>) -> Result<StatusCode, ApiErr> {
    admin_only(&addr, &who)?;
    crate::hooks::test(&h, &s.cfg.name).await.map(|()| StatusCode::NO_CONTENT).map_err(|e| api_err(StatusCode::BAD_GATEWAY, e))
}

#[derive(serde::Deserialize)]
struct BackupReq {
    include: Vec<String>,
    password: Option<String>,
}

async fn admin_backup(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>, Json(r): Json<BackupReq>) -> Result<axum::response::Response, ApiErr> {
    admin_only(&addr, &who)?;
    let parts: Vec<String> = r.include.into_iter().filter(|p| crate::server_admin::PARTS.iter().any(|(k, _)| k == p)).collect();
    if parts.is_empty() {
        return Err(api_err(StatusCode::BAD_REQUEST, lanusb_core::tr!("scegli cosa salvare", "choose what to save")));
    }
    let manifest = s.backup_manifest(&parts);
    let dir = s.cfg.data_dir.clone();
    let data = tokio::task::spawn_blocking(move || crate::server_admin::make_backup(&dir, &parts, r.password.as_deref(), manifest))
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    tracing::info!("backup delle impostazioni del server creato ({} KB)", data.len() / 1024);
    Ok(([(axum::http::header::CONTENT_TYPE, "application/octet-stream"), (axum::http::header::CONTENT_DISPOSITION, "attachment; filename=\"lanusb.lanusb-backup\"")], data).into_response())
}

async fn admin_restore(
    State(s): State<Arc<Server>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    who: Option<axum::Extension<AuthClient>>,
    Query(q): Query<HashMap<String, String>>,
    body: axum::body::Bytes,
) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    let dir = s.cfg.data_dir.clone();
    let pw = q.get("password").cloned();
    let parts = tokio::task::spawn_blocking(move || crate::server_admin::restore(&dir, &body, pw.as_deref()))
        .await
        .map_err(|e| api_err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| api_err(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    let restarting = schedule_restart();
    Ok(Json(serde_json::json!({ "parts": parts, "restart": restarting })))
}

/// Riavvio del servizio: il processo esce e il supervisore lo rilancia
/// con le impostazioni nuove. Falso se non c'è un supervisore (prove).
fn schedule_restart() -> bool {
    if !crate::supervise::is_worker() {
        return false;
    }
    tracing::info!("riavvio del servizio chiesto dalle impostazioni del server");
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        std::process::exit(0);
    });
    true
}

/// «Ferma il server» dall'icona: il supervisore non lo riapre. Riparte
/// aprendo LanUSB o alla prossima accensione.
async fn admin_stop(ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    // systemd e launchd lo riaprirebbero comunque: lì si usa il loro comando.
    if !crate::supervise::is_worker() || !cfg!(windows) {
        return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("questo server non si può fermare da qui", "this server cannot be stopped from here")));
    }
    tracing::info!("arresto del servizio chiesto dall'icona di LanUSB");
    tokio::spawn(async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        std::process::exit(crate::supervise::STOP_CODE);
    });
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn admin_restart(ConnectInfo(addr): ConnectInfo<SocketAddr>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin_only(&addr, &who)?;
    if !schedule_restart() {
        return Err(api_err(StatusCode::CONFLICT, lanusb_core::tr!("questo server non è il servizio di sistema: chiudilo e riavvialo a mano", "this server is not the system service: close and restart it by hand")));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}
