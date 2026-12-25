//! Pagina per telefoni e tablet (dalla 0.4), solo in rete locale.
//!
//! Un telefono apre `http://<server>:7340/m/` (o il QR code mostrato nella
//! finestra del server), sceglie un nome e chiede l'accesso: compare un codice
//! di 4 cifre sul telefono e sul server, dove lo si approva (sempre o come
//! ospite per qualche ora). Da lì il telefono ha un cookie che vale solo per
//! la pagina, i file condivisi e i flussi dal vivo, nient'altro dell'API.
//!
//! Dalla pagina si può:
//! - scambiare file ad alta velocità con il server e le postazioni (cartella
//!   «Condivisi» del server, caricamenti a blocchi riprendibili);
//! - guardare le webcam e ascoltare i microfoni condivisi dal server;
//! - mandare fotocamera e microfono del telefono: diventano una webcam e un
//!   microfono del server, che le postazioni usano come quelli USB (anche
//!   come webcam e microfono virtuali di Windows). Serve l'HTTPS della porta
//!   7346 (vedi [`tls`]).

mod choice;
mod combinati;
mod excel;
pub mod guests;
pub mod hotspot;
pub mod negozio;
mod ordine;
mod posti;
mod registro;
mod ritocco;
pub mod tablets;
pub mod tls;

use crate::server::{AuthClient, Server};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use bytes::Bytes;
use lanusb_core::api::{ApiError, DeviceView};
use lanusb_core::arbiter::Snapshot;
use lanusb_core::model::{DeviceKey, DeviceKind, Mode};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast;

/// Cookie del telefono: `id.token`.
pub const COOKIE: &str = "lanusb_m";
/// Richieste in attesa al massimo (le più vecchie di un'ora si scordano).
const MAX_PENDING: usize = 20;
const PENDING_TTL: u64 = 3600;
/// Blocco di caricamento più grande accettato.
pub const MAX_CHUNK: usize = 64 * 1024 * 1024;
/// Cartella dei file condivisi, nella cartella dei dati del server.
pub const SHARED_DIR: &str = "condivisi";
/// Estensione dei caricamenti non finiti.
const PART: &str = ".lanusb-part";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Approved,
    Rejected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Record {
    id: String,
    name: String,
    status: Status,
    code: String,
    token_hash: String,
    created: u64,
    #[serde(default)]
    last_seen: u64,
    #[serde(default)]
    last_ip: Option<String>,
    /// Ospite: accesso fino a questo momento (secondi Unix).
    #[serde(default)]
    expires: Option<u64>,
    #[serde(default)]
    agent: String,
}

/// Telefono o tablet come lo vede la finestra del server.
#[derive(Debug, Clone, Serialize)]
pub struct PhoneView {
    pub id: String,
    pub name: String,
    pub status: Status,
    pub code: String,
    pub created: u64,
    pub last_seen: u64,
    pub last_ip: Option<String>,
    pub expires: Option<u64>,
    pub agent: String,
    /// Fotocamera o microfono che sta mandando adesso.
    pub live: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveKind {
    Video,
    Audio,
}

struct Live {
    owner: String,
    owner_name: String,
    kind: LiveKind,
    tx: Arc<broadcast::Sender<Bytes>>,
    rate: u32,
}

pub struct Portal {
    path: PathBuf,
    files: PathBuf,
    phones: Mutex<Vec<Record>>,
    live: Mutex<BTreeMap<String, Live>>,
    tls: std::sync::OnceLock<Arc<tls::Tls>>,
    /// HTTPS solo quando serve: si può, qualcuno l'ha chiesto, la sveglia.
    https: (AtomicBool, AtomicBool, tokio::sync::Notify),
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn random_bytes(b: &mut [u8]) {
    use ring::rand::SecureRandom;
    ring::rand::SystemRandom::new().fill(b).expect("generatore casuale del sistema");
}

pub(crate) fn free_space(p: &FsPath) -> Option<u64> {
    crate::storage::space(p).map(|x| x.1)
}

fn random_hex(n: usize) -> String {
    let mut b = vec![0u8; n];
    random_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn hash(token: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes()).as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

/// Confronto a tempo costante.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Valore del cookie del telefono nelle intestazioni.
pub fn cookie(h: &HeaderMap) -> Option<(String, String)> {
    for v in h.get_all(axum::http::header::COOKIE) {
        let Ok(v) = v.to_str() else { continue };
        for part in v.split(';') {
            if let Some((k, val)) = part.trim().split_once('=') {
                if k == COOKIE {
                    if let Some((id, tok)) = val.split_once('.') {
                        return Some((id.to_string(), tok.to_string()));
                    }
                }
            }
        }
    }
    None
}

/// Percorsi dell'API che un telefono può usare.
pub fn phone_path(path: &str) -> bool {
    if path.starts_with("/api/v1/m/") {
        return true;
    }
    if let Some(rest) = path.strip_prefix("/api/v1/devices/") {
        if let Some((_, tail)) = rest.split_once('/') {
            return matches!(tail, "video" | "video/feedback" | "audio" | "snapshot");
        }
    }
    false
}

/// Nome di un file condiviso accettabile (niente cartelle né nomi nascosti).
pub fn safe_name(name: &str) -> Option<String> {
    let n = name.trim();
    if n.is_empty() || n.len() > 200 || n.starts_with('.') || n.ends_with(PART) || n.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) {
        return None;
    }
    let up = n.to_ascii_uppercase();
    let stem = up.split('.').next().unwrap_or("");
    if ["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"].contains(&stem) {
        return None;
    }
    Some(n.to_string())
}

impl Portal {
    pub fn new(data_dir: &FsPath) -> Arc<Self> {
        let path = data_dir.join("portal-devices.json");
        let phones = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Self { path, files: data_dir.join(SHARED_DIR), phones: Mutex::new(phones), live: Mutex::default(), tls: Default::default(), https: Default::default() })
    }

    pub fn files_dir(&self) -> &FsPath {
        &self.files
    }

    pub fn https_can(&self) {
        self.https.0.store(true, Ordering::Relaxed);
    }

    pub fn https_failed(&self) {
        self.https.0.store(false, Ordering::Relaxed);
    }

    /// Aspetta che ci sia un motivo per aprire l'HTTPS: un telefono già
    /// collegato, o la pagina dei telefoni aperta da qualcuno.
    pub async fn https_wanted(&self) {
        while lock(&self.phones).is_empty() && !self.https.1.load(Ordering::Relaxed) {
            self.https.2.notified().await;
        }
    }

    /// L'HTTPS serve adesso: lo apre, se non c'è, e aspetta un momento.
    pub async fn https_ready(&self) {
        self.https.1.store(true, Ordering::Relaxed);
        self.https.2.notify_one();
        for _ in 0..150 {
            if self.tls.get().is_some() || !self.https.0.load(Ordering::Relaxed) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    pub fn set_tls(&self, t: Arc<tls::Tls>) {
        let _ = self.tls.set(t);
    }

    pub fn tls(&self) -> Option<&Arc<tls::Tls>> {
        self.tls.get()
    }

    fn save(&self, list: &[Record]) {
        match serde_json::to_vec_pretty(list) {
            Ok(b) => {
                if let Err(e) = lanusb_core::fsutil::write_atomic(&self.path, &b) {
                    tracing::warn!("telefoni autorizzati non salvati: {e}");
                }
            }
            Err(e) => tracing::warn!("telefoni autorizzati non salvati: {e}"),
        }
    }

    /// Nome non usato da altri telefoni («iPhone», «iPhone 2»…): serve per
    /// mandare qualcosa a quello giusto.
    fn unique(list: &[Record], me: &str, name: &str) -> String {
        let used = |n: &str| list.iter().any(|r| r.id != me && r.name.to_lowercase() == n.to_lowercase());
        std::iter::once(name.to_string()).chain((2..).map(|i| format!("{name} {i}"))).find(|n| !used(n)).unwrap_or_default()
    }

    /// Nome di un telefono per la posta: con il simbolo, così non si
    /// confonde con un PC che si chiama uguale.
    fn mail_name(name: &str) -> String {
        format!("{name} 📱")
    }

    /// Telefoni autorizzati a cui si può mandare qualcosa.
    pub fn mail_names(&self) -> Vec<String> {
        let t = now();
        lock(&self.phones).iter().filter(|r| r.status == Status::Approved && r.expires.is_none_or(|e| e > t)).map(|r| Self::mail_name(&r.name)).collect()
    }

    /// Nuova richiesta di accesso: dà il valore del cookie.
    pub fn pair(&self, name: &str, agent: &str, ip: IpAddr) -> Result<(PhoneView, String), String> {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
        if name.is_empty() {
            return Err(lanusb_core::tr!("scegli un nome per questo telefono", "choose a name for this phone").into());
        }
        let t = now();
        let mut g = lock(&self.phones);
        g.retain(|r| r.status != Status::Pending || t.saturating_sub(r.created) < PENDING_TTL);
        if g.iter().filter(|r| r.status == Status::Pending).count() >= MAX_PENDING {
            return Err(lanusb_core::tr!("troppe richieste in attesa: riprova più tardi", "too many pending requests: try again later").into());
        }
        let name = Self::unique(&g, "", &name);
        let token = random_hex(32);
        let mut n = [0u8; 2];
        random_bytes(&mut n);
        let rec = Record {
            id: random_hex(6),
            name,
            status: Status::Pending,
            code: format!("{:04}", u16::from_le_bytes(n) % 10000),
            token_hash: hash(&token),
            created: t,
            last_seen: t,
            last_ip: Some(ip.to_string()),
            expires: None,
            agent: agent.chars().take(160).collect(),
        };
        let cookie = format!("{}.{}", rec.id, token);
        let view = self.view(&rec);
        g.push(rec);
        self.save(&g);
        tracing::info!("pagina telefoni: richiesta di accesso da «{}» ({ip}), codice {}", view.name, view.code);
        Ok((view, cookie))
    }

    fn find(&self, h: &HeaderMap) -> Option<Record> {
        let (id, tok) = cookie(h)?;
        let g = lock(&self.phones);
        g.iter().find(|r| r.id == id && same(&r.token_hash, &hash(&tok))).cloned()
    }

    /// Il telefono di queste intestazioni, qualunque sia il suo stato.
    pub fn me(&self, h: &HeaderMap) -> Option<PhoneView> {
        self.find(h).map(|r| self.view(&r))
    }

    /// È l'identificativo dato da [`Self::check`] a un telefono autorizzato, non quello di un PC.
    pub fn is_phone(&self, id: &str) -> bool {
        id.strip_prefix("m:").is_some_and(|id| lock(&self.phones).iter().any(|r| r.id == id && r.status == Status::Approved))
    }

    /// Telefono approvato (e non scaduto) di queste intestazioni.
    pub fn check(&self, h: &HeaderMap, ip: IpAddr) -> Option<AuthClient> {
        let (id, tok) = cookie(h)?;
        let t = now();
        let mut g = lock(&self.phones);
        let r = g.iter_mut().find(|r| r.id == id && same(&r.token_hash, &hash(&tok)))?;
        if r.status != Status::Approved || r.expires.is_some_and(|e| e <= t) {
            return None;
        }
        let ip = ip.to_string();
        // Ultimo contatto: su disco al più ogni 10 minuti.
        let dirty = t.saturating_sub(r.last_seen) >= 600 || r.last_ip.as_deref() != Some(ip.as_str());
        r.last_seen = t;
        r.last_ip = Some(ip);
        let who = AuthClient { id: format!("m:{}", r.id), name: r.name.clone() };
        if dirty {
            self.save(&g);
        }
        Some(who)
    }

    fn view(&self, r: &Record) -> PhoneView {
        let live = lock(&self.live).iter().filter(|(_, l)| l.owner == r.id).map(|(k, _)| k.clone()).collect();
        PhoneView {
            id: r.id.clone(),
            name: r.name.clone(),
            status: r.status,
            code: r.code.clone(),
            created: r.created,
            last_seen: r.last_seen,
            last_ip: r.last_ip.clone(),
            expires: r.expires,
            agent: r.agent.clone(),
            live,
        }
    }

    pub fn list(&self) -> Vec<PhoneView> {
        let t = now();
        let mut g = lock(&self.phones);
        let before = g.len();
        g.retain(|r| (r.status != Status::Pending || t.saturating_sub(r.created) < PENDING_TTL) && r.expires.is_none_or(|e| e + 86_400 > t));
        if g.len() != before {
            self.save(&g);
        }
        let list: Vec<Record> = g.clone();
        drop(g);
        list.iter().map(|r| self.view(r)).collect()
    }

    pub fn pending(&self) -> usize {
        let t = now();
        lock(&self.phones).iter().filter(|r| r.status == Status::Pending && t.saturating_sub(r.created) < PENDING_TTL).count()
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Record)) -> bool {
        let mut g = lock(&self.phones);
        let Some(r) = g.iter_mut().find(|r| r.id == id) else { return false };
        f(r);
        self.save(&g);
        true
    }

    /// Approva: per sempre o come ospite per `hours` ore.
    pub fn approve(&self, id: &str, hours: Option<u32>) -> bool {
        let exp = hours.filter(|h| *h > 0).map(|h| now() + h as u64 * 3600);
        self.update(id, |r| {
            r.status = Status::Approved;
            r.expires = exp;
        })
    }

    pub fn reject(&self, id: &str) -> bool {
        let ok = self.update(id, |r| r.status = Status::Rejected);
        self.stop_live(id);
        ok
    }

    pub fn rename(&self, id: &str, name: &str) -> bool {
        let name: String = name.trim().chars().filter(|c| !c.is_control()).take(40).collect();
        let name = Self::unique(&lock(&self.phones), id, &name);
        !name.is_empty() && self.update(id, |r| r.name = name)
    }

    pub fn remove(&self, id: &str) -> bool {
        let mut g = lock(&self.phones);
        let before = g.len();
        g.retain(|r| r.id != id);
        let ok = g.len() != before;
        if ok {
            self.save(&g);
        }
        drop(g);
        self.stop_live(id);
        ok
    }

    fn stop_live(&self, id: &str) {
        lock(&self.live).retain(|_, l| l.owner != id);
    }

    // ------------------------------------------------- flussi dal vivo

    /// Nuovo flusso dal telefono `owner`: rimpiazza quello di prima.
    fn start_live(&self, owner: &AuthClient, kind: LiveKind, rate: u32) -> (String, Arc<broadcast::Sender<Bytes>>) {
        let id = owner.id.trim_start_matches("m:");
        let key = format!("tel-{id}-{}", if kind == LiveKind::Video { "cam" } else { "mic" });
        let (tx, _) = broadcast::channel(if kind == LiveKind::Video { 8 } else { 64 });
        let tx = Arc::new(tx);
        lock(&self.live).insert(key.clone(), Live { owner: id.to_string(), owner_name: owner.name.clone(), kind, tx: tx.clone(), rate });
        (key, tx)
    }

    fn end_live(&self, key: &str, tx: &Arc<broadcast::Sender<Bytes>>) {
        let mut g = lock(&self.live);
        if g.get(key).is_some_and(|l| Arc::ptr_eq(&l.tx, tx)) {
            g.remove(key);
        }
    }

    fn still_live(&self, key: &str, tx: &Arc<broadcast::Sender<Bytes>>) -> bool {
        lock(&self.live).get(key).is_some_and(|l| Arc::ptr_eq(&l.tx, tx))
    }

    /// Fotocamera di un telefono, per il flusso video del server.
    pub fn video_feed(&self, key: &str) -> Option<crate::video::Feed> {
        lock(&self.live).get(key).filter(|l| l.kind == LiveKind::Video).map(|l| crate::video::Feed(Arc::downgrade(&l.tx)))
    }

    /// Microfono di un telefono: canale e frequenza dei campioni.
    pub fn audio_feed(&self, key: &str) -> Option<(crate::video::Feed, u32)> {
        lock(&self.live).get(key).filter(|l| l.kind == LiveKind::Audio).map(|l| (crate::video::Feed(Arc::downgrade(&l.tx)), l.rate))
    }

    pub fn is_live_key(key: &str) -> bool {
        key.starts_with("tel-")
    }

    /// Fotocamere e microfoni dei telefoni come dispositivi del server.
    pub fn device_views(&self) -> Vec<DeviceView> {
        lock(&self.live)
            .iter()
            .map(|(k, l)| {
                let (kind, what, service) = match l.kind {
                    LiveKind::Video => (DeviceKind::Webcam, lanusb_core::tr!("Fotocamera", "Camera"), "video"),
                    LiveKind::Audio => (DeviceKind::Audio, lanusb_core::tr!("Microfono", "Microphone"), "audio"),
                };
                let name = format!("{what} – {}", l.owner_name);
                DeviceView {
                    key: DeviceKey(k.clone()),
                    busid: String::new(),
                    name: name.clone(),
                    description: name,
                    kind,
                    kind_reason: lanusb_core::tr!("telefono o tablet (pagina web)", "phone or tablet (web page)").into(),
                    mode: Mode::AutoShare,
                    online: true,
                    attached_client: None,
                    printer_queue: None,
                    state: Snapshot { mode: Mode::AutoShare, holder: None, queue: Vec::new(), shared_busy: false, shared_paused: false },
                    vid: None,
                    pid: None,
                    serial: None,
                    services: vec![service.into()],
                    functions: Vec::new(),
                    special: None,
                    usage: Default::default(),
                    image: None,
                    group: None,
                    note: None,
                    hours: None,
                    closed: false,
                }
            })
            .collect()
    }

    pub fn live_list(&self) -> Vec<serde_json::Value> {
        lock(&self.live)
            .iter()
            .map(|(k, l)| serde_json::json!({ "key": k, "kind": l.kind, "owner": l.owner, "name": l.owner_name, "rate": l.rate }))
            .collect()
    }
}

// ------------------------------------------------------------- pagina

const INDEX: &str = include_str!("../../portal/index.html");
const APP_JS: &str = include_str!("../../portal/portal.js");
const DOC_JS: &str = include_str!("../../portal/doc.js");
const APP_CSS: &str = include_str!("../../portal/portal.css");
const GUEST: &str = include_str!("../../portal/guest.html");
const GUEST_JS: &str = include_str!("../../portal/guest.js");
const GUEST_CSS: &str = include_str!("../../portal/guest.css");
const TABLET: &str = include_str!("../../portal/tablet.html");
const TABLET_JS: &str = include_str!("../../portal/tablet.js");
const TABLET_CSS: &str = include_str!("../../portal/tablet.css");
const MANIFEST: &str = include_str!("../../portal/manifest.webmanifest");
const ICON: &str = include_str!("../../portal/icon.svg");

mod files {
    use axum::response::{IntoResponse, Response};
    pub fn page(ct: &'static str, body: &'static str) -> Response {
        (
            [
                (axum::http::header::CONTENT_TYPE, ct),
                (axum::http::header::CACHE_CONTROL, "no-cache"),
                (axum::http::header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (axum::http::header::REFERRER_POLICY, "no-referrer"),
            ],
            body,
        )
            .into_response()
    }
    pub fn html(body: &'static str) -> Response {
        let mut r = page("text/html; charset=utf-8", body);
        r.headers_mut().insert(axum::http::header::X_FRAME_OPTIONS, axum::http::HeaderValue::from_static("DENY"));
        r.headers_mut().insert(
            axum::http::header::CONTENT_SECURITY_POLICY,
            axum::http::HeaderValue::from_static("default-src 'self'; img-src 'self' blob: data:; media-src 'self' blob:; connect-src 'self' ws: wss:; style-src 'self'; script-src 'self'; frame-ancestors 'none'"),
        );
        r
    }
}

/// La pagina di un cliente: il codice nell'indirizzo lo legge lei.
fn guest_pages() -> axum::Router<Arc<Server>> {
    use axum::routing::get;
    use files::{html, page};
    axum::Router::new()
        .route("/c/{id}", get(|| async { html(GUEST) }))
        .route("/m/portal.css", get(|| async { page("text/css; charset=utf-8", APP_CSS) }))
        .route("/m/icon.svg", get(|| async { page("image/svg+xml", ICON) }))
        .route("/m/guest.js", get(|| async { page("text/javascript; charset=utf-8", GUEST_JS) }))
        .route("/m/guest.css", get(|| async { page("text/css; charset=utf-8", GUEST_CSS) }))
}

#[derive(Deserialize)]
struct LangQuery {
    /// Scelta a mano, sul tablet del negozio.
    #[serde(default)]
    l: String,
}

/// I testi nella lingua del telefono (`Accept-Language`, vedi `language`).
async fn lang_js(h: axum::http::HeaderMap, Query(q): Query<LangQuery>) -> axum::response::Response {
    use axum::response::IntoResponse;
    use lanusb_core::i18n::Lang;
    let l = Lang::accepted(&q.l).or_else(|| h.get(axum::http::header::ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).map(|v| Lang::accepted(v).unwrap_or(Lang::En))).unwrap_or_else(lanusb_core::i18n::lang);
    ([(axum::http::header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (axum::http::header::CACHE_CONTROL, "no-cache"), (axum::http::header::VARY, "accept-language")], lanusb_core::i18n::script(l, "telefono")).into_response()
}

/// Pagine aperte a tutti (la pagina stessa chiede poi l'accesso).
pub fn static_routes(enabled: bool) -> axum::Router<Arc<Server>> {
    use axum::routing::get;
    use files::{html, page};
    if !enabled {
        return axum::Router::new();
    }
    guest_pages()
        .route("/m", get(|| async { axum::response::Redirect::permanent("/m/") }))
        .route(
            "/m/",
            get(|| async { html(INDEX) }),
        )
        .route("/m/lang.js", get(lang_js))
        .route("/t/{id}", get(|| async { html(TABLET) }))
        .route("/m/tablet.js", get(|| async { page("text/javascript; charset=utf-8", TABLET_JS) }))
        .route("/m/tablet.css", get(|| async { page("text/css; charset=utf-8", TABLET_CSS) }))
        .route("/m/portal.js", get(|| async { page("text/javascript; charset=utf-8", APP_JS) }))
        .route("/m/manifest.webmanifest", get(|| async { page("application/manifest+json", MANIFEST) }))
        .route("/m/doc.js", get(|| async { page("text/javascript; charset=utf-8", DOC_JS) }))
        .route("/m/ca.crt", get(ca_cert))
}

async fn ca_cert(State(s): State<Arc<Server>>) -> Response {
    if s.portal_enabled() {
        s.portal().https_ready().await;
    }
    match s.portal().tls() {
        Some(t) => (
            [
                (axum::http::header::CONTENT_TYPE, "application/x-x509-ca-cert".to_string()),
                (axum::http::header::CONTENT_DISPOSITION, format!("attachment; filename=\"LanUSB-{}.crt\"", sanitize_file(&s.name()))),
            ],
            t.ca_pem().to_string(),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "HTTPS spento").into_response(),
    }
}

fn sanitize_file(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

/// Percorsi dell'API del portale (dietro al controllo dell'accesso).
pub fn api_routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{delete, get, post};
    axum::Router::new()
        .merge(guests::routes())
        .merge(tablets::routes())
        .merge(negozio::routes())
        .merge(ordine::routes())
        .merge(choice::routes())
        .route("/api/v1/m/pair", post(pair))
        .route("/api/v1/m/me", get(me))
        .route("/api/v1/m/logout", post(logout))
        .route("/api/v1/m/sources", get(sources))
        .route("/api/v1/m/state", get(state))
        .route("/api/v1/m/studio", get(studio))
        .route("/api/v1/m/studio/{name}", get(studio_photo).put(studio_pick))
        .route("/api/v1/m/files", get(files_list))
        .route("/api/v1/m/files/{name}", get(file_get).put(file_put).delete(file_delete).layer(axum::extract::DefaultBodyLimit::max(MAX_CHUNK + 4096)))
        .route("/api/v1/m/post", get(post_get).post(post_new))
        .route("/api/v1/m/post/{id}", axum::routing::put(post_put).layer(axum::extract::DefaultBodyLimit::max(MAX_CHUNK + 4096)))
        .route("/api/v1/m/post/{id}/file", get(post_file))
        .route("/api/v1/m/post/{id}/done", post(post_done))
        .route("/api/v1/m/clip", post(clip_send).layer(axum::extract::DefaultBodyLimit::max(MAX_CLIP)))
        .route("/api/v1/m/clip/image", get(clip_image))
        .route("/api/v1/m/desk", get(desk_get).post(desk_post).delete(desk_stop))
        .route("/api/v1/m/print/{key}", post(print).layer(axum::extract::DefaultBodyLimit::max(MAX_PHOTO)))
        .route("/api/v1/m/jobs/{id}", get(job))
        .route("/api/v1/m/live/video", get(live_video))
        .route("/api/v1/m/live/audio", get(live_audio))
        // Solo dalla finestra del server.
        .route("/api/v1/m/info", get(admin_info))
        .route("/api/v1/m/qr", get(admin_qr))
        .route("/api/v1/m/devices", get(admin_list))
        .route("/api/v1/m/devices/{id}", delete(admin_remove))
        .route("/api/v1/m/devices/{id}/approve", post(admin_approve))
        .route("/api/v1/m/devices/{id}/reject", post(admin_reject))
        .route("/api/v1/m/devices/{id}/rename", post(admin_rename))
}

type ApiErr = (StatusCode, Json<ApiError>);

fn fail(code: StatusCode, msg: impl Into<String>) -> ApiErr {
    (code, Json(ApiError { error: msg.into() }))
}

fn disabled() -> ApiErr {
    fail(StatusCode::NOT_FOUND, lanusb_core::tr!("la pagina per telefoni e tablet è spenta nelle impostazioni del server", "the phone and tablet page is off in the server settings"))
}

#[derive(Deserialize)]
struct PairBody {
    name: String,
}

async fn pair(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, headers: HeaderMap, Json(b): Json<PairBody>) -> Response {
    if !s.portal_enabled() {
        return disabled().into_response();
    }
    // Solo dalla rete locale (o VPN privata): niente pagine da fuori.
    if !local_ip(addr.ip()) {
        return fail(StatusCode::FORBIDDEN, lanusb_core::tr!("solo dalla rete locale", "local network only")).into_response();
    }
    let agent = headers.get(axum::http::header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    match s.portal().pair(&b.name, &short_agent(agent), addr.ip()) {
        Ok((view, cookie)) => {
            let set = format!("{COOKIE}={cookie}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000");
            ([(axum::http::header::SET_COOKIE, set)], Json(view)).into_response()
        }
        Err(e) => fail(StatusCode::TOO_MANY_REQUESTS, e).into_response(),
    }
}

/// Rete locale, Tailscale o VPN privata.
pub fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_private() || a.is_loopback() || a.is_link_local() || (a.octets()[0] == 100 && (64..128).contains(&a.octets()[1])),
        IpAddr::V6(a) => a.is_loopback() || (a.segments()[0] & 0xfe00) == 0xfc00 || (a.segments()[0] & 0xffc0) == 0xfe80 || a.to_ipv4_mapped().is_some_and(|v| local_ip(IpAddr::V4(v))),
    }
}

/// Modello del telefono dall'intestazione del browser («iPhone», «Android 14; Pixel 8»).
fn short_agent(ua: &str) -> String {
    if let Some(i) = ua.find('(') {
        if let Some(j) = ua[i..].find(')') {
            let inner = &ua[i + 1..i + j];
            let parts: Vec<String> = inner
                .split(';')
                .map(str::trim)
                .filter(|p| !p.is_empty() && *p != "Linux" && *p != "U" && *p != "K" && !p.starts_with("wv"))
                .map(|p| match p.find("OS ") {
                    // «CPU iPhone OS 17_0 like Mac OS X» → «OS 17.0»
                    Some(k) if p.starts_with("CPU ") => p[k..].trim_end_matches(" like Mac OS X").replace('_', "."),
                    _ => p.to_string(),
                })
                .collect();
            return parts.into_iter().take(2).collect::<Vec<_>>().join(" · ");
        }
    }
    ua.chars().take(40).collect()
}

async fn me(State(s): State<Arc<Server>>, headers: HeaderMap) -> Response {
    if !s.portal_enabled() {
        return disabled().into_response();
    }
    s.portal().https_ready().await;
    let https = s.portal().tls().map(|_| s.portal_https_port());
    let fp = s.portal().tls().map(|t| t.ca_fingerprint());
    match s.portal().me(&headers) {
        Some(v) => Json(serde_json::json!({ "phone": v, "server": s.name(), "https_port": https, "ca_fingerprint": fp, "max_chunk": MAX_CHUNK })).into_response(),
        None => Json(serde_json::json!({ "phone": null, "server": s.name(), "https_port": https, "ca_fingerprint": fp, "max_chunk": MAX_CHUNK })).into_response(),
    }
}

async fn logout(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Response {
    if let Some(w) = phone(&who) {
        forget(&s, &w);
    }
    ([(axum::http::header::SET_COOKIE, format!("{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"))], StatusCode::NO_CONTENT).into_response()
}

/// Toglie il telefono e quello che lo aspettava.
fn forget(s: &Server, id: &str) {
    let name = s.portal().list().into_iter().find(|p| p.id == id).map(|p| Portal::mail_name(&p.name));
    s.portal().remove(id);
    if let Some(n) = name {
        s.post().drop_person(&n);
        s.clip().drop_phone(&n);
        s.desk().drop_phone(&n);
    }
}

/// Id del telefono della richiesta, se è un telefono.
fn phone(who: &Option<axum::Extension<AuthClient>>) -> Option<String> {
    who.as_ref().and_then(|w| w.0.id.strip_prefix("m:").map(str::to_string))
}

async fn sources(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Json<serde_json::Value> {
    let me = who.as_ref().map(|w| w.0.name.clone());
    let mut v = s.portal_sources(me.as_deref());
    v["studio"] = me.and_then(|m| s.portal_studio(&m)).map(|x| x.1).into();
    Json(v)
}

/// Chi usa cosa, per la pagina «Guarda» (dalla 0.4.5).
async fn state(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Json<Vec<serde_json::Value>> {
    let me = who.map(|w| w.0.name.clone());
    Json(s.portal_status(me.as_deref()))
}

#[derive(Deserialize, Default)]
struct StudioQuery {
    #[serde(default)]
    rev: u64,
    #[serde(default)]
    wait: u64,
    #[serde(default)]
    thumb: u8,
}

/// Le foto dello scatto in studio (dalla 0.4.4): il cliente le guarda su un
/// tablet mentre si scatta e sceglie quelle che vuole.
async fn studio(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<StudioQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (_, me) = mailbox(&who)?;
    let Some((key, name)) = s.portal_studio(&me) else { return Ok(Json(serde_json::json!({ "on": false }))) };
    let p = s.tether().page(&key, q.rev, std::time::Duration::from_secs(q.wait.min(25))).await;
    Ok(Json(serde_json::json!({ "on": p.on, "name": name, "rev": p.rev, "shots": p.shots })))
}

async fn studio_photo(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(name): Path<String>, Query(q): Query<StudioQuery>) -> Result<Response, ApiErr> {
    let (_, me) = mailbox(&who)?;
    let file = s.portal_studio(&me).and_then(|(key, _)| s.tether().file(&key, &name)).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("foto non trovata", "photo not found")))?;
    Ok(crate::thumb::serve(file, if q.thumb == 1 { 1 } else { 3 }).await)
}

async fn studio_pick(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(name): Path<String>, Json(on): Json<bool>) -> Result<Json<bool>, ApiErr> {
    let (_, me) = mailbox(&who)?;
    Ok(Json(s.portal_studio(&me).is_some_and(|(key, _)| s.tether().pick(&key, &name, on))))
}

// ------------------------------------------------------------- file

#[derive(Serialize)]
struct FileEntry {
    name: String,
    size: u64,
    modified: u64,
}

async fn files_list(State(s): State<Arc<Server>>) -> Result<Json<serde_json::Value>, ApiErr> {
    let dir = s.portal().files_dir().to_path_buf();
    let list = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<FileEntry>> {
        std::fs::create_dir_all(&dir)?;
        let mut v = Vec::new();
        for e in std::fs::read_dir(&dir)?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if safe_name(&name).is_none() {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            v.push(FileEntry { name, size: m.len(), modified });
        }
        v.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
        Ok(v)
    })
    .await
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let free = free_space(s.portal().files_dir());
    Ok(Json(serde_json::json!({ "files": list, "free": free, "max_chunk": MAX_CHUNK })))
}

#[derive(Deserialize, Default)]
struct FileQuery {
    #[serde(default)]
    offset: Option<u64>,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    partial: Option<u8>,
    #[serde(default)]
    inline: Option<u8>,
    /// Miniatura al posto del file.
    #[serde(default)]
    thumb: Option<u8>,
}

fn part_path(dir: &FsPath, name: &str) -> PathBuf {
    dir.join(format!(".{name}{PART}"))
}

async fn file_get(State(s): State<Arc<Server>>, Path(name): Path<String>, Query(q): Query<FileQuery>, headers: HeaderMap) -> Response {
    let Some(name) = safe_name(&name) else { return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome non valido", "invalid name")).into_response() };
    let dir = s.portal().files_dir();
    if q.partial == Some(1) {
        let size = tokio::fs::metadata(part_path(dir, &name)).await.map(|m| m.len()).unwrap_or(0);
        return Json(serde_json::json!({ "size": size })).into_response();
    }
    if q.thumb.is_some() {
        return crate::thumb::serve(dir.join(&name), 0).await;
    }
    crate::transfer::serve_file(&dir.join(&name), &name, None, &headers, q.inline == Some(1)).await
}

/// Caricamento a blocchi: `offset` è dove va il blocco, `total` la misura
/// del file intero. Finito l'ultimo blocco il file compare nella lista.
async fn file_put(State(s): State<Arc<Server>>, Path(name): Path<String>, Query(q): Query<FileQuery>, body: Bytes) -> Response {
    let Some(name) = safe_name(&name) else { return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome non valido", "invalid name")).into_response() };
    put_chunk(s.portal().files_dir(), &name, &q, &body).await
}

async fn put_chunk(dir: &FsPath, name: &str, q: &FileQuery, body: &[u8]) -> Response {
    let offset = q.offset.unwrap_or(0);
    let total = q.total.unwrap_or(offset + body.len() as u64);
    if offset + body.len() as u64 > total {
        return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("il blocco va oltre la fine del file", "chunk goes past the end of the file")).into_response();
    }
    if let Err(e) = tokio::fs::create_dir_all(dir).await {
        return fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    if let Some(free) = free_space(dir) {
        if free < total.saturating_sub(offset) + 64 * 1024 * 1024 {
            return fail(StatusCode::INSUFFICIENT_STORAGE, lanusb_core::tr!("spazio finito sul server", "server disk is full")).into_response();
        }
    }
    let part = part_path(dir, name);
    let have = tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
    if offset != have && offset != 0 {
        return (StatusCode::CONFLICT, Json(serde_json::json!({ "error": "offset", "size": have }))).into_response();
    }
    let r = async {
        let mut f = if offset == 0 { tokio::fs::File::create(&part).await? } else { tokio::fs::OpenOptions::new().append(true).open(&part).await? };
        f.write_all(body).await?;
        f.flush().await?;
        let size = f.metadata().await?.len();
        drop(f);
        if size < total {
            return Ok::<_, std::io::Error>((size, None));
        }
        // Finito: nome libero («foto (2).jpg» se c'è già).
        let mut dest = dir.join(name);
        let mut n = 2;
        while tokio::fs::try_exists(&dest).await.unwrap_or(false) {
            let p = FsPath::new(name);
            let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
            dest = dir.join(format!("{stem} ({n}){ext}"));
            n += 1;
        }
        tokio::fs::rename(&part, &dest).await?;
        Ok((size, Some(dest.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default())))
    }
    .await;
    match r {
        Ok((size, done)) => Json(serde_json::json!({ "size": size, "done": done.is_some(), "name": done })).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn file_delete(State(s): State<Arc<Server>>, Path(name): Path<String>) -> Response {
    let Some(name) = safe_name(&name) else { return fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("nome non valido", "invalid name")).into_response() };
    let dir = s.portal().files_dir();
    let _ = tokio::fs::remove_file(part_path(dir, &name)).await;
    match tokio::fs::remove_file(dir.join(&name)).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => StatusCode::NO_CONTENT.into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

// ------------------------------------- telefono come mouse e tastiera

#[derive(Deserialize)]
struct DeskBody {
    to: String,
    events: Vec<crate::desk::Ev>,
}

/// PC che si lasciano comandare da questo telefono.
async fn desk_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (me, _) = mailbox(&who)?;
    Ok(Json(serde_json::json!({ "pcs": s.desk().for_phone(&me), "me": me })))
}

async fn desk_post(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(b): Json<DeskBody>) -> Result<StatusCode, ApiErr> {
    let (me, _) = mailbox(&who)?;
    if b.events.len() > 400 || b.events.iter().any(|e| matches!(e, crate::desk::Ev::Text { s } if s.len() > 8000)) {
        return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("troppo in una volta", "too much at once")));
    }
    if s.desk().from_phone(&me, &b.to, b.events) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("quel PC non risponde, non lo permette più o lo sta comandando un altro", "that PC does not answer, no longer allows it or is being controlled by someone else")))
    }
}

async fn desk_stop(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Result<StatusCode, ApiErr> {
    let (me, _) = mailbox(&who)?;
    s.desk().drop_phone(&me);
    Ok(StatusCode::NO_CONTENT)
}

// ------------------------------------- invii da e verso i PC, stampa

/// Foto da stampare mandata tutta insieme.
const MAX_PHOTO: usize = 120 << 20;

/// Nome del telefono nella posta e nella coda di stampa.
fn mailbox(who: &Option<axum::Extension<AuthClient>>) -> Result<(String, String), ApiErr> {
    who.as_ref().filter(|w| w.0.id.starts_with("m:")).map(|w| (Portal::mail_name(&w.0.name), w.0.name.clone())).ok_or_else(|| fail(StatusCode::UNAUTHORIZED, lanusb_core::tr!("telefono non autorizzato", "phone not authorised")))
}

async fn post_get(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (me, name) = mailbox(&who)?;
    s.post().touch(&me);
    let mail = s.post().get(&me, std::time::Duration::ZERO).await;
    let people: Vec<serde_json::Value> = s.post_people().into_iter().map(|(n, on)| serde_json::json!({ "name": n, "online": on })).collect();
    // Appunti condivisi: solo dai PC che hanno scelto questo telefono.
    let clip = s.clip().latest(&me).map(|k| serde_json::json!({ "id": k.id, "from": k.from, "at": k.at, "text": k.text, "image": k.image.is_some() }));
    let clip = serde_json::json!({ "with": s.clip().for_phone(&me), "last": clip });
    let sent: Vec<&crate::post::Parcel> = mail.sent.iter().take(8).collect();
    Ok(Json(serde_json::json!({ "inbox": mail.inbox, "sent": sent, "people": people, "printers": s.portal_printers(&name), "clip": clip, "desk": s.desk().for_phone(&me), "max_chunk": MAX_CHUNK })))
}

/// Testo o immagine PNG che un telefono mette negli appunti dei PC.
const MAX_CLIP: usize = 24 << 20;

async fn clip_send(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, headers: HeaderMap, body: Bytes) -> Result<Json<serde_json::Value>, ApiErr> {
    let (me, _) = mailbox(&who)?;
    let png = body.starts_with(b"\x89PNG\r\n");
    let image = headers.get(axum::http::header::CONTENT_TYPE).is_some_and(|t| t.as_bytes().starts_with(b"image/"));
    if body.is_empty() || image != png || !png && std::str::from_utf8(&body).is_err() {
        return Err(fail(StatusCode::BAD_REQUEST, lanusb_core::tr!("si mandano testi e immagini PNG", "only texts and PNG pictures can be sent")));
    }
    let to = s.clip().from_phone(&me, if png { crate::clip::PNG } else { crate::clip::TEXT }, &body).await;
    if to.is_empty() {
        return Err(fail(StatusCode::CONFLICT, lanusb_core::tr!("nessun PC acceso condivide gli appunti con questo telefono", "no PC that is on shares its clipboard with this phone")));
    }
    Ok(Json(serde_json::json!({ "to": to })))
}

async fn clip_image(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>) -> Response {
    match mailbox(&who).ok().and_then(|(me, _)| s.clip().latest(&me)).and_then(|k| k.image) {
        Some(b) => ([(axum::http::header::CONTENT_TYPE, "image/png"), (axum::http::header::CACHE_CONTROL, "no-store")], b).into_response(),
        None => fail(StatusCode::NOT_FOUND, "clip").into_response(),
    }
}

async fn post_new(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(n): Json<crate::post::NewParcel>) -> Result<Json<crate::post::Parcel>, ApiErr> {
    let (me, _) = mailbox(&who)?;
    s.post().create(&me, n).map(Json).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
}

async fn post_put(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, Query(q): Query<FileQuery>, body: Bytes) -> Response {
    let me = match mailbox(&who) {
        Ok(m) => m.0,
        Err(e) => return e.into_response(),
    };
    match tokio::task::spawn_blocking(move || s.post().put(&id, &me, q.offset.unwrap_or(0), &body)).await {
        Ok(Ok(size)) => Json(serde_json::json!({ "size": size })).into_response(),
        Ok(Err(Ok(size))) => (StatusCode::CONFLICT, Json(serde_json::json!({ "error": "offset", "size": size }))).into_response(),
        Ok(Err(Err(e))) => fail(StatusCode::BAD_REQUEST, e).into_response(),
        Err(e) => fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn post_file(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>, headers: HeaderMap) -> Response {
    match mailbox(&who).ok().and_then(|(me, _)| s.post().open(&id, &me)) {
        Some((path, name)) => crate::transfer::serve_file(&path, &name, None, &headers, false).await,
        None => fail(StatusCode::NOT_FOUND, lanusb_core::tr!("consegna non trovata", "delivery not found")).into_response(),
    }
}

async fn post_done(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    let (me, _) = mailbox(&who)?;
    s.post().received(&id, &me);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PrintQuery {
    name: String,
    #[serde(default)]
    copies: Option<u32>,
    /// Senza ritagliare i bordi.
    #[serde(default)]
    whole: Option<u8>,
}

/// Stampa una foto dal telefono.
async fn print(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(key): Path<String>, Query(q): Query<PrintQuery>, body: Bytes) -> Result<Json<serde_json::Value>, ApiErr> {
    use lanusb_core::autoshare::print::{FitMode, PrintSettings};
    let (_, me) = mailbox(&who)?;
    let st = PrintSettings { copies: q.copies.unwrap_or(1).clamp(1, 99), fit: Some(if q.whole == Some(1) { FitMode::Fit } else { FitMode::Fill }), ..Default::default() };
    let v = tokio::task::spawn_blocking(move || s.portal_print(&key, &me, &q.name, st, &body)).await.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(serde_json::json!({ "id": v.id })))
}

/// A che punto è una stampa mandata da questo telefono.
async fn job(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Path(id): Path<String>) -> Result<Json<crate::jobs::JobView>, ApiErr> {
    let (_, me) = mailbox(&who)?;
    s.job(&id).filter(|j| j.client == me).map(Json).ok_or_else(|| fail(StatusCode::NOT_FOUND, lanusb_core::tr!("lavoro sconosciuto", "unknown job")))
}

// ------------------------------------------------------- dal vivo

#[derive(Deserialize, Default)]
struct LiveQuery {
    #[serde(default)]
    rate: Option<u32>,
}

async fn live_video(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    live(s, who, ws, LiveKind::Video, 0)
}

async fn live_audio(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Query(q): Query<LiveQuery>, ws: axum::extract::ws::WebSocketUpgrade) -> Response {
    let rate = q.rate.unwrap_or(48_000).clamp(8_000, 96_000);
    live(s, who, ws, LiveKind::Audio, rate)
}

fn live(s: Arc<Server>, who: Option<axum::Extension<AuthClient>>, ws: axum::extract::ws::WebSocketUpgrade, kind: LiveKind, rate: u32) -> Response {
    let Some(w) = who.filter(|w| w.0.id.starts_with("m:")) else {
        return fail(StatusCode::FORBIDDEN, lanusb_core::tr!("solo da un telefono o tablet abbinato", "only from a paired phone or tablet")).into_response();
    };
    ws.max_message_size(8 * 1024 * 1024).on_upgrade(move |mut sock| async move {
        use axum::extract::ws::Message;
        let portal = s.portal().clone();
        let (key, tx) = portal.start_live(&w.0, kind, rate);
        tracing::info!("pagina telefoni: {} manda {} ({key})", w.0.name, if kind == LiveKind::Video { "la fotocamera" } else { "il microfono" });
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(20), sock.recv()).await;
            if !portal.still_live(&key, &tx) {
                break;
            }
            match msg {
                Ok(Some(Ok(Message::Binary(b)))) => {
                    let _ = tx.send(b);
                }
                Ok(Some(Ok(Message::Text(_) | Message::Ping(_) | Message::Pong(_)))) => {}
                Err(_) => {
                    // Niente da 20 s: si controlla che il telefono ci sia.
                    if sock.send(Message::Ping(Bytes::new())).await.is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
        portal.end_live(&key, &tx);
        tracing::info!("pagina telefoni: {} ha smesso di mandare ({key})", w.0.name);
    })
}

// --------------------------------------------------- amministrazione

/// Solo la finestra del server (da questo PC, non da un browser).
fn admin(who: &Option<axum::Extension<AuthClient>>, addr: SocketAddr) -> Result<(), ApiErr> {
    if who.is_some() || !addr.ip().is_loopback() {
        return Err(fail(StatusCode::FORBIDDEN, lanusb_core::tr!("si gestisce solo dalla finestra del server", "managed only from the server window")));
    }
    Ok(())
}

fn lan_ips() -> Vec<String> {
    let all = tls::lan_ips();
    let mut ips: Vec<String> = all.iter().filter(|ip| local_ip(**ip)).map(|ip| ip.to_string()).collect();
    if ips.len() > 1 {
        // Prima la rete vera (quella che porta fuori), poi VPN e macchine
        // virtuali: da lì i telefoni non arrivano. Non parte nessun pacchetto.
        let real: Vec<String> = crate::lan::cards().into_iter().map(|c| c.ip).collect();
        let way = std::net::UdpSocket::bind("0.0.0.0:0").and_then(|u| u.connect("192.0.2.1:9").and_then(|()| u.local_addr())).map(|a| a.ip().to_string()).unwrap_or_default();
        ips.sort_by_key(|ip| (!real.contains(ip), *ip != way));
    }
    if ips.is_empty() {
        return all.iter().map(|ip| ip.to_string()).collect();
    }
    ips
}

/// Indirizzi del server visti dai telefoni, senza barra finale.
fn lan_urls(s: &Server) -> Vec<String> {
    lan_ips().iter().map(|ip| format!("http://{ip}:{}", s.portal_http_port())).collect()
}

async fn admin_info(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin(&who, addr)?;
    let enabled = s.portal_enabled();
    let port = s.portal_http_port();
    if enabled {
        s.portal().https_ready().await;
    }
    let https = s.portal().tls().map(|_| s.portal_https_port());
    let ips = lan_ips();
    let urls: Vec<String> = ips.iter().map(|ip| format!("http://{ip}:{port}/m/")).collect();
    let secure: Vec<String> = https.map(|p| ips.iter().map(|ip| format!("https://{ip}:{p}/m/")).collect()).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "enabled": enabled,
        "urls": urls,
        "secure_urls": secure,
        "https_port": https,
        "ca_fingerprint": s.portal().tls().map(|t| t.ca_fingerprint()),
        "pending": s.portal().pending(),
        "files_dir": s.portal().files_dir(),
        "live": s.portal().live_list(),
    })))
}

#[derive(Deserialize)]
struct QrQuery {
    text: String,
}

async fn admin_qr(who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Query(q): Query<QrQuery>) -> Response {
    if let Err(e) = admin(&who, addr) {
        return e.into_response();
    }
    match qr_svg(&q.text) {
        Some(svg) => ([(axum::http::header::CONTENT_TYPE, "image/svg+xml"), (axum::http::header::CACHE_CONTROL, "no-store")], svg).into_response(),
        None => fail(StatusCode::BAD_REQUEST, "QR").into_response(),
    }
}

pub fn qr_svg(text: &str) -> Option<String> {
    if text.len() > 512 {
        return None;
    }
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(code.render::<qrcode::render::svg::Color<'_>>().min_dimensions(220, 220).quiet_zone(true).dark_color(qrcode::render::svg::Color("#111")).light_color(qrcode::render::svg::Color("#fff")).build())
}

async fn admin_list(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>) -> Result<Json<Vec<PhoneView>>, ApiErr> {
    admin(&who, addr)?;
    Ok(Json(s.portal().list()))
}

#[derive(Deserialize, Default)]
struct ApproveBody {
    /// Ospite: ore di accesso (vuoto o 0 = sempre).
    #[serde(default)]
    hours: Option<u32>,
}

async fn admin_approve(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(id): Path<String>, body: Option<Json<ApproveBody>>) -> Result<StatusCode, ApiErr> {
    admin(&who, addr)?;
    let hours = body.and_then(|b| b.0.hours);
    if s.portal().approve(&id, hours) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(fail(StatusCode::NOT_FOUND, lanusb_core::tr!("telefono sconosciuto", "unknown phone")))
    }
}

async fn admin_reject(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    admin(&who, addr)?;
    if s.portal().reject(&id) {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(fail(StatusCode::NOT_FOUND, lanusb_core::tr!("telefono sconosciuto", "unknown phone")))
    }
}

#[derive(Deserialize)]
struct RenameBody {
    name: String,
}

async fn admin_rename(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(id): Path<String>, Json(b): Json<RenameBody>) -> Result<StatusCode, ApiErr> {
    admin(&who, addr)?;
    let before = s.portal().list().into_iter().find(|p| p.id == id).map(|p| p.name);
    if s.portal().rename(&id, &b.name) {
        // La posta per il nome di prima non deve andare a un altro telefono.
        if let Some(n) = before.filter(|n| *n != b.name.trim()) {
            s.post().drop_person(&Portal::mail_name(&n));
            s.clip().drop_phone(&Portal::mail_name(&n));
            s.desk().drop_phone(&Portal::mail_name(&n));
        }
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(fail(StatusCode::NOT_FOUND, lanusb_core::tr!("telefono sconosciuto", "unknown phone")))
    }
}

async fn admin_remove(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    admin(&who, addr)?;
    forget(&s, &id);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_flow() {
        let dir = tempfile::tempdir().unwrap();
        let p = Portal::new(dir.path());
        let ip: IpAddr = "192.168.1.20".parse().unwrap();
        let (v, cookie) = p.pair("Telefono", "Android", ip).unwrap();
        assert_eq!(v.status, Status::Pending);
        let mut h = HeaderMap::new();
        h.insert(axum::http::header::COOKIE, format!("x=1; {COOKIE}={cookie}").parse().unwrap());
        assert!(p.check(&h, ip).is_none(), "in attesa: niente accesso");
        assert_eq!(p.me(&h).unwrap().code, v.code);
        assert!(p.approve(&v.id, None));
        let who = p.check(&h, ip).unwrap();
        assert_eq!(who.name, "Telefono");
        assert!(who.id.starts_with("m:"));
        // Cookie sbagliato.
        let mut bad = HeaderMap::new();
        bad.insert(axum::http::header::COOKIE, format!("{COOKIE}={}.00", v.id).parse().unwrap());
        assert!(p.check(&bad, ip).is_none());
        // Due telefoni con lo stesso nome: il secondo ne prende un altro.
        assert_eq!(p.pair("telefono", "Android", ip).unwrap().0.name, "telefono 2");
        assert_eq!(p.mail_names(), ["Telefono 📱"], "solo gli approvati");
        assert!(p.rename(&v.id, "Telefono"), "il suo nome resta suo");
        assert_eq!(p.mail_names(), ["Telefono 📱"]);
        // Si rilegge da disco.
        let p2 = Portal::new(dir.path());
        assert!(p2.check(&h, ip).is_some());
        // Ospite scaduto.
        p2.update(&v.id, |r| r.expires = Some(1));
        assert!(p2.check(&h, ip).is_none());
        assert!(p2.remove(&v.id));
        assert!(p2.me(&h).is_none());
    }

    #[test]
    fn names_and_paths() {
        assert_eq!(safe_name("foto 1.jpg").as_deref(), Some("foto 1.jpg"));
        assert_eq!(short_agent("Mozilla/5.0 (Linux; Android 14; Pixel 7) AppleWebKit/537.36"), "Android 14 · Pixel 7");
        assert_eq!(short_agent("Mozilla/5.0 (iPad; CPU OS 12_2 like Mac OS X) AppleWebKit/605.1.15"), "iPad · OS 12.2");
        for bad in ["", ".nascosto", "../x", "a/b", "a\\b", "CON.txt", "x.lanusb-part", "a:b"] {
            assert!(safe_name(bad).is_none(), "{bad}");
        }
        assert!(phone_path("/api/v1/m/files"));
        assert!(phone_path("/api/v1/devices/1-2/video"));
        assert!(phone_path("/api/v1/devices/1-2/audio"));
        assert!(!phone_path("/api/v1/devices/1-2/use"));
        assert!(!phone_path("/api/v1/devices"));
        assert!(!phone_path("/api/v1/admin"));
        assert!(local_ip("192.168.0.4".parse().unwrap()));
        assert!(local_ip("100.101.1.2".parse().unwrap()));
        assert!(!local_ip("8.8.8.8".parse().unwrap()));
        assert_eq!(short_agent("Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit"), "Android 14 · Pixel 8");
    }

    #[test]
    fn live_sources_become_devices() {
        let dir = tempfile::tempdir().unwrap();
        let p = Portal::new(dir.path());
        let who = AuthClient { id: "m:abc".into(), name: "Tablet".into() };
        let (key, tx) = p.start_live(&who, LiveKind::Video, 0);
        assert_eq!(key, "tel-abc-cam");
        let v = p.device_views();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].kind, DeviceKind::Webcam);
        assert_eq!(v[0].services, vec!["video".to_string()]);
        let feed = p.video_feed(&key).unwrap();
        assert!(feed.subscribe().is_some());
        p.end_live(&key, &tx);
        drop(tx);
        assert!(feed.subscribe().is_none(), "telefono andato: il flusso finisce");
        assert!(p.device_views().is_empty());
    }
}
