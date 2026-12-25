//! API locale di automazione della postazione: Home Assistant, script,
//! Stream Deck, il server MCP (`lanusb mcp`).
//!
//! La apre l'agente di LanUSB solo se serve ([`Config::wanted`]): il primo
//! `lanusb automation` o `lanusb mcp` la accende. Ascolta su
//! 127.0.0.1, porta 7344 (o la prima libera dopo, se sullo stesso PC ci
//! sono più utenti); con `lanusb automation --lan on` anche dalla rete, per
//! un Home Assistant su un altro PC. Ogni richiesta deve portare il token:
//! `Authorization: Bearer <token>` (lo mostra `lanusb automation`).
//!
//! | Metodo e percorso        | Cosa fa |
//! |--------------------------|---------|
//! | `GET /api/v1/status`     | versione, dispositivi collegati, preferiti, streaming |
//! | `GET /api/v1/devices`    | dispositivi del server (`?server=`) |
//! | `GET /api/v1/favorites`  | preferiti |
//! | `POST /api/v1/favorites` | `{"device","on","stream_only","server"}` |
//! | `POST /api/v1/connect`   | `{"device","server"}`: collega in USB fisico |
//! | `POST /api/v1/disconnect`| `{"device","server"}` oppure `{"all":true}` |
//! | `POST /api/v1/stream`    | `{"active":true,"provider":"apollo","minutes":240}` |

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::sync::Mutex;

/// Impostazioni dell'API (file `automation.json` nella cartella utente).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Config {
    pub token: String,
    /// Ascolta anche dalla rete (non solo da questo PC).
    #[serde(default)]
    pub lan: bool,
    /// Porta in uso, scritta dall'agente (per `lanusb mcp` e i comandi).
    #[serde(default)]
    pub port: Option<u16>,
    /// Accesa o spenta da chi la usa; `None` = mai chiesta (dalla 0.4.13).
    #[serde(default)]
    pub on: Option<bool>,
    /// Prima della 0.4.13 partiva sempre: da quando si aspetta una richiesta.
    #[serde(default)]
    pub since: Option<u64>,
}

/// Chi non dà segni di vita per tanto tempo non la usa.
const TRIAL: u64 = 30 * 86_400;

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Config {
    /// Un server fermo che nessuno chiama non vale la pena: si apre se
    /// qualcuno l'ha accesa. Chi arriva da una versione vecchia, dove partiva
    /// sempre, la tiene per un mese; una richiesta valida la conferma.
    fn wanted(&self, now: u64) -> bool {
        self.token.len() >= 32 && self.on.unwrap_or(self.lan || (self.port.is_some() && self.since.is_none_or(|s| now < s + TRIAL)))
    }
}

pub fn config_file() -> PathBuf {
    crate::gui::user_dir().join("automation.json")
}

pub fn load() -> Config {
    load_from(&config_file())
}

fn load_from(p: &Path) -> Config {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(c: &Config) -> std::io::Result<()> {
    save_to(&config_file(), c)
}

fn save_to(p: &Path, c: &Config) -> std::io::Result<()> {
    lanusb_core::fsutil::write_atomic(p, &serde_json::to_vec_pretty(c).unwrap_or_default())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn new_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

/// Le impostazioni, con un token nuovo se non c'era.
pub fn ensure() -> std::io::Result<Config> {
    let mut c = load();
    if c.token.len() < 32 {
        c.token = new_token();
        save(&c)?;
    }
    Ok(c)
}

// ------------------------------------------------------------ servizio

struct Use {
    child: tokio::process::Child,
    stdin: Option<tokio::process::ChildStdin>,
    name: String,
    since: SystemTime,
}

struct Api {
    token: String,
    exe: PathBuf,
    client_name: String,
    uses: Uses,
    /// Da confermare alla prima richiesta valida.
    trial: std::sync::atomic::AtomicBool,
}

type Uses = Arc<Mutex<BTreeMap<(String, String), Use>>>;

/// Nell'agente: apre e chiude l'API secondo le impostazioni, entro pochi
/// secondi da quando cambiano.
pub async fn run(exe: PathBuf, client_name: String) {
    let uses = Uses::default();
    let mut live: Option<(String, bool, tokio::task::JoinHandle<()>)> = None;
    let mut told = false;
    loop {
        let c = load();
        let want = c.wanted(now());
        if live.as_ref().is_some_and(|(t, lan, _)| !want || *t != c.token || *lan != c.lan) {
            if let Some((_, _, t)) = live.take() {
                t.abort();
                let _ = t.await;
                tracing::info!("API di automazione chiusa");
            }
        }
        if want && live.is_none() {
            match serve(c, exe.clone(), client_name.clone(), uses.clone()).await {
                Ok((c, t)) => {
                    tracing::info!("API di automazione sulla porta {}", c.port.unwrap_or_default());
                    (live, told) = (Some((c.token, c.lan, t)), false);
                }
                Err(e) if !told => {
                    told = true;
                    tracing::warn!("API di automazione non avviata: {e:#}");
                }
                Err(_) => {}
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    }
}

async fn serve(mut cfg: Config, exe: PathBuf, client_name: String, uses: Uses) -> anyhow::Result<(Config, tokio::task::JoinHandle<()>)> {
    let ip = if cfg.lan { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) };
    let mut listener = None;
    for port in lanusb_core::AUTOMATION_PORT..lanusb_core::AUTOMATION_PORT + 20 {
        if let Ok(l) = tokio::net::TcpListener::bind(SocketAddr::new(ip, port)).await {
            listener = Some(l);
            break;
        }
    }
    let listener = listener.ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("nessuna porta libera per l'API di automazione", "no free port for the automation API")))?;
    cfg.port = Some(listener.local_addr()?.port());
    if cfg.on.is_none() {
        cfg.since = cfg.since.or(Some(now()));
    }
    save(&cfg)?;
    let api = Arc::new(Api { token: cfg.token.clone(), exe, client_name, uses, trial: cfg.on.is_none().into() });
    let task = tokio::spawn(async move {
        let _ = axum::serve(crate::net::quick(listener), router(api)).await;
    });
    Ok((cfg, task))
}

fn router(api: Arc<Api>) -> Router {
    Router::new()
        .route("/api/v1/status", get(status))
        .route("/api/v1/devices", get(devices))
        .route("/api/v1/favorites", get(favorites).post(set_favorite))
        .route("/api/v1/connect", post(connect))
        .route("/api/v1/disconnect", post(disconnect))
        .route("/api/v1/stream", get(stream).post(set_stream))
        .route("/api/v1/printer", get(printer))
        .route("/api/v1/camera", post(camera))
        .layer(axum::middleware::from_fn(crate::guard::layer))
        .with_state(api)
}

fn authorized(api: &Api, h: &HeaderMap) -> bool {
    let Some(v) = h.get(axum::http::header::AUTHORIZATION).and_then(|v| v.to_str().ok()) else { return false };
    let Some(t) = v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")) else { return false };
    // Confronto a tempo costante.
    let good = t.len() == api.token.len() && t.bytes().zip(api.token.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0;
    if good && api.trial.swap(false, std::sync::atomic::Ordering::Relaxed) {
        // Qualcuno la usa davvero: resta accesa.
        let mut c = load();
        if c.on.is_none() && c.token == api.token {
            c.on = Some(true);
            let _ = save(&c);
        }
    }
    good
}

fn err(code: StatusCode, msg: impl std::fmt::Display) -> Response {
    (code, Json(serde_json::json!({ "error": msg.to_string() }))).into_response()
}

macro_rules! check {
    ($api:expr, $h:expr) => {
        if !authorized(&$api, &$h) {
            return err(StatusCode::UNAUTHORIZED, lanusb_core::tr!("token mancante o sbagliato", "missing or wrong token"));
        }
    };
}

#[derive(Serialize)]
struct UseView {
    server: String,
    key: String,
    name: String,
    /// "api" o "favorite".
    source: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    since: Option<String>,
}

async fn status(State(api): State<Arc<Api>>, h: HeaderMap) -> Response {
    check!(api, h);
    let mut uses = api.uses.lock().await;
    // Comandi finiti da soli (dispositivo passato ad altri, server spento).
    uses.retain(|_, u| u.child.try_wait().ok().flatten().is_none());
    let mut list: Vec<UseView> = uses
        .iter()
        .map(|((s, k), u)| UseView {
            server: s.clone(),
            key: k.clone(),
            name: u.name.clone(),
            source: "api",
            since: u.since.duration_since(SystemTime::UNIX_EPOCH).ok().map(|d| lanusb_core::time::rfc3339(d.as_secs())),
        })
        .collect();
    drop(uses);
    let favs = crate::favorites::load();
    for (s, k) in crate::favorites::connected() {
        let name = favs.iter().find(|f| f.server == s && f.key == k).map(|f| f.name.clone()).unwrap_or_default();
        list.push(UseView { server: s, key: k, name, source: "favorite", since: None });
    }
    let stream = tokio::task::spawn_blocking(crate::stream::status).await.ok();
    Json(serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "client": api.client_name,
        "connected_count": list.len(),
        "connected": list,
        "favorites_count": favs.len(),
        "favorites_paused": crate::favorites::paused(),
        "stream": stream,
    }))
    .into_response()
}

#[derive(Deserialize)]
struct ServerQ {
    #[serde(default)]
    server: Option<String>,
}

async fn devices(State(api): State<Arc<Api>>, h: HeaderMap, Query(q): Query<ServerQ>) -> Response {
    check!(api, h);
    let r = async {
        let c = crate::net::Connector::system().connect(q.server.as_deref()).await?;
        anyhow::Ok(serde_json::json!({ "server": c.host(), "devices": c.devices().await? }))
    }
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

/// Server e dispositivo da nome, parte del nome o chiave.
async fn resolve(server: Option<&str>, device: &str) -> anyhow::Result<(String, lanusb_core::api::DeviceView)> {
    let c = crate::net::Connector::system().connect(server).await?;
    let devs = c.devices().await?;
    let d = crate::client::find_device(&devs, device)?.clone();
    Ok((c.host(), d))
}

async fn favorites(State(api): State<Arc<Api>>, h: HeaderMap) -> Response {
    check!(api, h);
    Json(serde_json::json!({ "favorites": crate::favorites::load(), "paused": crate::favorites::paused() })).into_response()
}

#[derive(Deserialize)]
struct FavReq {
    device: String,
    #[serde(default = "yes")]
    on: bool,
    #[serde(default)]
    stream_only: bool,
    #[serde(default)]
    server: Option<String>,
}

fn yes() -> bool {
    true
}

async fn set_favorite(State(api): State<Arc<Api>>, h: HeaderMap, Json(r): Json<FavReq>) -> Response {
    check!(api, h);
    let (server, d) = match resolve(r.server.as_deref(), &r.device).await {
        Ok(x) => x,
        Err(e) => return err(StatusCode::NOT_FOUND, format!("{e:#}")),
    };
    let when = if r.stream_only { crate::favorites::When::Stream } else { crate::favorites::When::Always };
    match crate::favorites::set(crate::favorites::Favorite { server, key: d.key.0.clone(), name: d.name.clone(), when, program: String::new(), hours: None }, r.on) {
        Ok(()) => Json(serde_json::json!({ "favorites": crate::favorites::load() })).into_response(),
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

#[derive(Deserialize)]
struct DevReq {
    #[serde(default)]
    device: Option<String>,
    #[serde(default)]
    server: Option<String>,
    #[serde(default)]
    all: bool,
}

async fn connect(State(api): State<Arc<Api>>, h: HeaderMap, Json(r): Json<DevReq>) -> Response {
    check!(api, h);
    let Some(device) = r.device else { return err(StatusCode::BAD_REQUEST, lanusb_core::tr!("manca «device»", "“device” is missing")) };
    let (server, d) = match resolve(r.server.as_deref(), &device).await {
        Ok(x) => x,
        Err(e) => return err(StatusCode::NOT_FOUND, format!("{e:#}")),
    };
    let k = (server.clone(), d.key.0.clone());
    let mut uses = api.uses.lock().await;
    if let Some(u) = uses.get_mut(&k) {
        if u.child.try_wait().ok().flatten().is_none() {
            return (StatusCode::OK, Json(serde_json::json!({ "key": d.key.0, "name": d.name, "already": true }))).into_response();
        }
    }
    match crate::favorites::spawn_use(&api.exe, &server, &d.key.0, &api.client_name) {
        Ok((child, stdin)) => {
            uses.insert(k, Use { child, stdin, name: d.name.clone(), since: SystemTime::now() });
            (StatusCode::ACCEPTED, Json(serde_json::json!({ "key": d.key.0, "name": d.name, "server": server }))).into_response()
        }
        Err(e) => err(StatusCode::INTERNAL_SERVER_ERROR, e),
    }
}

async fn disconnect(State(api): State<Arc<Api>>, h: HeaderMap, Json(r): Json<DevReq>) -> Response {
    check!(api, h);
    let mut stopped: Vec<Use> = Vec::new();
    let mut gui = 0;
    {
        let mut uses = api.uses.lock().await;
        if r.all {
            stopped.extend(std::mem::take(&mut *uses).into_values());
        } else if let Some(q) = r.device.as_deref() {
            let ql = q.to_lowercase();
            let keys: Vec<_> = uses.iter().filter(|((s, k), u)| r.server.as_deref().is_none_or(|x| x == s) && (k == q || u.name.to_lowercase().contains(&ql))).map(|(k, _)| k.clone()).collect();
            for k in keys {
                if let Some(u) = uses.remove(&k) {
                    stopped.push(u);
                }
            }
        } else {
            return err(StatusCode::BAD_REQUEST, lanusb_core::tr!("indica «device» oppure «all»", "give “device” or “all”"));
        }
    }
    if r.all {
        gui = crate::favorites::disconnect_all().await;
    }
    let n = stopped.len();
    for u in stopped {
        crate::favorites::stop_use(u.child, u.stdin).await;
    }
    Json(serde_json::json!({ "stopped": n + gui, "favorites_paused": crate::favorites::paused() })).into_response()
}

async fn stream(State(api): State<Arc<Api>>, h: HeaderMap) -> Response {
    check!(api, h);
    Json(tokio::task::spawn_blocking(crate::stream::status).await.ok()).into_response()
}

#[derive(Deserialize)]
struct StreamReq {
    active: bool,
    #[serde(default)]
    provider: String,
    #[serde(default)]
    minutes: Option<u64>,
}

async fn set_stream(State(api): State<Arc<Api>>, h: HeaderMap, Json(r): Json<StreamReq>) -> Response {
    check!(api, h);
    if r.active {
        if let Err(e) = crate::stream::set_manual(&r.provider, r.minutes) {
            return err(StatusCode::INTERNAL_SERVER_ERROR, e);
        }
    } else {
        crate::stream::clear_manual();
    }
    Json(tokio::task::spawn_blocking(crate::stream::status).await.ok()).into_response()
}

#[derive(Deserialize)]
struct DevQ {
    device: String,
    #[serde(default)]
    server: Option<String>,
}

/// Stampante del server: stato, materiali e avvisi.
async fn printer(State(api): State<Arc<Api>>, h: HeaderMap, Query(q): Query<DevQ>) -> Response {
    check!(api, h);
    let r = async {
        let c = crate::net::Connector::system().connect(q.server.as_deref()).await?;
        let d = crate::client::find_device(&c.devices().await?, &q.device)?.clone();
        let st = c.printer_supplies(&d.key.0).await?;
        let alerts = serde_json::from_value::<Vec<String>>(st["reasons"].clone()).unwrap_or_default();
        anyhow::Ok(serde_json::json!({ "key": d.key.0, "name": d.name, "status": st, "needs_attention": !alerts.iter().all(|r| r.ends_with("-report")) }))
    }
    .await;
    match r {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

#[derive(Deserialize)]
struct CameraReq {
    device: String,
    #[serde(default)]
    server: Option<String>,
    /// «list» (predefinito), «shoot», «new» (scarica le foto non ancora
    /// scaricate) oppure «settings».
    #[serde(default)]
    action: String,
    /// Con «settings»: impostazioni da cambiare (`{"iso": "400"}`).
    #[serde(default)]
    changes: BTreeMap<String, String>,
}

/// Cartella dove l'API salva le foto scattate: Immagini/LanUSB.
fn photo_dir() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    home.join("Pictures").join("LanUSB")
}

/// Fotocamera del server: elenco delle foto o scatto (salvato su questo PC).
async fn camera(State(api): State<Arc<Api>>, h: HeaderMap, Json(r): Json<CameraReq>) -> Response {
    check!(api, h);
    let res = async {
        let c = crate::net::Connector::system().connect(r.server.as_deref()).await?;
        let d = crate::client::find_device(&c.devices().await?, &r.device)?.clone();
        match r.action.as_str() {
            "" | "list" => {
                let info = c.camera_info(&d.key.0, &api.client_name).await?;
                anyhow::Ok(serde_json::json!({ "key": d.key.0, "name": d.name, "camera": info }))
            }
            "shoot" => {
                let (data, name) = c.camera_capture(&d.key.0, &api.client_name).await?;
                let dir = photo_dir();
                tokio::fs::create_dir_all(&dir).await?;
                let path = dir.join(crate::format::safe_file_name(&name));
                tokio::fs::write(&path, &data).await?;
                anyhow::Ok(serde_json::json!({ "key": d.key.0, "name": d.name, "saved": path, "bytes": data.len() }))
            }
            "new" => {
                let info = c.camera_info(&d.key.0, &api.client_name).await?;
                let dir = photo_dir();
                tokio::fs::create_dir_all(&dir).await?;
                let mut saved = Vec::new();
                for f in crate::camera::missing_in(&info.files, &dir) {
                    let path = dir.join(crate::format::safe_file_name(&f.name));
                    c.camera_get(&d.key.0, &api.client_name, &f.path, &path).await?;
                    saved.push(path);
                }
                anyhow::Ok(serde_json::json!({ "key": d.key.0, "name": d.name, "folder": dir, "saved": saved }))
            }
            "settings" => {
                let list = if r.changes.is_empty() { c.camera_settings(&d.key.0, &api.client_name).await? } else { c.camera_set_settings(&d.key.0, &api.client_name, &r.changes).await? };
                anyhow::Ok(serde_json::json!({ "key": d.key.0, "name": d.name, "settings": list }))
            }
            other => anyhow::bail!("{}: {other}", lanusb_core::tr!("azione sconosciuta (list, shoot, new o settings)", "unknown action (list, shoot, new or settings)")),
        }
    }
    .await;
    match res {
        Ok(v) => Json(v).into_response(),
        Err(e) => err(StatusCode::BAD_GATEWAY, format!("{e:#}")),
    }
}

// ------------------------------------------------------------ cliente

/// Chiamata all'API dell'agente di questo PC (per `lanusb mcp`).
pub async fn call(method: reqwest::Method, path: &str, body: Option<serde_json::Value>) -> anyhow::Result<serde_json::Value> {
    let mut c = load();
    if c.on != Some(true) {
        // Prima volta: si accende, e l'agente la apre entro pochi secondi.
        c = ensure()?;
        (c.on, c.port) = (Some(true), None);
        save(&c)?;
        for _ in 0..40 {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            c = load();
            if c.port.is_some() {
                break;
            }
        }
    }
    let port = c.port.ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("LanUSB non è in esecuzione su questo PC (l'agente parte all'accesso)", "LanUSB is not running on this PC (the agent starts at sign-in)")))?;
    let mut req = reqwest::Client::new().request(method, format!("http://127.0.0.1:{port}{path}")).bearer_auth(&c.token).timeout(std::time::Duration::from_secs(60));
    if let Some(b) = body {
        req = req.json(&b);
    }
    let r = req.send().await.map_err(|_| anyhow::anyhow!(lanusb_core::tr!("LanUSB non risponde su questo PC: è in esecuzione?", "LanUSB does not answer on this PC: is it running?")))?;
    let ok = r.status().is_success();
    let v: serde_json::Value = r.json().await.unwrap_or(serde_json::Value::Null);
    if !ok {
        anyhow::bail!("{}", v["error"].as_str().unwrap_or("errore"));
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("a.json");
        assert_eq!(load_from(&p), Config::default());
        let c = Config { token: new_token(), lan: true, port: Some(7344), ..Default::default() };
        assert_eq!(c.token.len(), 64);
        save_to(&p, &c).unwrap();
        assert_eq!(load_from(&p), c);
    }

    #[test]
    fn it_opens_only_if_somebody_uses_it() {
        let c = |on, port, since| Config { token: new_token(), on, port, since, ..Default::default() };
        assert!(!Config::default().wanted(0), "installazione nuova");
        assert!(!c(None, None, None).wanted(0));
        assert!(c(Some(true), None, None).wanted(0) && !c(Some(false), Some(7344), None).wanted(0));
        // Da una versione vecchia: un mese per farsi viva.
        assert!(c(None, Some(7344), None).wanted(9) && c(None, Some(7344), Some(9)).wanted(9 + TRIAL - 1));
        assert!(!c(None, Some(7344), Some(9)).wanted(9 + TRIAL));
        assert!(Config { lan: true, ..c(None, None, None) }.wanted(0));
    }

    #[tokio::test]
    async fn token_is_required() {
        let api = Arc::new(Api { token: "x".repeat(64), exe: PathBuf::from("lanusb"), client_name: "pc".into(), uses: Uses::default(), trial: false.into() });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, router(api)).await.unwrap() });
        let c = reqwest::Client::new();
        let get = |auth: Option<String>| {
            let mut r = c.get(format!("{base}/api/v1/favorites"));
            if let Some(a) = auth {
                r = r.header("authorization", a);
            }
            r.send()
        };
        assert_eq!(get(None).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        assert_eq!(get(Some("Bearer sbagliato".into())).await.unwrap().status(), StatusCode::UNAUTHORIZED);
        let good = format!("Bearer {}", "x".repeat(64));
        assert_eq!(get(Some(good.clone())).await.unwrap().status(), StatusCode::OK);
        // Senza dispositivo: richiesta sbagliata (e nessun programma avviato).
        let r = c.post(format!("{base}/api/v1/disconnect")).header("authorization", &good).json(&serde_json::json!({})).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }
}
