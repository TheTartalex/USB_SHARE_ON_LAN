//! **Interfaccia grafica**: `lanusb gui` avvia un piccolo server su
//! 127.0.0.1 (porta a caso, chiave a caso) e apre la pagina in una finestra
//! senza barre del browser (Edge su Windows, Chromium/Chrome su Debian e
//! macOS; altrimenti il browser predefinito).
//!
//! La pagina parla solo con questo server locale, che:
//! - gira le richieste al principale scelto con l'accesso della postazione
//!   (firma e token restano qui, la pagina non li vede);
//! - gira al servizio di questo PC le funzioni riservate al principale
//!   (postazioni da approvare, aggiornamenti);
//! - fa da ponte per le finestre delle App remote (WebSocket);
//! - avvia e ferma l'uso dei dispositivi in USB fisico.
//!
//! Un'istanza per utente: un secondo `lanusb gui` apre solo una finestra in
//! più su quella già avviata. Si chiude da sola quando nessuna finestra è
//! più aperta.

use crate::client::ApiClient;
use crate::net::Connector;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncBufReadExt;

const INDEX: &str = include_str!("../gui/index.html");
const APP_JS: &str = include_str!("../gui/app.js");
/// Lettore del video (anche per la pagina di OBS, vedi `obs`).
pub const PLAYER_JS: &str = include_str!("../gui/player.js");
const STYLE: &str = include_str!("../gui/style.css");
const MODELS_JS: &str = include_str!("../gui/models.js");
const LIVE_JS: &str = include_str!("../gui/live.js");
const EXTRA_JS: &str = include_str!("../gui/extra.js");
const TOOLS_JS: &str = include_str!("../gui/tools.js");
const CLIP_JS: &str = include_str!("../gui/clip.js");
const BOOTH_JS: &str = include_str!("../gui/booth.js");
const GIF_JS: &str = include_str!("../gui/gif.js");
const LABELS_JS: &str = include_str!("../gui/labels.js");
const KIT_JS: &str = include_str!("../gui/kit.js");
const TETHER_JS: &str = include_str!("../gui/tether.js");
const REPRINT_JS: &str = include_str!("../gui/reprint.js");
const SERIAL_JS: &str = include_str!("../gui/serial.js");
const GUESTS_JS: &str = include_str!("../gui/guests.js");
const LANCHOICE_JS: &str = include_str!("../gui/lanchoice.js");
const ARRANGE_JS: &str = include_str!("../gui/arrange.js");
const DESK_JS: &str = include_str!("../gui/desk.js");
const CAST_JS: &str = include_str!("../gui/cast.js");
const GALLERY_JS: &str = include_str!("../gui/gallery.js");
const SCAN_JS: &str = include_str!("../gui/scan.js");
const STUDIO_JS: &str = include_str!("../gui/studio.js");
/// Modellini 3D: (nome, da fermo, giro completo). Vedi packaging/grafica.
macro_rules! models {
    ($($n:literal)*) => { &[$(($n, include_bytes!(concat!("../gui/m3/", $n, ".webp")), include_bytes!(concat!("../gui/m3/", $n, "-giro.webp")))),*] };
}
const MODELS: &[(&str, &[u8], &[u8])] = models!("dnp" "surelab" "photo_printer" "lab_printer" "printer" "scanner" "webcam" "medical_camera" "still_camera" "storage" "disk" "license_key" "audio" "microphone" "keyboard" "mouse" "controller" "sim_rig" "vr" "printer3d" "laser" "cnc" "bluetooth" "network" "serial" "phone" "other");

/// `/m3/<nome>.webp` e `/m3/<nome>-giro.webp`.
fn model_image(file: &str) -> Option<&'static [u8]> {
    let name = file.strip_suffix(".webp")?;
    let (name, turn) = name.strip_suffix("-giro").map_or((name, false), |n| (n, true));
    MODELS.iter().find(|m| m.0 == name).map(|m| if turn { m.2 } else { m.1 })
}
const BOOT_JS: &str = include_str!("../gui/boot.js");
const ICON: &str = include_str!("../../../assets/icon/lanusb-48.svg");
const COOKIE: &str = "lanusb_gui";
/// Senza segnali da nessuna finestra per tanto, si chiude. Lungo perché
/// Chromium rallenta i timer delle finestre nascoste o coperte fino a uno al
/// minuto: con 25 s l'interfaccia si chiudeva da sola («Failed to fetch»).
/// La chiusura vera della finestra arriva subito con `/api/bye`.
const NO_WINDOW: Duration = Duration::from_secs(180);
/// Dopo la chiusura dell'ultima finestra: tempo per un ricaricamento.
const BYE_GRACE: Duration = Duration::from_secs(10);
/// Tempo per aprire la prima finestra.
const FIRST_WINDOW: Duration = Duration::from_secs(90);

#[derive(Clone, Serialize, Deserialize)]
struct Current {
    id: String,
    name: String,
    addr: String,
}

/// Riga con cui `lanusb use` dice alla finestra quanti dati passano.
pub const FLOW_LINE: &str = "#flusso ";

struct UseProc {
    name: String,
    child: tokio::process::Child,
    stdin: Option<tokio::process::ChildStdin>,
    log: Arc<Mutex<Vec<String>>>,
    /// Il dispositivo è davvero attaccato a questo PC.
    attached: Arc<std::sync::atomic::AtomicBool>,
    /// Byte al secondo che passano adesso (0 = fermo).
    flow: Arc<std::sync::atomic::AtomicU64>,
}

pub struct Gui {
    token: String,
    port: u16,
    connector: Connector,
    me_id: String,
    exe: PathBuf,
    current: tokio::sync::Mutex<Option<(ApiClient, Current)>>,
    /// Servizio server di questo PC, con la porta di controllo in uso
    /// (cambia dalla pagina «Server»).
    local: Option<Mutex<(u16, ApiClient)>>,
    windows: Mutex<Windows>,
    /// `true`: LanUSB si chiude, le finestre si chiudono con lui.
    leaving: tokio::sync::watch::Sender<bool>,
    uses: tokio::sync::Mutex<HashMap<String, UseProc>>,
    /// Principale chiesto all'apertura (`--server`).
    hint: Option<String>,
    /// File da stampare scelti con «Stampa con LanUSB», per numero.
    staged: Mutex<HashMap<String, Staged>>,
    memory: crate::guimem::Memory,
}

/// Dove si annota l'istanza in corso (per utente).
fn instance_file() -> PathBuf {
    user_dir().join("gui.json")
}

/// Cartella di LanUSB dell'utente (finestra aperta, preferiti).
pub fn user_dir() -> PathBuf {
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("LanUSB")
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Library/Application Support/LanUSB")
    } else {
        // Vuota o relativa: per lo standard XDG va ignorata.
        std::env::var_os("XDG_STATE_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .unwrap_or_else(std::env::temp_dir)
            .join("lanusb")
    }
}

/// «Scollega tutto»: la finestra di LanUSB aperta (se c'è) rilascia i
/// dispositivi presi da lei. Restituisce quanti.
pub async fn stop_all_in_running_instance() -> usize {
    let Ok(t) = std::fs::read_to_string(instance_file()) else { return 0 };
    let Ok(i) = serde_json::from_str::<Instance>(&t) else { return 0 };
    let r = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/api/uses/stop-all", i.port))
        .header("x-lanusb-gui", &i.token)
        .timeout(Duration::from_secs(15))
        .send()
        .await;
    match r {
        Ok(r) if r.status().is_success() => r.json::<serde_json::Value>().await.ok().and_then(|v| v["stopped"].as_u64()).unwrap_or(0) as usize,
        _ => 0,
    }
}

/// «Chiudi LanUSB»: la finestra aperta (se c'è) rilascia tutto e si chiude.
pub async fn close_running_instance() {
    let Ok(t) = std::fs::read_to_string(instance_file()) else { return };
    let Ok(i) = serde_json::from_str::<Instance>(&t) else { return };
    let alive = |path: &'static str| {
        let c = reqwest::Client::new().post(format!("http://127.0.0.1:{}{path}", i.port)).header("x-lanusb-gui", &i.token).timeout(Duration::from_secs(3)).send();
        async { c.await.is_ok_and(|r| r.status().is_success()) }
    };
    if !alive("/api/quit").await {
        return;
    }
    // Il tempo di rilasciare i dispositivi presi da lì.
    for _ in 0..40 {
        if !instance_file().exists() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

#[derive(Serialize, Deserialize)]
struct Instance {
    port: u16,
    token: String,
}

fn page_url(port: u16, token: &str, page: Option<&str>) -> String {
    let mut u = format!("http://127.0.0.1:{port}/?t={token}");
    if let Some(p) = page {
        u.push_str("&p=");
        u.push_str(&enc(p));
    }
    u
}

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// File con cui si apre la finestra (menu del tasto destro).
pub enum Opened {
    Print(Vec<PathBuf>),
    Send(Vec<PathBuf>),
}

/// Apre l'interfaccia (sulla pagina `page`, es. "app/ID"), riusando
/// l'istanza già avviata se c'è.
pub async fn run(page: Option<String>, server: Option<String>, open_window: bool, with: Opened) -> anyhow::Result<()> {
    crate::mem::start_trimmer();
    crate::closed::came_back();
    // «Stampa con LanUSB» dal menu dei file: la pagina di stampa con le foto.
    let (print, what) = match with {
        Opened::Print(f) => (f, "stampa"),
        Opened::Send(f) => (f, "invia"),
    };
    let print = if print.is_empty() { None } else { Some(crate::printmenu::real_files(&print)?) };
    let print_id = print.as_ref().map(|_| lanusb_core::identity::random_nonce());
    let page = match &print_id {
        Some(id) => Some(format!("{what}/{id}")),
        None => page,
    };
    // Un programma remoto si apre in una finestra sua, fuori da LanUSB.
    let page = page.map(|p| match p.strip_prefix("app/") {
        Some(id) if !id.is_empty() && !id.contains('/') => format!("float/{id}/main"),
        _ => p,
    });
    let page = match (&page, &server) {
        (Some(p), Some(s)) => Some(format!("{p}?server={}", enc(s))),
        (None, Some(s)) => Some(format!("dispositivi?server={}", enc(s))),
        _ => page,
    };
    // Chiusa male (aggiornamento, crash): porta e chiave restano le stesse,
    // così le finestre rimaste aperte si ricollegano da sole.
    let mut again: Option<Instance> = None;
    // Già aperta: un'altra finestra sulla stessa istanza.
    if let Ok(t) = std::fs::read_to_string(instance_file()) {
        if let Ok(i) = serde_json::from_str::<Instance>(&t) {
            let answer = reqwest::Client::new()
                .get(format!("http://127.0.0.1:{}/api/alive", i.port))
                .header("x-lanusb-gui", &i.token)
                .timeout(Duration::from_secs(2))
                .send()
                .await;
            // Nessuno su quella porta (non un altro programma che risponde).
            let free = answer.as_ref().is_err_and(reqwest::Error::is_connect);
            let alive = answer.is_ok_and(|r| r.status().is_success());
            let staged = match (&print, &print_id) {
                (Some(f), Some(id)) if alive => reqwest::Client::new()
                    .post(format!("http://127.0.0.1:{}/api/stage", i.port))
                    .header("x-lanusb-gui", &i.token)
                    .json(&serde_json::json!({ "id": id, "path": f[0], "paths": f }))
                    .timeout(Duration::from_secs(5))
                    .send()
                    .await
                    .is_ok_and(|r| r.status().is_success()),
                _ => alive,
            };
            if alive && staged {
                open_browser_window(&page_url(i.port, &i.token, page.as_deref()));
                return Ok(());
            }
            again = free.then_some(i);
        }
    }

    let same = match &again {
        Some(i) => tokio::net::TcpListener::bind(("127.0.0.1", i.port)).await.ok().map(|l| (l, i.token.clone())),
        None => None,
    };
    let (listener, token) = match same {
        Some(s) => s,
        None => (tokio::net::TcpListener::bind("127.0.0.1:0").await?, lanusb_core::identity::random_nonce()),
    };
    let port = listener.local_addr()?.port();
    let connector = Connector::system();
    let me_id = lanusb_core::identity::Identity::load(&connector.data_dir).map(|i| i.id()).unwrap_or_default();
    let local = connector.local_server.then(|| ApiClient::new("127.0.0.1").ok()).flatten().map(|a| Mutex::new((crate::server_admin::local_control_port(), a)));
    let gui = Arc::new(Gui {
        token: token.clone(),
        port,
        connector,
        me_id,
        exe: std::env::current_exe()?,
        current: tokio::sync::Mutex::new(None),
        local,
        windows: Mutex::new(Windows::default()),
        leaving: tokio::sync::watch::Sender::new(false),
        uses: tokio::sync::Mutex::new(HashMap::new()),
        hint: server,
        staged: Mutex::new(print_id.zip(print).map(|(id, f)| (id, Staged::new(f))).into_iter().collect()),
        memory: crate::guimem::Memory::load(user_dir().join("gui-memory.json")),
    });
    let file = instance_file();
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&file, serde_json::to_vec(&Instance { port, token: token.clone() })?);
    restrict_to_user(&file);

    let url = page_url(port, &token, page.as_deref());
    tracing::info!("interfaccia su http://127.0.0.1:{port}/");
    if open_window {
        open_browser_window(&url);
    } else {
        println!("{url}");
    }
    let started = Instant::now();
    tokio::spawn(keep_local_server(gui.clone()));
    tokio::task::spawn_blocking(ensure_agent);
    let g2 = gui.clone();
    let quit = async move {
        let mut leaving = g2.leaving.subscribe();
        loop {
            let before = std::time::SystemTime::now();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = async { let _ = leaving.wait_for(|l| *l).await; } => {
                    // Le finestre ricevono l'avviso; una richiesta rimasta
                    // appesa non deve tenere aperto il programma.
                    tokio::spawn(async {
                        tokio::time::sleep(Duration::from_secs(12)).await;
                        std::process::exit(0);
                    });
                    break;
                }
            }
            let mut w = g2.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Il PC è stato in sospensione: le finestre non hanno potuto
            // dare segnali, si ricomincia a contare da adesso.
            if before.elapsed().is_ok_and(|t| t > Duration::from_secs(20)) {
                w.woke();
            }
            let gone = w.gone(started);
            drop(w);
            if gone {
                break;
            }
        }
    };
    axum::serve(crate::net::quick(listener), router(gui.clone())).with_graceful_shutdown(quit).await?;
    // Chiusa l'interfaccia: si rilasciano i dispositivi presi da qui.
    let mut uses = gui.uses.lock().await;
    for u in uses.values_mut() {
        u.stdin = None;
    }
    for u in uses.values_mut() {
        let _ = tokio::time::timeout(Duration::from_secs(10), u.child.wait()).await;
    }
    if std::fs::read_to_string(&file).is_ok_and(|t| t.contains(&token)) {
        let _ = std::fs::remove_file(&file);
    }
    Ok(())
}

pub(crate) fn restrict_to_user(p: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = p;
}

pub fn router(gui: Arc<Gui>) -> Router {
    let api = Router::new()
        .route("/api/alive", get(|| async { StatusCode::NO_CONTENT }))
        .route("/api/ping", post(ping))
        .route("/api/bye", post(bye))
        .route("/api/window", get(window_line))
        .route("/api/quit", post(quit_now))
        .route("/api/state", get(state))
        .route("/api/connect", post(connect))
        .route("/api/discover", get(discover))
        .route("/api/pair", post(pair))
        .route("/api/forget", post(forget))
        .route("/api/uses", get(list_uses))
        .route("/api/settings", get(settings))
        .route("/api/doctor", get(|| async { Json(crate::doctor::run_all().await) }))
        .route("/api/doctor/fix", post(doctor_fix))
        .route("/api/logs", get(logs))
        .route("/api/logpack", post(log_pack))
        .route("/api/client-log", get(client_log).post(client_log_note))
        .route("/api/notify-test", post(notify_test))
        .route("/api/internet", get(internet_state).post(internet_set))
        .route("/api/server/restart", post(restart_local_server))
        .route("/api/open-dir", post(open_dir))
        .route("/api/settings/autostart", post(set_autostart))
        .route("/api/settings/window", post(set_window))
        .route("/api/settings/theme", post(set_theme))
        .route("/api/settings/language", post(set_language))
        .route("/lang.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], lanusb_core::i18n::script(lanusb_core::i18n::lang(), "finestra")) }))
        .route("/api/use/{key}", post(start_use).delete(stop_use))
        .route("/api/uses/stop-all", post(stop_all_uses))
        .route("/api/disconnect-all", post(disconnect_all))
        .route("/api/favorites", get(get_favorites).post(set_favorite))
        .route("/api/tell-free", post(tell_free))
        .route("/api/running-programs", get(running_programs))
        .route("/api/hot-folders", get(get_hot_folders).post(set_hot_folder))
        .route("/api/shortcuts", get(get_shortcuts).post(set_shortcuts))
        .route("/api/float", post(open_float))
        .route("/api/received", get(received).post(received_act))
        .route("/api/clip", get(clip_get).put(clip_put))
        .route("/api/qr", post(qr_many))
        .route("/api/desk", get(desk_get).put(desk_put))
        .route("/api/cast", get(cast_get).put(cast_put))
        .route("/api/memory", get(memory_get).put(memory_put).layer(axum::extract::DefaultBodyLimit::max(16 << 20)))
        .route("/api/look", get(look_get).put(look_put))
        .route("/api/backup", get(backup_get).post(backup_post))
        .route("/api/import", get(import_get).post(import_post))
        .route("/api/nettest", post(nettest))
        .route("/api/wake", get(wake_known).post(wake_server))
        .route("/api/stage", post(stage_file))
        .route("/api/stage/{id}", get(staged_info))
        .route("/api/stage/{id}/data", get(staged_data))
        .route("/api/stage/{id}/send", post(staged_send))
        .route("/api/stage/{id}/post", post(staged_post))
        .route("/api/p/{target}/{*rest}", any(proxy).layer(axum::extract::DefaultBodyLimit::max(crate::exchange::MAX_UPLOAD)))
        .route("/ws/{target}/{*rest}", get(ws_proxy))
        .layer(axum::middleware::from_fn(log_operations))
        .layer(axum::middleware::from_fn_with_state(gui.clone(), guard));
    Router::new()
        .route("/", get(index))
        .route("/app.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], APP_JS) }))
        .route("/player.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], PLAYER_JS) }))
        .route("/style.css", get(|| async { ([(header::CONTENT_TYPE, "text/css; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], themed(STYLE, theme())) }))
        .route("/models.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], MODELS_JS) }))
        .route("/live.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], LIVE_JS) }))
        .route("/extra.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], EXTRA_JS) }))
        .route("/tools.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], TOOLS_JS) }))
        .route("/clip.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], CLIP_JS) }))
        .route("/desk.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], DESK_JS) }))
        .route("/cast.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], CAST_JS) }))
        .route("/kit.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], KIT_JS) }))
        .route("/tether.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], TETHER_JS) }))
        .route("/reprint.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], REPRINT_JS) }))
        .route("/serial.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], SERIAL_JS) }))
        .route("/lanchoice.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], LANCHOICE_JS) }))
        .route("/guests.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], GUESTS_JS) }))
        .route("/arrange.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], ARRANGE_JS) }))
        .route("/labels.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], LABELS_JS) }))
        .route("/booth.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], BOOTH_JS) }))
        .route("/gif.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], GIF_JS) }))
        .route("/gallery.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], GALLERY_JS) }))
        .route("/scan.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], SCAN_JS) }))
        .route("/studio.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], STUDIO_JS) }))
        .route("/m3/{file}", get(|Path(file): Path<String>| async move {
            match model_image(&file) {
                Some(b) => ([(header::CONTENT_TYPE, "image/webp"), (header::CACHE_CONTROL, "max-age=3600")], b).into_response(),
                None => StatusCode::NOT_FOUND.into_response(),
            }
        }))
        .route("/boot.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], BOOT_JS) }))
        .route("/icon.svg", get(|| async { ([(header::CONTENT_TYPE, "image/svg+xml")], ICON) }))
        .merge(api)
        .layer(axum::middleware::from_fn(crate::guard::layer))
        .with_state(gui)
}

/// Solo gli script della GUI stessa: un nome di dispositivo o di postazione
/// che riuscisse a finire nella pagina come HTML non può eseguire codice.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob: data:; media-src 'self' blob:; frame-src 'self' blob:; connect-src 'self' ws://127.0.0.1:* ws://localhost:*; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

fn cookie_token(h: &HeaderMap) -> Option<String> {
    h.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| c.trim().strip_prefix(&format!("{COOKIE}=")).map(str::to_string))
}

/// Solo la pagina aperta da LanUSB (chiave) e solo con l'indirizzo locale
/// (niente siti esterni che puntano a 127.0.0.1).
fn allowed(g: &Gui, h: &HeaderMap) -> bool {
    let host_ok = h.get(header::HOST).and_then(|v| v.to_str().ok()).is_some_and(|v| v == format!("127.0.0.1:{}", g.port) || v == format!("localhost:{}", g.port));
    let token = h.get("x-lanusb-gui").and_then(|v| v.to_str().ok()).map(str::to_string).or_else(|| cookie_token(h));
    host_ok && token.as_deref() == Some(g.token.as_str())
}

async fn guard(State(g): State<Arc<Gui>>, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if !allowed(&g, req.headers()) {
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": lanusb_core::tr!("apri LanUSB dal suo collegamento", "open LanUSB from its shortcut") }))).into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
struct IndexQuery {
    t: Option<String>,
    p: Option<String>,
}

async fn index(State(g): State<Arc<Gui>>, headers: HeaderMap, axum::extract::Query(q): axum::extract::Query<IndexQuery>) -> Response {
    if let Some(t) = q.t {
        if t != g.token {
            return (StatusCode::FORBIDDEN, lanusb_core::tr!("Collegamento scaduto: riapri LanUSB.", "Link expired: open LanUSB again.")).into_response();
        }
        // La chiave passa in un cookie e sparisce dall'indirizzo.
        let to = format!("/#/{}", q.p.unwrap_or_default());
        return (
            StatusCode::SEE_OTHER,
            [(header::SET_COOKIE, format!("{COOKIE}={t}; Path=/; HttpOnly; SameSite=Strict")), (header::LOCATION, to)],
        )
            .into_response();
    }
    if !allowed(&g, &headers) {
        return (StatusCode::FORBIDDEN, axum::response::Html(lanusb_core::tr!("<meta charset=utf-8><p style='font-family:sans-serif'>Apri LanUSB dal suo collegamento.</p>", "<meta charset=utf-8><p style='font-family:sans-serif'>Open LanUSB from its shortcut.</p>"))).into_response();
    }
    crate::language::refresh();
    let html = themed(INDEX, theme()).replace("<html lang=\"it\">", &format!("<html lang=\"{}\"{}>", lanusb_core::i18n::lang().code(), if first_opening() { " data-first=\"1\"" } else { "" }));
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store"), (header::CONTENT_SECURITY_POLICY, CSP)], html).into_response()
}

/// Avvio dell'agente in corso (un numero diverso ogni volta) e ultimo per cui
/// si è vista l'apertura animata.
const AGENT_RUN: &str = "agente.avvio";
const OPENED_RUN: &str = "apertura.vista";

/// Da chiamare quando parte l'agente (accensione del PC o programma riaperto
/// dopo «Esci»): la prossima finestra mostra l'apertura animata.
pub fn mark_agent_run() {
    let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default();
    let dir = user_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(AGENT_RUN), format!("{id}-{}", std::process::id()));
}

/// La finestra si apre da zero? No se l'icona nell'area di notifica è rimasta
/// lì e questa finestra è solo richiamata. Senza agente ogni apertura è nuova.
fn first_opening() -> bool {
    fn read(name: &str) -> Option<String> {
        std::fs::read_to_string(user_dir().join(name)).ok()
    }
    if !is_first(crate::single::running("agente"), read(AGENT_RUN).as_deref(), read(OPENED_RUN).as_deref()) {
        return false;
    }
    // L'agente può partire insieme alla finestra: si segna quando c'è.
    std::thread::spawn(|| {
        for _ in 0..40 {
            if crate::single::running("agente") {
                if let Some(run) = read(AGENT_RUN) {
                    let _ = std::fs::write(user_dir().join(OPENED_RUN), run);
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    true
}

fn is_first(agent: bool, run: Option<&str>, seen: Option<&str>) -> bool {
    !agent || run.is_none() || run != seen
}

/// Finestre aperte sull'interfaccia, ciascuna con il suo ultimo segnale.
#[derive(Default)]
struct Windows {
    seen: HashMap<String, Instant>,
    /// Finestre con il loro collegamento aperto: vive di sicuro, anche se il
    /// browser ne ha fermato i timer (nascosta, ridotta a icona).
    open: HashMap<String, u32>,
    ever: bool,
    empty_since: Option<Instant>,
}

impl Windows {
    fn ping(&mut self, id: &str) {
        let id: String = id.chars().take(64).collect();
        self.seen.insert(id, Instant::now());
        self.ever = true;
        self.empty_since = None;
    }

    fn bye(&mut self, id: &str) {
        let id: String = id.chars().take(64).collect();
        let was = self.seen.remove(&id).is_some() | self.open.remove(&id).is_some();
        if was && self.seen.is_empty() && self.open.is_empty() {
            self.empty_since = Some(Instant::now());
        }
    }

    fn connected(&mut self, id: &str) {
        let id: String = id.chars().take(64).collect();
        self.ping(&id);
        *self.open.entry(id).or_default() += 1;
    }

    /// Collegamento caduto senza saluto (browser chiuso di colpo): da qui
    /// valgono i segnali.
    fn dropped(&mut self, id: &str) {
        let id: String = id.chars().take(64).collect();
        let Some(n) = self.open.get_mut(&id) else { return };
        *n -= 1;
        if *n == 0 {
            self.open.remove(&id);
            self.seen.insert(id, Instant::now());
        }
    }

    fn woke(&mut self) {
        self.seen.values_mut().for_each(|t| *t = Instant::now());
    }

    /// Nessuna finestra: chiusa l'ultima (e nessun ricaricamento), nessun
    /// segnale da tutte da molto, o nessuna finestra aperta all'avvio.
    fn gone(&mut self, started: Instant) -> bool {
        self.seen.retain(|_, t| t.elapsed() < NO_WINDOW);
        if !self.ever {
            return started.elapsed() >= FIRST_WINDOW;
        }
        self.open.is_empty() && self.seen.is_empty() && self.empty_since.is_none_or(|t| t.elapsed() >= BYE_GRACE)
    }
}

#[derive(serde::Deserialize, Default)]
struct WindowQuery {
    #[serde(default)]
    w: String,
}

async fn ping(State(g): State<Arc<Gui>>, Query(q): Query<WindowQuery>) -> StatusCode {
    g.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner).ping(&q.w);
    StatusCode::NO_CONTENT
}

/// Collegamento che resta aperto quanto la finestra.
async fn window_line(State(g): State<Arc<Gui>>, Query(q): Query<WindowQuery>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |mut ws| async move {
        let lock = || g.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        lock().connected(&q.w);
        let mut leaving = g.leaving.subscribe();
        loop {
            tokio::select! {
                m = ws.recv() => if !matches!(m, Some(Ok(_))) { break },
                _ = async { let _ = leaving.wait_for(|l| *l).await; } => {
                    let _ = ws.send(axum::extract::ws::Message::Text("close".into())).await;
                    let _ = ws.send(axum::extract::ws::Message::Close(None)).await;
                    break;
                }
            }
        }
        lock().dropped(&q.w);
    })
}

async fn quit_now(State(g): State<Arc<Gui>>) -> StatusCode {
    tracing::info!("chiusura chiesta dall'icona di LanUSB");
    g.leaving.send_replace(true);
    StatusCode::NO_CONTENT
}

/// La finestra si chiude (o si ricarica).
async fn bye(State(g): State<Arc<Gui>>, Query(q): Query<WindowQuery>) -> StatusCode {
    g.windows.lock().unwrap_or_else(std::sync::PoisonError::into_inner).bye(&q.w);
    StatusCode::NO_CONTENT
}

fn fail(code: StatusCode, e: impl std::fmt::Display) -> Response {
    (code, Json(serde_json::json!({ "error": e.to_string() }))).into_response()
}

async fn state(State(g): State<Arc<Gui>>) -> Json<serde_json::Value> {
    let known = g.connector.known();
    let current = g.current.lock().await.as_ref().map(|(_, c)| c.clone());
    // L'identità può nascere dopo l'avvio (primo abbinamento).
    let me_id = if g.me_id.is_empty() { lanusb_core::identity::Identity::load(&g.connector.data_dir).map(|i| i.id()).unwrap_or_default() } else { g.me_id.clone() };
    Json(serde_json::json!({
        "me": { "name": g.connector.client_name, "id": me_id },
        "version": lanusb_core::update::Version::current().to_string(),
        "local_server": g.local.is_some(),
        "current": current,
        "known": known.servers,
        "last_used": known.last_used,
        "hint": g.hint,
        "os": std::env::consts::OS,
        "lang": lanusb_core::i18n::lang().code(),
    }))
}

/// L'agente tiene l'icona nell'area di notifica, le notifiche e le
/// domande (nuovi client, aggiornamenti): se non è partito all'accesso, lo
/// avvia la finestra.
pub fn ensure_agent() {
    crate::closed::came_back();
    if crate::single::running("agente") || crate::config::InstallConfig::load().role.is_none() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let launcher = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
    let launcher = if launcher.exists() { launcher } else { exe };
    #[cfg(target_os = "linux")]
    {
        let ok = std::process::Command::new("systemctl").args(["--user", "start", "lanusb-agent.service"]).status().is_ok_and(|s| s.success());
        std::thread::sleep(Duration::from_secs(2));
        if ok && crate::single::running("agente") {
            tracing::info!("agente avviato (systemd)");
            return;
        }
    }
    let mut c = std::process::Command::new(&launcher);
    c.arg("agent").stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Senza finestra e staccato dalla finestra di LanUSB.
        c.creation_flags(0x0800_0000 | 0x0000_0200);
    }
    match c.spawn() {
        Ok(ch) => tracing::info!("agente non attivo: avviato (PID {})", ch.id()),
        Err(e) => tracing::warn!("agente non avviato: {e}"),
    }
}

/// «Prova notifica» dalla Diagnostica.
/// «Usa internet del server» su questa postazione (proxy di sistema).
async fn internet_state() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "current": crate::internet::sysproxy::current() }))
}

#[derive(serde::Deserialize)]
struct InternetSet {
    on: bool,
}

async fn internet_set(State(g): State<Arc<Gui>>, Json(r): Json<InternetSet>) -> Response {
    let res = if r.on {
        let api = match g.api("s").await {
            Ok(a) => a,
            Err(resp) => return resp,
        };
        let host = api.host();
        // Porta del proxy scelta sul server (dalla 0.3.12; prima fissa).
        let port = match api.forward(Method::GET, "/network", &HeaderMap::new(), axum::body::Bytes::new()).await {
            Ok((r, _)) => r.json::<serde_json::Value>().await.ok().and_then(|v| v["port"].as_u64()).and_then(|p| u16::try_from(p).ok()).unwrap_or(crate::internet::PORT),
            Err(_) => crate::internet::PORT,
        };
        tokio::task::spawn_blocking(move || crate::internet::sysproxy::enable(&host, port)).await.unwrap_or_else(|e| Err(e.to_string()))
    } else {
        tokio::task::spawn_blocking(crate::internet::sysproxy::disable).await.unwrap_or_else(|e| Err(e.to_string()))
    };
    match res {
        Ok(()) => Json(serde_json::json!({ "current": crate::internet::sysproxy::current() })).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Appunti condivisi di questo PC: scelte e come sta andando.
async fn clip_get() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "settings": crate::clip::load(), "state": crate::clip::state(), "agent": crate::single::running("agente") }))
}

async fn clip_put(Json(mut s): Json<crate::clip::Settings>) -> Response {
    s.with.retain(|w| !w.trim().is_empty());
    s.with.truncate(200);
    s.max_mb = s.max_mb.clamp(1, 20_000);
    match crate::clip::save(&s) {
        Ok(()) => Json(s).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// I moduli dei QR di una serie di etichette; `null` per i testi troppo lunghi.
async fn qr_many(Json(texts): Json<Vec<String>>) -> Response {
    if texts.len() > 500 {
        return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("troppi codici insieme", "too many codes at once"));
    }
    let one = |t: &String| {
        let c = qrcode::QrCode::new(t.as_bytes()).ok()?;
        let bits: String = c.to_colors().into_iter().map(|x| if x == qrcode::Color::Dark { '1' } else { '0' }).collect();
        Some(serde_json::json!({ "n": c.width(), "bits": bits }))
    };
    Json(texts.iter().map(one).collect::<Vec<_>>()).into_response()
}

/// Programmi di questo PC da guardare dai telefoni.
async fn cast_get() -> Json<serde_json::Value> {
    let open = tokio::task::spawn_blocking(crate::cast::open_programs).await.unwrap_or_default();
    Json(serde_json::json!({ "settings": crate::cast::load(), "state": crate::cast::state(), "open": open, "agent": crate::single::running("agente"), "unsupported": crate::cast::unsupported() }))
}

async fn cast_put(Json(s): Json<crate::cast::Settings>) -> Response {
    match crate::cast::save(s) {
        Ok(()) => Json(crate::cast::load()).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, &e),
    }
}

async fn desk_get() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "settings": crate::desk::load(), "state": crate::desk::state(), "agent": crate::single::running("agente"), "unsupported": crate::desk::unsupported() }))
}

async fn desk_put(Json(s): Json<crate::desk::Settings>) -> Response {
    match crate::desk::save(s) {
        Ok(()) => Json(crate::desk::load()).into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct LookKey {
    key: String,
}

/// Inquadratura della webcam virtuale di un dispositivo.
/// Quello che la pagina si ricorda (vedi [`crate::guimem`]).
async fn memory_get(State(g): State<Arc<Gui>>) -> Json<std::collections::BTreeMap<String, String>> {
    Json(g.memory.all())
}

async fn memory_put(State(g): State<Arc<Gui>>, Json(set): Json<std::collections::BTreeMap<String, Option<String>>>) -> Result<StatusCode, (StatusCode, String)> {
    tokio::task::spawn_blocking(move || g.memory.change(set))
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r.map_err(|e| e.to_string()))
        .map(|()| StatusCode::NO_CONTENT)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))
}

async fn look_get(Query(q): Query<LookKey>) -> Json<crate::look::Look> {
    Json(crate::look::load(&q.key))
}

async fn look_put(Query(q): Query<LookKey>, Json(l): Json<crate::look::Look>) -> Response {
    match crate::look::save(&q.key, l) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Copie di sicurezza di questo PC, con lo stato di ognuna.
async fn backup_get() -> Json<serde_json::Value> {
    let v: Vec<_> = crate::backup::load().into_iter().map(|b| serde_json::json!({ "status": crate::backup::status(&b.id), "backup": b })).collect();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    // Cartelle che di solito si vogliono al sicuro, quelle che ci sono.
    let ideas: Vec<PathBuf> = ["Documents", "Documenti", "Desktop", "Scrivania", "Pictures", "Immagini"].iter().map(|n| home.join(n)).filter(|p| p.is_dir()).collect();
    Json(serde_json::json!({ "list": v, "ideas": ideas, "agent": crate::single::running("agente") }))
}

#[derive(Deserialize)]
struct BackupReq {
    /// `save`, `run`, `remove`.
    #[serde(rename = "do")]
    what: String,
    #[serde(flatten)]
    b: crate::backup::Backup,
}

async fn backup_post(State(g): State<Arc<Gui>>, Json(r): Json<BackupReq>) -> Response {
    let me = crate::client::default_client_name();
    let done = match r.what.as_str() {
        "remove" => crate::backup::remove(&r.b.id).map(|()| None),
        "run" => crate::backup::load().into_iter().find(|b| b.id == r.b.id).map(Some).ok_or_else(|| lanusb_core::tr!("copia non trovata", "backup not found").into()),
        _ => {
            let server = g.current.lock().await.as_ref().map(|(_, c)| c.addr.clone()).unwrap_or_default();
            let fresh = r.b.id.is_empty();
            crate::backup::save(crate::backup::Backup { server, ..r.b }, &me).map(|b| fresh.then_some(b))
        }
    };
    match done {
        Ok(run) => {
            if let Some(b) = run {
                tokio::spawn(async move { crate::backup::run_now(&b, &me).await });
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

#[derive(Deserialize)]
struct ImportAsk {
    key: String,
    #[serde(default)]
    name: String,
}

/// «Importa foto…»: scelte per un disco e importazione in corso.
async fn import_get(State(g): State<Arc<Gui>>, Query(q): Query<ImportAsk>) -> Json<serde_json::Value> {
    let server = g.current.lock().await.as_ref().map(|(_, c)| c.addr.clone()).unwrap_or_default();
    let one = crate::ingest::load().into_iter().find(|i| i.key == q.key && i.server == server).unwrap_or_else(|| crate::ingest::Import { server, key: q.key, name: q.name, ..Default::default() });
    Json(serde_json::json!({ "settings": one, "status": crate::ingest::status(), "agent": crate::single::running("agente") }))
}

#[derive(Deserialize)]
struct ImportReq {
    /// `save`, `run`, `stop`, `open`.
    #[serde(rename = "do")]
    what: String,
    #[serde(flatten)]
    opts: crate::ingest::Import,
}

async fn import_post(State(g): State<Arc<Gui>>, Json(r): Json<ImportReq>) -> Response {
    let (api, server) = match g.current.lock().await.as_ref() {
        Some((a, c)) => (a.clone(), c.addr.clone()),
        None => return fail(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun server collegato", "no server connected")),
    };
    let opts = crate::ingest::Import { server, ..r.opts };
    match r.what.as_str() {
        "stop" => crate::ingest::stop(),
        "open" => return show_dir(&opts.folder),
        _ => {
            if let Err(e) = crate::ingest::save(opts.clone()) {
                return fail(StatusCode::BAD_REQUEST, e);
            }
            if r.what == "run" {
                if crate::single::running("importa") {
                    return fail(StatusCode::CONFLICT, lanusb_core::tr!("c'è già un'importazione in corso", "an import is already running"));
                }
                let me = crate::client::default_client_name();
                tokio::spawn(async move { crate::ingest::run_now(api, &me, &opts, |_| {}).await });
            }
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Arrivati con «Invia a un PC».
async fn received() -> Json<serde_json::Value> {
    let list: Vec<serde_json::Value> = crate::post::history()
        .into_iter()
        .map(|r| {
            let name = r.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
            serde_json::json!({ "id": r.id, "from": r.from, "at": r.at, "text": r.text, "size": r.size, "name": name, "there": r.path.as_ref().is_some_and(|p| p.exists()), "opens": r.path.as_ref().is_some_and(|p| crate::post::opens_directly(p)) })
        })
        .collect();
    Json(serde_json::json!({ "list": list, "dir": crate::post::inbox_dir(), "agent": crate::single::running("agente") }))
}

#[derive(Deserialize)]
struct ReceivedAct {
    id: String,
    #[serde(rename = "do")]
    what: String,
}

async fn received_act(Json(r): Json<ReceivedAct>) -> Response {
    let done = tokio::task::spawn_blocking(move || {
        if r.what == "forget" {
            crate::post::forget(&r.id);
            return Ok(());
        }
        crate::post::act(&r.id, &r.what)
    })
    .await;
    match done {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => fail(StatusCode::NOT_FOUND, format!("{e:#}")),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Una parte della prova della rete: `link`, `ping`, `down`, `up`. La
/// finestra le chiede una dopo l'altra e intanto le mostra.
async fn nettest(State(g): State<Arc<Gui>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let api = match g.api("s").await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let r = match q.get("phase").map(String::as_str) {
        Some("link") => {
            let host = api.host();
            let l = tokio::task::spawn_blocking(move || {
                let ip = host.trim_matches(['[', ']']).parse().ok().or_else(|| std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 9)).ok()?.next().map(|a| a.ip()));
                ip.map(crate::lan::link_to).unwrap_or_default()
            })
            .await
            .unwrap_or_default();
            Ok(serde_json::json!(l))
        }
        Some("ping") => Ok(serde_json::json!(crate::lan::ping(&api, 60).await)),
        Some("down") => crate::lan::down(&api, 3.0).await.map(|v| serde_json::json!({ "mbit": v })),
        Some("up") => crate::lan::up(&api, 3.0).await.map(|v| serde_json::json!({ "mbit": v })),
        _ => return fail(StatusCode::BAD_REQUEST, "phase"),
    };
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

/// Server abbinati che questo PC sa accendere.
async fn wake_known(State(g): State<Arc<Gui>>) -> Json<serde_json::Value> {
    let book = crate::post::server_macs();
    let k = g.connector.known();
    let list: Vec<serde_json::Value> = k.servers.iter().filter(|s| !book.get(&s.id).is_empty()).map(|s| serde_json::json!({ "id": s.id, "name": s.name, "last": k.last_used.as_deref() == Some(&s.id) })).collect();
    Json(serde_json::json!(list))
}

#[derive(Deserialize)]
struct WakeServer {
    id: String,
}

async fn wake_server(Json(r): Json<WakeServer>) -> Response {
    let macs = crate::post::server_macs().get(&r.id);
    match tokio::task::spawn_blocking(move || crate::lan::wake(&macs)).await {
        Ok(Ok(n)) => Json(serde_json::json!({ "sent": n })).into_response(),
        Ok(Err(e)) => fail(StatusCode::CONFLICT, e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn notify_test() -> Json<serde_json::Value> {
    let note = crate::notify::Note {
        title: lanusb_core::tr!("LanUSB · prova", "LanUSB · test").into(),
        body: lanusb_core::tr!("Le notifiche di LanUSB funzionano.", "LanUSB notifications work.").into(),
        actions: vec![],
    };
    let r = tokio::task::spawn_blocking(move || crate::notify::try_show(&note)).await.unwrap_or_else(|e| Err(e.to_string()));
    let agent = crate::single::running("agente");
    if !agent {
        tokio::task::spawn_blocking(ensure_agent);
    }
    Json(serde_json::json!({ "ok": r.is_ok(), "error": r.err(), "agent": agent }))
}

/// Log di questo PC (fine di ogni file), per il pacchetto diagnostico.
async fn logs() -> impl IntoResponse {
    let text = tokio::task::spawn_blocking(|| crate::logfile::collect(512 * 1024)).await.unwrap_or_default();
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text)
}

#[derive(Deserialize)]
struct LogPackReq {
    #[serde(default)]
    send: bool,
}

/// Pacchetto dei log di tutti i PC: lo prepara il server; questo PC manda
/// subito i suoi (l'agente può essere spento).
async fn log_pack(State(g): State<Arc<Gui>>, Json(r): Json<LogPackReq>) -> Response {
    let (target, api) = match g.api("s").await {
        Ok(a) => ("s", a),
        Err(e) => match g.api("local").await {
            Ok(a) => ("local", a),
            Err(_) => return e,
        },
    };
    let name = crate::client::default_client_name();
    match api.log_pack_start(&name, true, r.send).await {
        Ok(id) => {
            let id2 = id.clone();
            tokio::spawn(async move {
                let l = crate::logpack::collect_here(true).await;
                if let Err(e) = api.log_pack_put(&id2, &name, &l).await {
                    tracing::warn!("log non mandati al server: {e:#}");
                }
            });
            Json(serde_json::json!({ "id": id, "target": target })).into_response()
        }
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

/// Registro del client, ultime 72 ore (gli ultimi 4 MB).
async fn client_log() -> impl IntoResponse {
    let text = tokio::task::spawn_blocking(|| crate::logfile::client_log(4 << 20)).await.unwrap_or_default();
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], text)
}

#[derive(Deserialize)]
struct LogNote {
    level: String,
    text: String,
}

/// Avvisi ed errori comparsi nella finestra (anche quelli di JavaScript).
async fn client_log_note(Json(n): Json<LogNote>) -> StatusCode {
    let text: String = n.text.chars().take(500).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if n.level == "error" {
        tracing::error!("finestra: {text}");
    } else {
        tracing::info!("finestra: {text}");
    }
    StatusCode::NO_CONTENT
}

/// Cosa fa una richiesta della finestra, per il registro. None: segnali
/// continui e letture, che non sono operazioni.
fn operation(method: &axum::http::Method, path: &str) -> Option<String> {
    use axum::http::Method;
    let p = path.strip_prefix("/api/").unwrap_or(path);
    let quiet = ["ping", "bye", "client-log", "memory"].contains(&p) || ["/serial/send", "/video/feedback", "/heartbeat", "/poll"].iter().any(|e| p.ends_with(e));
    let download = method == Method::GET && (p.ends_with("/file") || p.contains("/download"));
    if quiet || (matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) && !download) {
        return None;
    }
    let del = method == Method::DELETE;
    let has = |s: &str| p.contains(s);
    let what = match p {
        _ if p.starts_with("use/") => if del { "rilascia il dispositivo" } else { "usa il dispositivo" },
        "uses/stop-all" | "disconnect-all" => "scollega tutto",
        "connect" => "si collega al server",
        "pair" => "abbinamento al server",
        "forget" => "server dimenticato",
        "favorites" => "preferiti",
        "hot-folders" => "stampa automatica da una cartella",
        "shortcuts" => "scorciatoie",
        "received" => "file ricevuto da un altro PC",
        "nettest" => "prova della rete",
        "wake" => "accensione a distanza",
        "clip" => "appunti condivisi",
        "desk" => "un mouse e una tastiera per più PC",
        "import" => "importazione delle foto",
        "backup" => "copia di sicurezza",
        _ if has("/camera/studio") => "scatto in studio",
        _ if has("/storage/test") => "prova del disco",
        _ if p.ends_with("/serial") => "console seriale",
        _ if has("/prints") => "ristampa",
        _ if has("/guests") => "clienti con il telefono",
        _ if has("/post") && del => "annulla un invio tra PC",
        _ if has("/post") => "invio a un altro PC",
        "logpack" => "crea il pacchetto dei log",
        _ if p.ends_with("/settings") && has("/devices/") => "cambia le impostazioni del dispositivo sul server",
        "doctor/fix" => "riparazione",
        "internet" => "Internet dal server",
        "stage" => "file preparato (stampa o invio)",
        _ if has("/recordings") && download => "scarica una registrazione",
        _ if has("/recordings") && del => "elimina una registrazione",
        _ if has("/recordings") && p.ends_with("/stop") => "ferma la registrazione",
        _ if has("/recordings") => "avvia la registrazione",
        _ if p.ends_with("/video/controls") => "regolazione della webcam",
        _ if p.ends_with("/video/mode") => "modalità della webcam",
        _ if has("/print-queue") => "coda di stampa",
        _ if p.ends_with("/print") => "stampa",
        _ if p.ends_with("/scan") && has("/devices/") => "scansione",
        _ if has("/settings") => "impostazioni",
        _ if download => "scarica un file",
        _ if del => "elimina",
        _ => "operazione",
    };
    Some(format!("{what} · {method} /{p}"))
}

/// Registro del client: ogni operazione chiesta dalla finestra con l'esito
/// e il motivo degli errori. Niente parametri né contenuti (possono avere
/// password o dati personali).
async fn log_operations(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    /// Letture non riuscite (la finestra le ripete ogni pochi secondi): la
    /// stessa si scrive una volta ogni dieci minuti.
    static SEEN: std::sync::Mutex<Option<HashMap<String, Instant>>> = std::sync::Mutex::new(None);
    let op = operation(req.method(), req.uri().path());
    let read = format!("{} {}", req.method(), req.uri().path());
    let quiet = ["/api/ping", "/api/bye", "/api/client-log"].contains(&req.uri().path());
    let start = Instant::now();
    let res = next.run(req).await;
    let (status, ms) = (res.status(), start.elapsed().as_millis());
    if !status.is_client_error() && !status.is_server_error() {
        if let Some(op) = op {
            tracing::info!("{op}: riuscita ({ms} ms)");
        }
        return res;
    }
    let first = op.is_some() || {
        let mut g = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let m = g.get_or_insert_with(HashMap::new);
        m.retain(|_, t| t.elapsed() < Duration::from_secs(600));
        m.insert(format!("{read} {status}"), Instant::now()).is_none()
    };
    if quiet || !first {
        return res;
    }
    // Il motivo sta nel corpo (`{"error": "…"}`), sempre piccolo.
    let small = axum::body::HttpBody::size_hint(res.body()).upper().is_some_and(|n| n <= 64 * 1024);
    let what = op.unwrap_or(read);
    if !small {
        tracing::error!("{what}: errore {} ({ms} ms)", status.as_u16());
        return res;
    }
    let (parts, body) = res.into_parts();
    let bytes = axum::body::to_bytes(body, 64 * 1024).await.unwrap_or_default();
    let why = serde_json::from_slice::<serde_json::Value>(&bytes).ok().and_then(|v| v.get("error")?.as_str().map(str::to_string)).unwrap_or_default();
    let why: String = why.chars().take(400).collect();
    tracing::error!("{what}: errore {} ({ms} ms) {why}", status.as_u16());
    Response::from_parts(parts, axum::body::Body::from(bytes))
}

async fn local_server_alive() -> bool {
    let url = format!("http://127.0.0.1:{}/api/v1/hello?nonce=interfaccia", crate::server_admin::local_control_port());
    match reqwest::Client::builder().timeout(Duration::from_secs(4)).no_proxy().build() {
        Ok(c) => c.get(url).send().await.is_ok_and(|r| r.status().is_success()),
        Err(_) => false,
    }
}

/// Server di questo PC: lo si deve vedere acceso?
fn local_server_expected() -> bool {
    let c = crate::config::InstallConfig::load();
    c.role.as_ref().is_some_and(|r| r.server()) && c.starts_server()
}

/// Avvia il servizio senza chiedere permessi (l'installazione lo consente
/// agli utenti del PC). Se non basta, la finestra propone la riparazione.
fn start_local_service() -> Result<String, String> {
    let (cmd, args): (&str, &[&str]) = if cfg!(windows) {
        ("schtasks", &["/Run", "/TN", "\\LanUSB\\Servizio"])
    } else if cfg!(target_os = "macos") {
        ("launchctl", &["kickstart", "system/local.lanusb.service"])
    } else {
        ("systemctl", &["--no-ask-password", "start", "lanusb.service"])
    };
    let mut c = std::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let start = Instant::now();
    match c.output() {
        Ok(o) => {
            let err = lanusb_core::text::decode(&o.stderr).trim().to_string();
            lanusb_core::backend::log_cmd(&format!("{cmd} {}", args.join(" ")), start.elapsed(), o.status.code(), &err);
            if o.status.success() { Ok(lanusb_core::text::decode(&o.stdout).trim().to_string()) } else { Err(err) }
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Finestra aperta sul server: se il server di questo PC non risponde
/// (crash, spento) lo si riaccende, subito all'apertura e poi ogni minuto.
async fn keep_local_server(g: Arc<Gui>) {
    if !g.connector.local_server {
        return;
    }
    let mut last_try: Option<Instant> = None;
    let mut down = 0u32;
    loop {
        if local_server_expected() && !local_server_alive().await {
            down += 1;
            // Prima volta subito; poi dopo due controlli falliti (il
            // supervisore del servizio può già starlo riavviando).
            if (last_try.is_none() || down >= 2) && last_try.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
                last_try = Some(Instant::now());
                tracing::warn!("il server di questo PC non risponde: provo a riavviarlo");
                match tokio::task::spawn_blocking(start_local_service).await {
                    Ok(Ok(_)) => tracing::info!("richiesta di avvio del server inviata"),
                    Ok(Err(e)) => tracing::warn!("avvio del server non riuscito: {e}"),
                    Err(_) => {}
                }
            }
        } else {
            down = 0;
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

/// «Riavvia il server» dalla finestra: prima senza permessi, poi la
/// finestra può usare la riparazione con i permessi di amministratore.
async fn restart_local_server() -> Json<serde_json::Value> {
    let r = tokio::task::spawn_blocking(start_local_service).await.unwrap_or_else(|e| Err(e.to_string()));
    let mut alive = false;
    if r.is_ok() {
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if local_server_alive().await {
                alive = true;
                break;
            }
        }
    }
    Json(serde_json::json!({ "ok": alive, "error": r.err() }))
}

#[derive(Deserialize)]
struct OpenDir {
    dir: String,
}

/// Apre una cartella del server (pagina «Server») nella sessione
/// dell'utente: il servizio gira fuori dalla sessione e non può farlo.
async fn open_dir(Json(r): Json<OpenDir>) -> Response {
    let dir = match r.dir.as_str() {
        "program" => std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from)),
        "data" => Some(crate::config::data_dir()),
        "logs" => Some(crate::logfile::Kind::Service.dir()),
        "client-logs" => Some(crate::logfile::Kind::Gui.dir()),
        _ => None,
    };
    let Some(dir) = dir.filter(|d| d.is_dir()) else { return fail(StatusCode::NOT_FOUND, lanusb_core::tr!("cartella non trovata", "folder not found")) };
    show_dir(&dir)
}

fn show_dir(dir: &std::path::Path) -> Response {
    let r = if cfg!(windows) {
        std::process::Command::new("explorer").arg(dir).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(dir).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(dir).spawn()
    };
    match r {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    }
}

async fn settings() -> Json<serde_json::Value> {
    let cfg = crate::config::InstallConfig::load();
    Json(serde_json::json!({
        "installed": cfg.role.is_some(),
        "role": cfg.role,
        "theme": theme(),
        "language": crate::language::chosen(),
        "autostart": { "client": cfg.starts_client(), "server": cfg.starts_server() },
        "window": crate::signin::chosen(),
    }))
}

/// Tema scelto su questo PC da questo utente. Server e client hanno ciascuno
/// il suo; di serie si segue Windows (o il sistema che c'è).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Theme {
    #[default]
    Auto,
    Light,
    Dark,
}

fn theme_file() -> PathBuf {
    user_dir().join("theme.json")
}

fn theme() -> Theme {
    std::fs::read(theme_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// I colori scuri stanno nelle regole «prefers-color-scheme: dark», che il
/// browser accende e spegne con il sistema: per un tema fisso la condizione
/// diventa «sempre» o «mai», senza un secondo elenco di colori.
fn themed(text: &str, t: Theme) -> String {
    const DARK: &str = "(prefers-color-scheme: dark)";
    match t {
        Theme::Auto => text.to_string(),
        Theme::Light => text.replace(DARK, "not all"),
        Theme::Dark => text.replace(DARK, "all"),
    }
}

#[derive(Deserialize)]
struct ThemeReq {
    theme: Theme,
}

#[derive(Deserialize)]
struct LanguageReq {
    language: Option<lanusb_core::i18n::Lang>,
}

async fn set_language(Json(r): Json<LanguageReq>) -> Response {
    match crate::language::choose(r.language) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn set_theme(Json(r): Json<ThemeReq>) -> Response {
    let save = || -> std::io::Result<()> {
        std::fs::create_dir_all(user_dir())?;
        lanusb_core::fsutil::write_atomic(&theme_file(), &serde_json::to_vec(&r.theme)?)
    };
    match save() {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct WindowReq {
    on: bool,
}

/// «Apri la finestra di LanUSB all'accesso», per questo utente.
async fn set_window(Json(r): Json<WindowReq>) -> Response {
    match crate::signin::choose(r.on) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct AutostartReq {
    client: bool,
    server: bool,
}

async fn set_autostart(State(g): State<Arc<Gui>>, Json(r): Json<AutostartReq>) -> Response {
    let mode = crate::config::AutoStart::from_flags(r.client, r.server);
    let arg = serde_json::to_value(mode).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let exe = g.exe.clone();
    let since = std::time::SystemTime::now() - Duration::from_secs(1);
    match tokio::task::spawn_blocking(move || run_as_admin(&exe, &["system", "autostart", &arg])).await {
        Ok(Ok(())) => {
            // Salvato, ma qualche pezzo del ruolo nuovo può non essere andato.
            let mut s = settings().await.0;
            s["problems"] = serde_json::json!(crate::doctor::fix_errors_since(since));
            Json(s).into_response()
        }
        Ok(Err(e)) => fail(StatusCode::FORBIDDEN, e),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

/// Esegue LanUSB come amministratore (Windows: richiesta di Controllo
/// account utente; Debian: pkexec; macOS: richiesta della password).
#[derive(serde::Deserialize)]
struct FixReq {
    ids: Vec<String>,
}

/// "Ripara" / "Ripara tutto": esegue le riparazioni (chiedendo
/// l'amministratore una volta sola se serve) e ripete i controlli.
async fn doctor_fix(State(g): State<Arc<Gui>>, Json(r): Json<FixReq>) -> Response {
    use crate::doctor;
    let fixes: Vec<doctor::Fix> = r.ids.iter().filter_map(|id| doctor::fix_info(id)).filter(|f| !f.id.starts_with("page:")).collect();
    if fixes.is_empty() {
        return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("niente da riparare", "nothing to repair"));
    }
    let (admin, user): (Vec<_>, Vec<_>) = fixes.into_iter().partition(|f| f.admin && !doctor::is_admin());
    let exe = g.exe.clone();
    let res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let mut errors = Vec::new();
        if !user.is_empty() {
            let ids = user.iter().map(|f| f.id.as_str()).collect::<Vec<_>>().join(",");
            let mut cmd = std::process::Command::new(&exe);
            cmd.args(["doctor", "--json", "--fix", &ids]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            match cmd.output() {
                Ok(o) if o.status.success() => {}
                Ok(o) => errors.push(lanusb_core::text::decode(&o.stdout).lines().filter(|l| l.starts_with('✗')).collect::<Vec<_>>().join("\n")),
                Err(e) => errors.push(e.to_string()),
            }
        }
        if !admin.is_empty() {
            let ids = admin.iter().map(|f| f.id.as_str()).collect::<Vec<_>>().join(",");
            if let Err(e) = run_as_admin(&exe, &["doctor", "--json", "--fix", &ids]) {
                errors.push(e);
            }
        }
        if errors.is_empty() { Ok(()) } else { Err(errors.join("\n")) }
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let checks = doctor::run_all().await;
    Json(serde_json::json!({ "ok": res.is_ok(), "error": res.err(), "checks": checks })).into_response()
}

fn run_as_admin(exe: &std::path::Path, args: &[&str]) -> Result<(), String> {
    use std::process::Command;
    let denied = || lanusb_core::tr!("servono i permessi di amministratore: richiesta annullata o rifiutata", "administrator rights are needed: the request was cancelled or refused").to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let q = lanusb_core::text::ps_quote;
        let list = args.iter().map(|a| q(a)).collect::<Vec<_>>().join(",");
        let script = format!(
            "try {{ $p = Start-Process -FilePath {} -ArgumentList {} -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop; exit $p.ExitCode }} catch {{ exit 1223 }}",
            q(&exe.to_string_lossy()),
            list
        );
        let since = std::time::SystemTime::now() - Duration::from_secs(1);
        let st = Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).creation_flags(0x0800_0000).status().map_err(|e| e.to_string())?;
        return match st.code() {
            Some(0) => Ok(()),
            Some(1223) => Err(denied()),
            c => Err(crate::doctor::fix_errors_since(since).unwrap_or_else(|| format!("{} ({})", lanusb_core::tr!("operazione non riuscita", "operation failed"), c.unwrap_or(-1)))),
        };
    }
    #[cfg(target_os = "macos")]
    {
        let sh = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
        let line = std::iter::once(sh(&exe.to_string_lossy())).chain(args.iter().map(|a| sh(a))).collect::<Vec<_>>().join(" ");
        let script = format!("do shell script \"{}\" with administrator privileges", line.replace('\\', "\\\\").replace('"', "\\\""));
        let o = Command::new("osascript").args(["-e", &script]).output().map_err(|e| e.to_string())?;
        return if o.status.success() { Ok(()) } else { Err(denied()) };
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let root = Command::new("id").arg("-u").output().is_ok_and(|o| lanusb_core::text::decode(&o.stdout).trim() == "0");
        let o = if root { Command::new(exe).args(args).output() } else { Command::new("pkexec").arg(exe).args(args).output() }.map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                lanusb_core::tr!("manca pkexec (apt install pkexec)", "pkexec is missing (apt install pkexec)").to_string()
            } else {
                e.to_string()
            }
        })?;
        // pkexec: 126 = rifiutato, 127 = annullato.
        return match o.status.code() {
            Some(0) => Ok(()),
            Some(126 | 127) => Err(denied()),
            _ => Err(lanusb_core::text::decode(&o.stderr).trim().to_string()),
        };
    }
    #[allow(unreachable_code)]
    Err(denied())
}

#[derive(Deserialize)]
struct ConnectReq {
    server: Option<String>,
}

impl Gui {
    async fn connect_to(&self, hint: Option<&str>) -> anyhow::Result<Current> {
        let api = self.connector.connect(hint).await?;
        let h = api.hello(None).await?;
        let cur = Current { id: h.id, name: h.name, addr: api.host_port() };
        *self.current.lock().await = Some((api, cur.clone()));
        Ok(cur)
    }

    async fn api(&self, target: &str) -> Result<ApiClient, Response> {
        if target == "local" {
            let Some(l) = &self.local else { return Err(fail(StatusCode::NOT_FOUND, lanusb_core::tr!("questo PC non è un server", "this PC is not a server"))) };
            let port = crate::server_admin::local_control_port();
            let mut g = l.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if g.0 != port {
                if let Ok(a) = ApiClient::new("127.0.0.1") {
                    *g = (port, a);
                }
            }
            return Ok(g.1.clone());
        }
        if let Some((api, _)) = self.current.lock().await.as_ref() {
            return Ok(api.clone());
        }
        let hint = self.hint.clone();
        self.connect_to(hint.as_deref()).await.map_err(|e| fail(StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")))?;
        // «Dimentica» può arrivare nel frattempo da un'altra richiesta.
        self.current.lock().await.as_ref().map(|(a, _)| a.clone()).ok_or_else(|| fail(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun server collegato", "no server connected")))
    }
}

async fn connect(State(g): State<Arc<Gui>>, Json(r): Json<ConnectReq>) -> Response {
    let hint = r.server.or_else(|| g.hint.clone());
    match g.connect_to(hint.as_deref()).await {
        Ok(c) => Json(c).into_response(),
        Err(e) => fail(StatusCode::SERVICE_UNAVAILABLE, format!("{e:#}")),
    }
}

async fn discover(State(g): State<Arc<Gui>>, axum::extract::Query(q): axum::extract::Query<HashMap<String, String>>) -> Json<serde_json::Value> {
    let known = g.connector.known();
    // Porta di ricerca diversa da quella di fabbrica (cambiata sul server).
    let found = match q.get("port").and_then(|p| p.parse::<u16>().ok()).filter(|p| *p >= 1024) {
        Some(p) => crate::discovery::search_on(p, Duration::from_millis(1500)).await,
        None => g.connector.search().await,
    };
    let v: Vec<_> = found
        .iter()
        .filter(|f| f.reply.id != g.me_id)
        .map(|f| serde_json::json!({ "id": f.reply.id, "name": f.reply.name, "addr": f.address(), "version": f.reply.version, "known": known.get(&f.reply.id).is_some() }))
        .collect();
    Json(serde_json::Value::Array(v))
}

#[derive(Deserialize)]
struct PairReq {
    addr: String,
}

async fn pair(State(g): State<Arc<Gui>>, Json(r): Json<PairReq>) -> Response {
    match g.connector.request_pairing(&r.addr).await {
        Ok((h, p)) => Json(serde_json::json!({ "server_id": h.id, "server_name": h.name, "status": p.status, "code": p.code, "name": p.name })).into_response(),
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

async fn forget(State(g): State<Arc<Gui>>, Json(r): Json<ConnectReq>) -> Response {
    let Some(q) = r.server else { return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("quale server?", "which server?")) };
    match g.connector.forget(&q) {
        Ok(k) => {
            let mut cur = g.current.lock().await;
            if cur.as_ref().is_some_and(|(_, c)| c.id == k.id) {
                *cur = None;
            }
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => fail(StatusCode::BAD_REQUEST, format!("{e:#}")),
    }
}

/// Gira la richiesta al principale (`s`) o al servizio di questo PC (`local`).
/// Oltre questa misura un caricamento passa in streaming, senza restare in
/// memoria nella GUI.
const STREAM_FROM: u64 = 8 << 20;

async fn proxy(State(g): State<Arc<Gui>>, Path((target, rest)): Path<(String, String)>, method: Method, uri: Uri, headers: HeaderMap, body: Body) -> Response {
    let api = match g.api(&target).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    // Il percorso com'è arrivato: decodificato, una foto «Chiesa/1.jpg» o
    // «prova #2.jpg» diventerebbe un altro indirizzo.
    let raw = uri.path().splitn(5, '/').nth(4).unwrap_or(&rest);
    let pq = format!("/{raw}{}", uri.query().map(|q| format!("?{q}")).unwrap_or_default());
    let len = headers.get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    // A pezzi (senza lunghezza) o grande: in streaming. Senza corpo
    // (GET, DELETE...) né lunghezza: richiesta normale.
    let chunked = headers.get(header::TRANSFER_ENCODING).is_some();
    let res = if len.map_or(chunked, |l| l > STREAM_FROM) {
        use futures_util::TryStreamExt;
        let stream = body.into_data_stream().map_err(std::io::Error::other);
        api.forward_stream(method, &pq, &headers, stream, len).await.map(|(r, n)| (r, n as usize))
    } else {
        let body = match axum::body::to_bytes(body, crate::exchange::MAX_UPLOAD).await {
            Ok(b) => b,
            Err(e) => return fail(StatusCode::PAYLOAD_TOO_LARGE, e),
        };
        api.forward(method, &pq, &headers, body).await
    };
    match res {
        Ok((r, sent)) => {
            let mut b = Response::builder().status(r.status().as_u16());
            // reqwest scompatta da sé le risposte compresse: la lunghezza
            // del server allora non vale più (e non viene passata).
            for h in [header::CONTENT_TYPE, header::CONTENT_DISPOSITION, header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ACCEPT_RANGES, header::ETAG] {
                if let Some(v) = r.headers().get(&h) {
                    b = b.header(&h, v.as_bytes());
                }
            }
            // Vale anche con i server che non lo dicono da soli.
            b = b.header(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
            if r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_none_or(crate::transfer::may_run) {
                b = b.header(header::CONTENT_SECURITY_POLICY, crate::transfer::LOCKED);
            }
            // Byte del caricamento davvero spediti (dopo la compressione).
            b = b.header("x-lanusb-wire", sent.to_string());
            b.header(header::CACHE_CONTROL, "no-store").body(Body::from_stream(r.bytes_stream())).unwrap_or_else(|e| fail(StatusCode::BAD_GATEWAY, e))
        }
        Err(e) => {
            if target == "s" {
                // Il principale potrebbe aver cambiato indirizzo: alla
                // prossima richiesta lo si cerca di nuovo.
                *g.current.lock().await = None;
            }
            fail(StatusCode::BAD_GATEWAY, lanusb_core::tr!(format!("il server non risponde: {e}"), format!("the server does not answer: {e}")))
        }
    }
}

/// Ponte WebSocket verso il principale (App remote dal vivo).
async fn ws_proxy(State(g): State<Arc<Gui>>, Path((target, rest)): Path<(String, String)>, uri: Uri, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let api = match g.api(&target).await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let pq = format!("/{rest}{}", uri.query().map(|q| format!("?{q}")).unwrap_or_default());
    // La pagina ha subito il suo collegamento; quello con il principale si
    // apre dopo: se non riesce la pagina riceve il motivo (un WebSocket
    // rifiutato non dice perché) invece di restare su «Collegamento…».
    ws.on_upgrade(move |mut local| async move {
        use axum::extract::ws::Message as A;
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as T;
        let remote = match api.ws_connect(&pq).await {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("collegamento con {} non riuscito ({}): {e:#}", api.host_port(), rest.split('?').next().unwrap_or_default());
                let m = serde_json::json!({ "t": "error", "msg": format!("{e:#}") }).to_string();
                let _ = local.send(A::Text(m.into())).await;
                let _ = local.close().await;
                return;
            }
        };
        let (mut lt, mut lr) = local.split();
        let (mut rt, mut rr) = remote.split();
        let down = async {
            while let Some(Ok(m)) = rr.next().await {
                let m = match m {
                    T::Text(t) => A::Text(t.as_str().into()),
                    T::Binary(b) => A::Binary(b),
                    T::Close(_) => break,
                    _ => continue,
                };
                if lt.send(m).await.is_err() {
                    break;
                }
            }
            let _ = lt.close().await;
        };
        let up = async {
            while let Some(Ok(m)) = lr.next().await {
                let m = match m {
                    A::Text(t) => T::text(t.as_str()),
                    A::Binary(b) => T::Binary(b),
                    A::Close(_) => break,
                    _ => continue,
                };
                if rt.send(m).await.is_err() {
                    break;
                }
            }
            let _ = rt.close().await;
        };
        tokio::select! {
            _ = down => {}
            _ = up => {}
        }
    })
}

// ------------------------------------------------------------ USB fisico

#[derive(Deserialize, Default)]
struct UseReq {
    #[serde(default)]
    name: String,
    #[serde(default)]
    urgent: bool,
    #[serde(default)]
    borrow: bool,
}

/// Chiave dell'uso «webcam virtuale» di una webcam (accanto all'uso USB).
const VCAM_PREFIX: &str = "vcam:";
/// Webcam per OBS e programmi di registrazione (`lanusb webcam --serve`).
const OBS_PREFIX: &str = "obs:";
/// Disco in AutoShare collegato come unità di rete (`lanusb drive`).
const DRIVE_PREFIX: &str = "drive:";
/// Audio in rete come microfono virtuale di questo PC (`lanusb audio --to mic`).
const MIC_PREFIX: &str = "mic:";
/// Audio per OBS e VLC, dispositivi senza video (`lanusb audio --serve`).
const AOBS_PREFIX: &str = "aobs:";

async fn start_use(State(g): State<Arc<Gui>>, Path(key): Path<String>, body: Option<Json<UseReq>>) -> Response {
    let r = body.map(|b| b.0).unwrap_or_default();
    let mut uses = g.uses.lock().await;
    if let Some(u) = uses.get_mut(&key) {
        if u.child.try_wait().ok().flatten().is_none() {
            return StatusCode::NO_CONTENT.into_response();
        }
    }
    let server = match g.current.lock().await.as_ref() {
        Some((_, c)) => c.addr.clone(),
        None => return fail(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun server collegato", "no server connected")),
    };
    let mut cmd = tokio::process::Command::new(&g.exe);
    if let Some(dev) = key.strip_prefix(VCAM_PREFIX) {
        // La webcam del principale come «LanUSB Webcam» di questo PC.
        cmd.args(["webcam", dev, "--server", &server, "--to", "virtual"]);
    } else if let Some(dev) = key.strip_prefix(OBS_PREFIX) {
        // Pagina e indirizzo locali da dare a OBS (o VLC, ffmpeg...).
        cmd.args(["webcam", dev, "--server", &server, "--serve"]);
    } else if let Some(dev) = key.strip_prefix(DRIVE_PREFIX) {
        cmd.args(["drive", dev, "--server", &server, "--release-on-stdin-close"]);
    } else if let Some(dev) = key.strip_prefix(MIC_PREFIX) {
        // Chiudendo l'ingresso si toglie anche il microfono virtuale.
        cmd.args(["audio", dev, "--server", &server, "--to", "mic", "--stop-on-stdin-close"]);
    } else if let Some(dev) = key.strip_prefix(AOBS_PREFIX) {
        cmd.args(["audio", dev, "--server", &server, "--serve", "--stop-on-stdin-close"]);
    } else {
        cmd.args(["use", &key, "--server", &server, "--release-on-stdin-close"]);
    }
    let plain = [DRIVE_PREFIX, OBS_PREFIX, MIC_PREFIX, AOBS_PREFIX].iter().any(|p| key.starts_with(p));
    if r.urgent && !plain {
        cmd.arg("--urgent");
    }
    if r.borrow && !plain {
        cmd.arg("--borrow");
    }
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    };
    let log: Arc<Mutex<Vec<String>>> = Arc::default();
    let attached: Arc<std::sync::atomic::AtomicBool> = Arc::default();
    let flow: Arc<std::sync::atomic::AtomicU64> = Arc::default();
    for out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>), child.stderr.take().map(|o| Box::new(o) as Box<dyn tokio::io::AsyncRead + Unpin + Send>)].into_iter().flatten() {
        let (log, attached, flow) = (log.clone(), attached.clone(), flow.clone());
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(out).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                let l = l.trim().to_string();
                if l.is_empty() {
                    continue;
                }
                if let Some(v) = l.strip_prefix(FLOW_LINE) {
                    flow.store(v.parse().unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
                    continue;
                }
                if says_attached(&l) {
                    attached.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                let mut g = log.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                g.push(l);
                if g.len() > 30 {
                    g.remove(0);
                }
            }
        });
    }
    let stdin = child.stdin.take();
    uses.insert(key, UseProc { name: if r.name.is_empty() { "dispositivo".into() } else { r.name }, child, stdin, log, attached, flow });
    StatusCode::NO_CONTENT.into_response()
}

async fn stop_use(State(g): State<Arc<Gui>>, Path(key): Path<String>) -> StatusCode {
    // Fuori dal lucchetto: gli altri dispositivi non aspettano questo.
    let u = g.uses.lock().await.remove(&key);
    if let Some(u) = u {
        finish_use(u, kill_now(&key)).await;
    }
    StatusCode::NO_CONTENT
}

/// Comandi che non hanno niente da rilasciare: si chiudono subito, così la
/// webcam del server si libera senza aspettare (prima «Ferma per OBS»
/// lasciava la webcam accesa per una ventina di secondi).
fn kill_now(key: &str) -> bool {
    [VCAM_PREFIX, OBS_PREFIX, AOBS_PREFIX].iter().any(|p| key.starts_with(p))
}

/// Il comando rilascia e chiude da solo appena gli si chiude l'ingresso: si
/// aspetta poco (la finestra risponde subito) e il resto continua dietro.
async fn finish_use(mut u: UseProc, kill_now: bool) {
    u.stdin = None;
    if kill_now {
        let _ = u.child.kill().await;
        return;
    }
    if tokio::time::timeout(Duration::from_secs(2), u.child.wait()).await.is_err() {
        tokio::spawn(async move {
            if tokio::time::timeout(Duration::from_secs(20), u.child.wait()).await.is_err() {
                tracing::warn!("rilascio di {}: il comando non si chiude, terminato", u.name);
                let _ = u.child.kill().await;
            }
        });
    }
}

async fn stop_all_uses(State(g): State<Arc<Gui>>) -> Json<serde_json::Value> {
    let mut uses = g.uses.lock().await;
    let n = uses.len();
    let mut all: Vec<UseProc> = uses.drain().map(|(_, u)| u).collect();
    drop(uses);
    for u in &mut all {
        u.stdin = None; // ogni comando rilascia e chiude
    }
    futures_util::future::join_all(all.into_iter().map(|u| finish_use(u, false))).await;
    Json(serde_json::json!({ "stopped": n }))
}

/// «Scollega tutto» dalla finestra: preferiti in pausa e dispositivi presi da qui rilasciati.
async fn disconnect_all(State(g): State<Arc<Gui>>) -> Json<serde_json::Value> {
    crate::favorites::set_paused(true);
    stop_all_uses(State(g)).await
}

/// Scorciatoie di questo client (Impostazioni).
async fn get_shortcuts() -> Json<serde_json::Value> {
    Json(serde_json::json!({ "prefs": crate::client_shortcuts::load(), "available": crate::client_shortcuts::available() }))
}

/// Salva e applica subito le scorciatoie; le icone dei programmi remoti si
/// aggiornano dietro (servono i principali).
async fn set_shortcuts(Json(p): Json<crate::client_shortcuts::ShortcutPrefs>) -> Response {
    let p = match crate::client_shortcuts::normalize(p) {
        Ok(p) => p,
        Err(e) => return fail(StatusCode::BAD_REQUEST, e),
    };
    if let Err(e) = crate::client_shortcuts::save(&p) {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, e);
    }
    let errors = tokio::task::spawn_blocking({
        let p = p.clone();
        move || crate::client_shortcuts::apply_local(&p, &crate::client_shortcuts::launcher(), true)
    })
    .await
    .unwrap_or_default();
    for e in &errors {
        tracing::warn!("scorciatoie: {e}");
    }
    tokio::spawn(async {
        for e in crate::client_shortcuts::sync_remote_apps().await {
            tracing::warn!("icone dei programmi remoti: {e}");
        }
    });
    Json(serde_json::json!({ "prefs": p, "errors": errors })).into_response()
}

async fn get_favorites() -> Json<serde_json::Value> {
    let stream = tokio::task::spawn_blocking(crate::stream::status).await.ok();
    Json(serde_json::json!({ "favorites": crate::favorites::load(), "paused": crate::favorites::paused(), "stream": stream, "tell": crate::tellfree::list() }))
}

#[derive(Deserialize)]
struct TellReq {
    key: String,
    on: bool,
}

/// «Avvisami quando si libera».
async fn tell_free(Json(r): Json<TellReq>) -> Response {
    match crate::tellfree::set(&r.key, r.on) {
        Ok(_) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct FavReq {
    key: String,
    #[serde(default)]
    name: String,
    on: bool,
    /// Riprende i preferiti in pausa dopo «Scollega tutto».
    #[serde(default)]
    resume: bool,
    /// Solo durante lo streaming di giochi.
    #[serde(default)]
    stream: bool,
    /// Solo mentre è aperto questo programma.
    #[serde(default)]
    program: String,
    /// Solo in questi orari.
    #[serde(default)]
    hours: Option<crate::favorites::Hours>,
}

/// Programmi aperti adesso, per «Collega quando apro un programma».
async fn running_programs() -> Json<std::collections::BTreeSet<String>> {
    Json(tokio::task::spawn_blocking(|| crate::favorites::running_programs(false)).await.unwrap_or_default())
}

async fn set_favorite(State(g): State<Arc<Gui>>, Json(r): Json<FavReq>) -> Response {
    if r.resume {
        crate::favorites::set_paused(false);
        return StatusCode::NO_CONTENT.into_response();
    }
    let server = match g.current.lock().await.as_ref() {
        Some((_, c)) => c.addr.clone(),
        None => return fail(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun server collegato", "no server connected")),
    };
    use crate::favorites::When;
    let program = crate::favorites::program_name(&r.program);
    let when = match (r.stream, program.is_empty(), &r.hours) {
        (true, ..) => When::Stream,
        (_, false, _) => When::Program,
        (_, _, Some(_)) => When::Hours,
        _ => When::Always,
    };
    match crate::favorites::set(crate::favorites::Favorite { server, key: r.key, name: r.name, when, program, hours: r.hours }, r.on) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct HotQuery {
    #[serde(default)]
    name: String,
}

async fn get_hot_folders(Query(q): Query<HotQuery>) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "folders": crate::hotfolder::load(), "default": crate::hotfolder::default_folder(&q.name) }))
}

#[derive(Deserialize)]
struct HotReq {
    key: String,
    on: bool,
    /// Apre la cartella già accesa invece di cambiarla.
    #[serde(default)]
    open: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    folder: String,
    #[serde(default)]
    copies: u32,
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    fit: Option<lanusb_core::autoshare::print::FitMode>,
}

async fn set_hot_folder(State(g): State<Arc<Gui>>, Json(r): Json<HotReq>) -> Response {
    let server = match g.current.lock().await.as_ref() {
        Some((_, c)) => c.addr.clone(),
        None => return fail(StatusCode::SERVICE_UNAVAILABLE, lanusb_core::tr!("nessun server collegato", "no server connected")),
    };
    if r.open {
        return match crate::hotfolder::load().into_iter().find(|h| h.server == server && h.key == r.key) {
            Some(h) => show_dir(&h.folder),
            None => fail(StatusCode::NOT_FOUND, lanusb_core::tr!("cartella non trovata", "folder not found")),
        };
    }
    if !r.on {
        return match crate::hotfolder::disable(&server, &r.key) {
            Ok(()) => StatusCode::NO_CONTENT.into_response(),
            Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e),
        };
    }
    let h = crate::hotfolder::HotFolder { server, key: r.key, name: r.name, folder: PathBuf::from(r.folder.trim()), copies: r.copies, preset: r.preset.filter(|p| !p.is_empty()), fit: r.fit };
    match crate::hotfolder::enable(h) {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::BAD_REQUEST, e),
    }
}

/// Le righe con cui `lanusb use` dice che il dispositivo è attaccato: le scrive
/// lui e le riconosce la finestra che lo ha avviato, nella stessa lingua.
pub fn said_attached(port: &str) -> String {
    lanusb_core::tr!(format!("Collegato a questo PC (porta virtuale {port}). CTRL+C per rilasciarlo."), format!("Attached to this PC (virtual port {port}). CTRL+C to release it."))
}

pub fn said_local() -> &'static str {
    lanusb_core::tr!("Il dispositivo è collegato a questo PC: lo usa Windows direttamente. CTRL+C per rimetterlo in condivisione.", "The device is plugged into this PC: Windows uses it directly. CTRL+C to share it again.")
}

fn says_attached(l: &str) -> bool {
    let port = said_attached("\u{1}");
    l.starts_with(port.split('\u{1}').next().unwrap_or(&port)) || l == said_local()
}

async fn list_uses(State(g): State<Arc<Gui>>) -> Json<serde_json::Value> {
    let mut uses = g.uses.lock().await;
    let v: Vec<_> = uses
        .iter_mut()
        .map(|(k, u)| {
            let running = u.child.try_wait().ok().flatten().is_none();
            serde_json::json!({ "key": k, "name": u.name, "running": running, "attached": u.attached.load(std::sync::atomic::Ordering::Relaxed), "flow": u.flow.load(std::sync::atomic::Ordering::Relaxed), "log": u.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() })
        })
        .collect();
    Json(serde_json::Value::Array(v))
}

// ------------------------------------------------------------ finestra

/// Browser con la modalità "app" (finestra senza barre).
pub(crate) fn app_browsers() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for base in ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"] {
            if let Some(b) = std::env::var_os(base).map(PathBuf::from) {
                v.push(b.join(r"Microsoft\Edge\Application\msedge.exe"));
                v.push(b.join(r"Google\Chrome\Application\chrome.exe"));
            }
        }
    } else if cfg!(target_os = "macos") {
        v.push(PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"));
        v.push(PathBuf::from("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"));
        v.push(PathBuf::from("/Applications/Chromium.app/Contents/MacOS/Chromium"));
    } else {
        let path = std::env::var_os("PATH").unwrap_or_default();
        for name in ["chromium", "chromium-browser", "google-chrome", "google-chrome-stable", "microsoft-edge", "microsoft-edge-stable"] {
            for d in std::env::split_paths(&path) {
                v.push(d.join(name));
            }
        }
    }
    v.into_iter().filter(|p| p.is_file()).collect()
}

#[derive(Deserialize)]
struct FloatReq {
    /// Pagina da aprire (es. "float/ID/main").
    page: String,
    w: u32,
    h: u32,
    #[serde(default)]
    x: Option<i32>,
    #[serde(default)]
    y: Option<i32>,
}

/// Finestra a sé per un programma remoto (una per ogni sua finestra).
async fn open_float(State(g): State<Arc<Gui>>, Json(r): Json<FloatReq>) -> StatusCode {
    if !r.page.starts_with("float/") || r.page.contains("..") {
        return StatusCode::BAD_REQUEST;
    }
    let url = page_url(g.port, &g.token, Some(&r.page));
    let size = (r.w.clamp(160, 7680), r.h.clamp(100, 4320));
    let pos = r.x.zip(r.y);
    tokio::task::spawn_blocking(move || open_browser_window_at(&url, size, pos));
    StatusCode::NO_CONTENT
}

/// Foto scelte con «Stampa con LanUSB», in attesa di essere stampate.
#[derive(Clone)]
struct Staged {
    files: Vec<PathBuf>,
    sent: Arc<std::sync::atomic::AtomicU64>,
}

impl Staged {
    fn new(files: Vec<PathBuf>) -> Self {
        Self { files, sent: Default::default() }
    }

    /// Nomi per il server: validi su Windows e tutti diversi.
    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for f in &self.files {
            let name = crate::exchange::fix_file_name(&f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            let (stem, ext) = name.rsplit_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((name.clone(), String::new()));
            let mut n = name;
            let mut i = 2;
            while out.iter().any(|o| o.eq_ignore_ascii_case(&n)) {
                n = format!("{stem} ({i}){ext}");
                i += 1;
            }
            out.push(n);
        }
        out
    }
}

#[derive(Deserialize)]
struct StageReq {
    id: String,
    #[serde(default)]
    path: PathBuf,
    /// Più foto (dalla 0.4.4).
    #[serde(default)]
    paths: Vec<PathBuf>,
}

/// Un altro `lanusb gui --print` passa le sue foto a questa istanza.
async fn stage_file(State(g): State<Arc<Gui>>, Json(r): Json<StageReq>) -> StatusCode {
    let files = if r.paths.is_empty() { vec![r.path] } else { r.paths };
    if r.id.is_empty() || !r.id.chars().all(|c| c.is_ascii_alphanumeric()) || !files.iter().all(|f| f.is_file()) {
        return StatusCode::BAD_REQUEST;
    }
    g.staged.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(r.id, Staged::new(files));
    StatusCode::NO_CONTENT
}

fn staged(g: &Gui, id: &str) -> Option<Staged> {
    g.staged.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(id).cloned()
}

async fn staged_info(State(g): State<Arc<Gui>>, Path(id): Path<String>) -> Response {
    let Some(st) = staged(&g, &id) else { return StatusCode::NOT_FOUND.into_response() };
    let files: Vec<serde_json::Value> = st
        .files
        .iter()
        .zip(st.names())
        .map(|(f, name)| serde_json::json!({ "name": name, "size": std::fs::metadata(f).map(|m| m.len()).unwrap_or(0), "printable": lanusb_core::autoshare::print::windows_printable(f) }))
        .collect();
    Json(serde_json::json!({ "files": files, "sent": st.sent.load(std::sync::atomic::Ordering::Relaxed) })).into_response()
}

async fn staged_data(State(g): State<Arc<Gui>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>, headers: HeaderMap) -> Response {
    let n: usize = q.get("n").and_then(|n| n.parse().ok()).unwrap_or(0);
    let Some(f) = staged(&g, &id).and_then(|s| s.files.get(n).cloned()) else { return StatusCode::NOT_FOUND.into_response() };
    let name = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::transfer::serve_file(&f, &name, None, &headers, true).await
}

/// Manda le foto al server, dal disco: la finestra guarda l'avanzamento.
async fn staged_send(State(g): State<Arc<Gui>>, Path(id): Path<String>, Query(q): Query<HashMap<String, String>>) -> Response {
    let Some(st) = staged(&g, &id) else { return StatusCode::NOT_FOUND.into_response() };
    let api = match g.api("s").await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let chunks = q.contains_key("chunks");
    let batch = uuid::Uuid::new_v4().simple().to_string();
    let (names, mut before) = (st.names(), 0u64);
    st.sent.store(0, std::sync::atomic::Ordering::Relaxed);
    for (f, name) in st.files.iter().zip(&names) {
        let r = api.exchange_send(&g.connector.client_name, &batch, name, f, chunks, |n| st.sent.store(before + n, std::sync::atomic::Ordering::Relaxed)).await;
        if let Err(e) = r {
            return fail(StatusCode::BAD_GATEWAY, format!("{name}: {e:#}"));
        }
        before += tokio::fs::metadata(f).await.map(|m| m.len()).unwrap_or(0);
    }
    Json(serde_json::json!({ "names": names, "batch": chunks.then_some(batch) })).into_response()
}

#[derive(Deserialize)]
struct PostTo {
    to: Vec<String>,
}

/// «Invia con LanUSB»: i file scelti vanno agli altri PC, letti dal disco.
async fn staged_post(State(g): State<Arc<Gui>>, Path(id): Path<String>, Json(r): Json<PostTo>) -> Response {
    let Some(st) = staged(&g, &id) else { return StatusCode::NOT_FOUND.into_response() };
    let api = match g.api("s").await {
        Ok(a) => a,
        Err(r) => return r,
    };
    let mut before = 0u64;
    st.sent.store(0, std::sync::atomic::Ordering::Relaxed);
    for f in &st.files {
        let r = api.post_send(&g.connector.client_name, &r.to, Ok(f), |n, _| st.sent.store(before + n, std::sync::atomic::Ordering::Relaxed)).await;
        if let Err(e) = r {
            return fail(StatusCode::BAD_GATEWAY, format!("{}: {e:#}", f.file_name().unwrap_or_default().to_string_lossy()));
        }
        before += tokio::fs::metadata(f).await.map(|m| m.len()).unwrap_or(0);
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Apre `url` in una finestra a sé.
pub fn open_browser_window(url: &str) {
    open_browser_window_at(url, (1280, 820), None)
}

/// Apre `url` in una finestra a sé, grande `size` (pixel dello schermo,
/// scala compresa) e, se indicato, in `pos`.
pub fn open_browser_window_at(url: &str, size: (u32, u32), pos: Option<(i32, i32)>) {
    let profile = instance_file().with_file_name("finestra");
    if let Some(b) = app_browsers().into_iter().next() {
        let mut cmd = std::process::Command::new(b);
        cmd.arg(format!("--app={url}"))
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check"])
            .arg(format!("--window-size={},{}", size.0, size.1));
        if let Some((x, y)) = pos {
            cmd.arg(format!("--window-position={x},{y}"));
        }
        cmd
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        if cmd.spawn().is_ok() {
            return;
        }
    }
    let r = if cfg!(windows) {
        std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if r.is_err() {
        println!("{}", lanusb_core::tr!(format!("Apri nel browser: {url}"), format!("Open in the browser: {url}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_is_shown_once_per_agent_run() {
        assert!(is_first(false, None, None), "programma chiuso del tutto");
        assert!(is_first(false, Some("1"), Some("1")), "chiuso con «Esci», l'agente non c'è più");
        assert!(is_first(true, Some("2"), Some("1")), "PC riacceso");
        assert!(!is_first(true, Some("2"), Some("2")), "finestra solo richiamata");
    }

    #[test]
    fn every_model_has_its_pictures() {
        // Gli stessi nomi di models.js, e immagini WebP vere.
        let names = MODELS_JS.split("const NAMES = '").nth(1).and_then(|t| t.split('\'').next()).unwrap();
        assert_eq!(names.split(' ').collect::<Vec<_>>(), MODELS.iter().map(|m| m.0).collect::<Vec<_>>());
        for (n, still, turn) in MODELS {
            assert!(still.starts_with(b"RIFF") && turn.starts_with(b"RIFF") && turn.len() > still.len(), "{n}");
        }
        assert_eq!(model_image("webcam-giro.webp"), Some(MODELS[6].2));
        assert!(model_image("../app.js").is_none());
    }

    #[test]
    fn interface_stays_while_a_window_is_open() {
        let started = Instant::now();
        let mut w = Windows::default();
        assert!(!w.gone(started), "all'avvio si aspetta la prima finestra");
        w.ping("a");
        w.ping("b");
        // Una finestra chiusa, l'altra (anche se nascosta e lenta) resta.
        w.bye("a");
        assert!(!w.gone(started));
        // Chiusa anche l'ultima: si aspetta un eventuale ricaricamento.
        w.bye("b");
        assert!(!w.gone(started));
        w.empty_since = Some(Instant::now() - BYE_GRACE);
        assert!(w.gone(started));
        // Ricaricata in tempo: resta aperta.
        w.ping("c");
        assert!(!w.gone(started));
        // Nessun segnale da tutte da troppo: si chiude.
        w.seen.insert("c".into(), Instant::now() - NO_WINDOW);
        assert!(w.gone(started));
        // PC tornato dalla sospensione: i segnali vecchi non contano.
        w.ping("d");
        w.seen.insert("d".into(), Instant::now() - NO_WINDOW);
        w.woke();
        assert!(!w.gone(started));
        // Timer fermi ma collegamento aperto: la finestra c'è.
        w.connected("d");
        w.seen.insert("d".into(), Instant::now() - NO_WINDOW);
        assert!(!w.gone(started));
        // Browser caduto senza saluto: si aspetta, poi si chiude.
        w.dropped("d");
        assert!(!w.gone(started));
        w.seen.insert("d".into(), Instant::now() - NO_WINDOW);
        assert!(w.gone(started));
        // Chiusa salutando: il collegamento che cade dopo non la riapre.
        w.connected("e");
        w.bye("e");
        w.dropped("e");
        w.empty_since = Some(Instant::now() - BYE_GRACE);
        assert!(w.gone(started));
    }
}
