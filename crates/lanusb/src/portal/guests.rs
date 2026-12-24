//! Clienti con il telefono (dalla 0.4.4), senza abbinamento e solo in rete
//! locale: un PC prepara un collegamento, il cliente inquadra il QR.
//!
//! - [`Kind::Take`]: il cliente manda foto e documenti da stampare. Ognuno
//!   vede solo i propri; il negozio li trova divisi per cliente.
//! - [`Kind::Give`]: il cliente guarda le foto preparate per lui, segna quelle
//!   che vuole e, se permesso, le scarica.
//!
//! L'indirizzo contiene 128 bit casuali e apre solo quel collegamento. Alla
//! scadenza le copie preparate si cancellano; i file ricevuti restano i giorni
//! scelti e poi si cancellano anche loro.

use super::{disabled, fail, free_space, local_ip, lock, put_chunk, random_hex, safe_name, ApiErr, FileQuery, MAX_CHUNK};
use crate::server::{AuthClient, Server};
use axum::body::Bytes;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::Json;
use base64::Engine as _;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

const DIR: &str = "clienti";
/// Un cliente non può riempire il server.
const MAX_FILE: u64 = 2 << 30;
const MAX_FILES: usize = 500;
const MAX_VISITORS: usize = 2000;
const KEEP_FREE: u64 = 2 << 30;
const TYPES: &[&str] = &[
    "jpg", "jpeg", "jpe", "png", "heic", "heif", "webp", "gif", "bmp", "tif", "tiff", "avif", "pdf", "mp4", "mov", "m4v", "cr2", "cr3", "nef", "arw", "dng", "orf", "rw2", "raf",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Take,
    Give,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    /// PC che lo ha preparato: riceve l'avviso.
    pub by: String,
    pub created: u64,
    /// `None`: cartello fisso, finché non lo si toglie.
    pub expires: Option<u64>,
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub choose: bool,
    pub keep_days: u32,
    /// Formati tra cui scegliere, con il prezzo se il negozio lo scrive.
    #[serde(default)]
    pub formats: Vec<Format>,
    #[serde(default)]
    pub currency: String,
    /// Fatto dalla cabina foto, uno per giro di scatti: in elenco stanno insieme.
    #[serde(default)]
    pub booth: bool,
    /// Scritta sopra le anteprime, in `mark.png` accanto a `files`.
    #[serde(default)]
    pub mark: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Format {
    pub name: String,
    /// Centesimi per copia.
    #[serde(default)]
    pub price: Option<u32>,
}

/// Una riga dell'ordine: quella foto, in quel formato, quante copie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub file: String,
    pub format: String,
    pub copies: u32,
}

/// Solo righe possibili: foto che ci sono, formati del negozio.
fn order(lines: Vec<Line>, have: &[Item], formats: &[Format]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for l in lines {
        if have.iter().any(|f| f.name == l.file) && formats.iter().any(|f| f.name == l.format) && !out.iter().any(|o| o.file == l.file && o.format == l.format) {
            out.push(Line { copies: l.copies.clamp(1, 99), ..l });
        }
    }
    out
}

/// Le righe nuove valgono per le loro foto, le altre restano.
fn add_order(have: &mut Vec<Line>, new: Vec<Line>) {
    have.retain(|h| !new.iter().any(|n| n.file == h.file));
    have.extend(new);
}

/// Un cliente: quello che ha scritto e quello che ha scelto.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Visitor {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub at: u64,
    /// Ha premuto «Ho finito».
    #[serde(default)]
    pub done: bool,
    /// Le foto scelte.
    #[serde(default)]
    pub picks: Vec<String>,
    #[serde(default)]
    pub order: Vec<Line>,
    /// Numero d'ordine, dato al primo «Ho finito».
    #[serde(default)]
    pub number: u32,
    /// Il negozio ha finito: sul telefono compare «pronte».
    #[serde(default)]
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub name: String,
    pub size: u64,
}

pub struct Guests {
    root: PathBuf,
    /// Una modifica per volta alle schede.
    turn: Mutex<()>,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn short(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(max).collect::<String>().trim().to_string()
}

fn items(dir: &FsPath) -> Vec<Item> {
    let mut v: Vec<Item> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            safe_name(&name).map(|name| Item { name, size: m.len() })
        })
        .collect();
    v.sort_by_key(|x| x.name.to_lowercase());
    v
}

impl Guests {
    pub fn new(data_dir: &FsPath) -> Self {
        Self { root: data_dir.join(DIR), turn: Mutex::default() }
    }

    fn dir(&self, id: &str) -> Option<PathBuf> {
        is_hex(id, 32).then(|| self.root.join(id))
    }

    /// Un collegamento, anche scaduto.
    pub fn get(&self, id: &str) -> Option<Link> {
        serde_json::from_slice(&std::fs::read(self.dir(id)?.join("link.json")).ok()?).ok()
    }

    /// Un collegamento che il cliente può ancora aprire.
    fn open(&self, id: &str) -> Option<Link> {
        self.get(id).filter(|l| l.expires.is_none_or(|e| e > now()))
    }

    pub fn list(&self) -> Vec<Link> {
        let mut v: Vec<Link> = std::fs::read_dir(&self.root).into_iter().flatten().flatten().filter_map(|e| self.get(&e.file_name().to_string_lossy())).collect();
        v.sort_by_key(|l| std::cmp::Reverse(l.created));
        v
    }

    pub fn create(&self, mut l: Link, mark: Option<&[u8]>) -> std::io::Result<Link> {
        l.id = random_hex(16);
        l.created = now();
        let d = self.root.join(&l.id);
        std::fs::create_dir_all(d.join("files"))?;
        l.mark = mark.is_some();
        if let Some(m) = mark {
            std::fs::write(d.join("mark.png"), m)?;
        }
        lanusb_core::fsutil::write_atomic(&d.join("link.json"), &serde_json::to_vec(&l)?)?;
        Ok(l)
    }

    pub fn remove(&self, id: &str) -> bool {
        let _g = lock(&self.turn);
        self.dir(id).is_some_and(|d| std::fs::remove_dir_all(d).is_ok())
    }

    fn visitor(&self, id: &str, who: &str) -> Option<Visitor> {
        if !is_hex(who, 16) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(self.dir(id)?.join("in").join(format!("{who}.json"))).ok()?).ok()
    }

    fn visitors(&self, id: &str) -> Vec<Visitor> {
        let Some(d) = self.dir(id) else { return vec![] };
        let mut v: Vec<Visitor> = std::fs::read_dir(d.join("in"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| self.visitor(id, e.file_name().to_string_lossy().strip_suffix(".json")?))
            .collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.at));
        v
    }

    /// Aggiorna (o crea) la scheda di un cliente. `None`: troppi clienti o
    /// nome non valido.
    fn note(&self, id: &str, who: &str, f: impl FnOnce(&mut Visitor)) -> Option<Visitor> {
        if !is_hex(who, 16) {
            return None;
        }
        let _g = lock(&self.turn);
        let d = self.dir(id).filter(|d| d.is_dir())?.join("in");
        let mut v = match self.visitor(id, who) {
            Some(v) => v,
            None if self.visitors(id).len() >= MAX_VISITORS => return None,
            None => Visitor { id: who.into(), ..Default::default() },
        };
        f(&mut v);
        v.at = now();
        std::fs::create_dir_all(&d).ok()?;
        lanusb_core::fsutil::write_atomic(&d.join(format!("{who}.json")), &serde_json::to_vec(&v).ok()?).ok()?;
        Some(v)
    }

    /// Numero del prossimo ordine: sempre avanti, anche se si cancella.
    fn next_number(&self, id: &str) -> u32 {
        let _g = lock(&self.turn);
        let Some(p) = self.dir(id).filter(|d| d.is_dir()).map(|d| d.join("numero")) else { return 0 };
        let n = std::fs::read_to_string(&p).ok().and_then(|t| t.trim().parse::<u32>().ok()).unwrap_or(0) % 9999 + 1;
        let _ = lanusb_core::fsutil::write_atomic(&p, n.to_string().as_bytes());
        n
    }

    /// «Pronto» del negozio (non allunga la vita delle foto).
    fn set_ready(&self, id: &str, who: &str, on: bool) -> bool {
        let _g = lock(&self.turn);
        let (Some(d), Some(mut v)) = (self.dir(id), self.visitor(id, who)) else { return false };
        v.ready = on;
        serde_json::to_vec(&v).is_ok_and(|b| lanusb_core::fsutil::write_atomic(&d.join("in").join(format!("{who}.json")), &b).is_ok())
    }

    pub fn remove_visitor(&self, id: &str, who: &str) -> bool {
        let _g = lock(&self.turn);
        let (Some(d), true) = (self.dir(id), is_hex(who, 16)) else { return false };
        let _ = std::fs::remove_dir_all(d.join("in").join(who));
        std::fs::remove_file(d.join("in").join(format!("{who}.json"))).is_ok()
    }

    /// Cartella dei file preparati, o di un cliente.
    fn folder(&self, id: &str, who: &str) -> Option<PathBuf> {
        let d = self.dir(id)?;
        match who {
            "" => Some(d.join("files")),
            w if is_hex(w, 16) => Some(d.join("in").join(w)),
            _ => None,
        }
    }

    /// Cancella quello che è scaduto.
    pub fn sweep(&self) {
        self.sweep_at(now());
    }

    fn sweep_at(&self, now: u64) {
        for l in self.list() {
            let old = l.expires.is_some_and(|e| e <= now);
            if l.kind == Kind::Give {
                if old && self.remove(&l.id) {
                    tracing::info!("clienti: «{}» scaduto, copie cancellate", l.title);
                }
                continue;
            }
            let keep = u64::from(l.keep_days.max(1)) * 86400;
            let mut left = 0;
            for v in self.visitors(&l.id) {
                if v.at + keep <= now {
                    self.remove_visitor(&l.id, &v.id);
                } else {
                    left += 1;
                }
            }
            if old && left == 0 {
                self.remove(&l.id);
            }
        }
    }
}

// ------------------------------------------------------- pagina del cliente

/// Percorsi aperti a chi ha l'indirizzo del QR (niente abbinamento).
pub fn public_path(path: &str) -> bool {
    path.starts_with("/api/v1/c/")
}

pub fn routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{delete, get, post, put};
    let big = || axum::extract::DefaultBodyLimit::max(MAX_CHUNK + 4096);
    axum::Router::new()
        .route("/api/v1/c/{id}", get(c_info))
        .route("/api/v1/c/{id}/file/{name}", get(c_file))
        .route("/api/v1/c/{id}/zip", get(c_zip))
        .route("/api/v1/c/{id}/up/{who}/{name}", put(c_up).get(c_part).delete(c_del).layer(big()))
        .route("/api/v1/c/{id}/done/{who}", post(c_done).get(c_state))
        // Dai PC abbinati.
        .route("/api/v1/guests", get(list).post(create))
        .route("/api/v1/guests/{id}", delete(remove))
        .route("/api/v1/guests/{id}/v/{who}", delete(remove_visitor).post(ready))
        .route("/api/v1/guests/{id}/put/{name}", put(give_put).get(give_part).layer(big()))
        .route("/api/v1/guests/{id}/file/{name}", get(file))
        .route("/api/v1/guests/{id}/zip", get(zip))
}

fn gone() -> ApiErr {
    fail(StatusCode::NOT_FOUND, tr!("questo collegamento è scaduto o è stato tolto", "this link has expired or was removed"))
}

/// Il collegamento, se chi chiede è in rete locale e può ancora aprirlo.
fn enter(s: &Server, id: &str, addr: SocketAddr, kind: Option<Kind>) -> Result<Link, ApiErr> {
    if !s.portal_enabled() {
        return Err(disabled());
    }
    if !local_ip(addr.ip()) {
        return Err(fail(StatusCode::FORBIDDEN, tr!("solo dalla rete locale", "local network only")));
    }
    s.guests().open(id).filter(|l| kind.is_none_or(|k| k == l.kind)).ok_or_else(gone)
}

/// Contro le pagine di altri siti: un'intestazione che non possono mettere.
fn own_page(h: &HeaderMap) -> Result<(), ApiErr> {
    h.contains_key("x-lanusb").then_some(()).ok_or_else(|| fail(StatusCode::FORBIDDEN, "x-lanusb"))
}

async fn c_info(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    let l = enter(&s, &id, a, None)?;
    let files = if l.kind == Kind::Give { items(&s.guests().folder(&id, "").ok_or_else(gone)?) } else { vec![] };
    Ok(Json(serde_json::json!({
        "kind": l.kind, "title": l.title, "server": s.name(), "expires": l.expires, "download": l.download, "choose": l.choose, "mark": l.mark,
        "keep_days": l.keep_days, "formats": l.formats, "currency": l.currency, "files": files, "max_chunk": MAX_CHUNK, "max_file": MAX_FILE, "types": TYPES,
    })))
}

async fn c_file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<FileQuery>, h: HeaderMap) -> Result<Response, ApiErr> {
    let l = enter(&s, &id, a, Some(Kind::Give))?;
    // Senza permesso di scaricare si vedono solo le miniature.
    if q.thumb.is_none() && !l.download {
        return Err(fail(StatusCode::FORBIDDEN, tr!("si possono solo guardare", "viewing only")));
    }
    if let (true, Some(level), Some(n), Some(d)) = (l.mark && !l.download, q.thumb, safe_name(&name), s.guests().dir(&id)) {
        // Con la filigrana si può dare anche grande, da guardare per bene.
        return Ok(crate::thumb::serve_with(d.join("files").join(n), if level == 3 { 3 } else { 1 }, Some(d.join("mark.png"))).await);
    }
    send(&s, &id, "", &name, &q, &h).await
}

async fn send(s: &Server, id: &str, who: &str, name: &str, q: &FileQuery, h: &HeaderMap) -> Result<Response, ApiErr> {
    let (Some(name), Some(dir)) = (safe_name(name), s.guests().folder(id, who)) else { return Err(gone()) };
    let p = dir.join(&name);
    if let Some(level) = q.thumb {
        return Ok(crate::thumb::serve(p, level.min(1)).await);
    }
    Ok(crate::transfer::serve_file(&p, &name, None, h, q.inline == Some(1)).await)
}

async fn pack(dir: PathBuf, only: Vec<String>, title: String) -> Result<Response, ApiErr> {
    let list = tokio::task::spawn_blocking(move || items(&dir).into_iter().filter(|f| only.is_empty() || only.contains(&f.name)).map(|f| crate::transfer::ZipEntry { path: dir.join(&f.name), name: f.name }).collect::<Vec<_>>())
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let name: String = title.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') { c } else { '_' }).collect();
    Ok(crate::transfer::zip_response(list, &format!("{}.zip", if name.trim().is_empty() { "foto" } else { name.trim() })))
}

#[derive(Deserialize)]
struct ZipQuery {
    /// Nomi scelti, uno per riga.
    #[serde(default)]
    only: String,
    #[serde(default)]
    who: String,
}

async fn c_zip(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<ZipQuery>) -> Result<Response, ApiErr> {
    let l = enter(&s, &id, a, Some(Kind::Give))?;
    if !l.download {
        return Err(fail(StatusCode::FORBIDDEN, tr!("si possono solo guardare", "viewing only")));
    }
    pack(s.guests().folder(&id, "").ok_or_else(gone)?, q.only.lines().map(str::to_string).collect(), l.title).await
}

fn guest_file(s: &Server, id: &str, who: &str, name: &str) -> Result<(PathBuf, String), ApiErr> {
    let bad = || fail(StatusCode::BAD_REQUEST, tr!("questo tipo di file non si può mandare", "this kind of file cannot be sent"));
    let name = safe_name(name).ok_or_else(bad)?;
    let ext = FsPath::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if who.is_empty() || !TYPES.contains(&ext.as_str()) {
        return Err(bad());
    }
    Ok((s.guests().folder(id, who).ok_or_else(gone)?, name))
}

async fn c_part(State(s): State<Arc<Server>>, Path((id, who, name)): Path<(String, String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    enter(&s, &id, a, Some(Kind::Take))?;
    let (dir, name) = guest_file(&s, &id, &who, &name)?;
    Ok(part_size(&dir, &name).await)
}

async fn part_size(dir: &FsPath, name: &str) -> Json<serde_json::Value> {
    Json(serde_json::json!({ "size": tokio::fs::metadata(super::part_path(dir, name)).await.map(|m| m.len()).unwrap_or(0) }))
}

async fn c_up(
    State(s): State<Arc<Server>>,
    Path((id, who, name)): Path<(String, String, String)>,
    ConnectInfo(a): ConnectInfo<SocketAddr>,
    Query(q): Query<FileQuery>,
    h: HeaderMap,
    body: Bytes,
) -> Result<Response, ApiErr> {
    own_page(&h)?;
    enter(&s, &id, a, Some(Kind::Take))?;
    let (dir, name) = guest_file(&s, &id, &who, &name)?;
    let total = q.total.unwrap_or(body.len() as u64);
    if total > MAX_FILE {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, tr!("file troppo grande (massimo 2 GB)", "file too big (2 GB at most)")));
    }
    let full = || fail(StatusCode::INSUFFICIENT_STORAGE, tr!("troppi file: chiedi al banco", "too many files: ask at the counter"));
    if q.offset.unwrap_or(0) == 0 {
        // I caricamenti lasciati a metà contano come gli altri.
        let n = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
        if n >= MAX_FILES || free_space(s.data_dir()).is_some_and(|f| f < total + KEEP_FREE) {
            return Err(full());
        }
        s.guests().note(&id, &who, |v| v.done = false).ok_or_else(full)?;
    }
    Ok(put_chunk(&dir, &name, &q, &body).await)
}

/// Il cliente toglie un file mandato per sbaglio.
async fn c_del(State(s): State<Arc<Server>>, Path((id, who, name)): Path<(String, String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap) -> Result<StatusCode, ApiErr> {
    own_page(&h)?;
    enter(&s, &id, a, Some(Kind::Take))?;
    let (dir, name) = guest_file(&s, &id, &who, &name)?;
    let _ = tokio::fs::remove_file(super::part_path(&dir, &name)).await;
    let _ = tokio::fs::remove_file(dir.join(&name)).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Done {
    name: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    picks: Vec<String>,
    #[serde(default)]
    order: Vec<Line>,
}

/// A che punto è l'ordine di questo cliente.
async fn c_state(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    enter(&s, &id, a, None)?;
    let v = s.guests().visitor(&id, &who).unwrap_or_default();
    Ok(Json(serde_json::json!({ "done": v.done, "number": v.number, "ready": v.ready, "name": v.name })))
}

async fn c_done(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Done>) -> Result<Json<serde_json::Value>, ApiErr> {
    own_page(&h)?;
    let l = enter(&s, &id, a, None)?;
    let have = items(&s.guests().folder(&id, if l.kind == Kind::Give { "" } else { &who }).ok_or_else(gone)?);
    let picks: Vec<String> = if l.kind == Kind::Give && l.choose { b.picks.into_iter().filter(|p| have.iter().any(|f| f.name == *p)).collect() } else { vec![] };
    let n = if l.kind == Kind::Give { picks.len() } else { have.len() };
    if n == 0 {
        return Err(fail(StatusCode::BAD_REQUEST, tr!("non c'è ancora nessuna foto", "there are no photos yet")));
    }
    let mut order = order(b.order, &have, &l.formats);
    if l.kind == Kind::Give {
        order.retain(|o| picks.contains(&o.file));
    }
    let name = short(&b.name, 60);
    let first = s.guests().visitor(&id, &who).is_none_or(|v| v.number == 0);
    let number = if first { s.guests().next_number(&id) } else { 0 };
    let v = s
        .guests()
        .note(&id, &who, |v| {
            v.name = name.clone();
            let note = short(&b.note, 1000);
            if l.kind == Kind::Take {
                // Foto aggiunte dopo: l'ordine di prima resta.
                add_order(&mut v.order, order);
                if v.note.is_empty() || note.is_empty() {
                    v.note.push_str(&note);
                } else if !v.note.contains(&note) {
                    v.note = short(&format!("{}\n{note}", v.note), 1000);
                }
            } else {
                v.order = order;
                v.note = note;
            }
            v.done = true;
            v.ready = false;
            if v.number == 0 {
                v.number = number;
            }
            v.picks = picks;
        })
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "who"))?;
    tracing::info!("clienti: «{}», {n} foto", l.title);
    s.events().push("", &l.title, crate::events::EventKind::Guest { client: l.by, name: v.name, count: n as u32, chosen: l.kind == Kind::Give });
    Ok(Json(serde_json::json!({ "number": v.number })))
}

// ------------------------------------------------------------ dai PC

#[derive(Deserialize)]
struct NewLink {
    kind: Kind,
    title: String,
    /// `None`: senza scadenza (solo per ricevere).
    #[serde(default)]
    hours: Option<u32>,
    #[serde(default)]
    download: bool,
    #[serde(default)]
    choose: bool,
    #[serde(default)]
    keep_days: Option<u32>,
    #[serde(default)]
    client: String,
    #[serde(default)]
    formats: Vec<Format>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    booth: bool,
    /// Filigrana: PNG trasparente in base64.
    #[serde(default)]
    mark: Option<String>,
}

async fn list(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    let s2 = s.clone();
    let links = tokio::task::spawn_blocking(move || {
        let g = s2.guests();
        g.sweep();
        g.list()
            .into_iter()
            .map(|l| {
                let files = items(&g.folder(&l.id, "").unwrap_or_default());
                let who: Vec<_> = g
                    .visitors(&l.id)
                    .into_iter()
                    .map(|v| {
                        let f = if l.kind == Kind::Take { items(&g.folder(&l.id, &v.id).unwrap_or_default()) } else { vec![] };
                        serde_json::json!({ "id": v.id, "name": v.name, "note": v.note, "at": v.at, "done": v.done, "number": v.number, "ready": v.ready, "picks": v.picks, "order": v.order, "files": f })
                    })
                    .collect();
                serde_json::json!({ "link": l, "files": files, "visitors": who })
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    Json(serde_json::json!({ "enabled": s.portal_enabled(), "bases": super::lan_urls(&s), "links": links }))
}

async fn create(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(b): Json<NewLink>) -> Result<Json<Link>, ApiErr> {
    if !s.portal_enabled() {
        return Err(disabled());
    }
    let title = short(&b.title.replace('\n', " "), 80);
    // Con gli originali da scaricare la filigrana non serve a niente.
    let mark = match b.mark.filter(|_| b.kind == Kind::Give && !b.download) {
        None => None,
        Some(m) => Some(base64::engine::general_purpose::STANDARD.decode(m).ok().filter(|m| crate::thumb::Mark::open(m).is_some()).ok_or_else(|| fail(StatusCode::BAD_REQUEST, tr!("filigrana non valida", "invalid watermark")))?),
    };
    let hours = b.hours.map(|h| u64::from(h.clamp(1, 24 * 90)));
    // Le copie preparate non restano in giro per sempre.
    let hours = hours.or((b.kind == Kind::Give).then_some(24 * 7));
    let mut formats: Vec<Format> = Vec::new();
    for f in b.formats.into_iter().take(30) {
        let name = short(&f.name.replace('\n', " "), 40);
        if !name.is_empty() && !formats.iter().any(|x| x.name == name) {
            formats.push(Format { name, ..f });
        }
    }
    let l = Link {
        id: String::new(),
        kind: b.kind,
        formats,
        currency: short(&b.currency, 4),
        title: if title.is_empty() { tr!("Foto", "Photos").into() } else { title },
        by: who.map(|w| w.0.name).unwrap_or(b.client),
        created: 0,
        expires: hours.map(|h| now() + h * 3600),
        download: b.download,
        choose: b.choose,
        keep_days: b.keep_days.unwrap_or(7).clamp(1, 90),
        booth: b.booth,
        mark: false,
    };
    s.guests().create(l, mark.as_deref()).map(Json).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn remove(State(s): State<Arc<Server>>, Path(id): Path<String>) -> StatusCode {
    tokio::task::spawn_blocking(move || s.guests().remove(&id)).await.map_or(StatusCode::INTERNAL_SERVER_ERROR, |ok| if ok { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND })
}

async fn remove_visitor(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>) -> StatusCode {
    tokio::task::spawn_blocking(move || s.guests().remove_visitor(&id, &who)).await.map_or(StatusCode::INTERNAL_SERVER_ERROR, |ok| if ok { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND })
}

#[derive(Deserialize)]
struct Ready {
    ready: bool,
}

async fn ready(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, Json(r): Json<Ready>) -> StatusCode {
    if s.guests().set_ready(&id, &who, r.ready) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

fn give(s: &Server, id: &str, name: &str) -> Result<(PathBuf, String), ApiErr> {
    s.guests().open(id).filter(|l| l.kind == Kind::Give).ok_or_else(gone)?;
    match (s.guests().folder(id, ""), safe_name(name)) {
        (Some(d), Some(n)) => Ok((d, n)),
        _ => Err(fail(StatusCode::BAD_REQUEST, tr!("nome non valido", "invalid name"))),
    }
}

async fn give_part(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (dir, name) = give(&s, &id, &name)?;
    Ok(part_size(&dir, &name).await)
}

async fn give_put(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, Query(q): Query<FileQuery>, body: Bytes) -> Result<Response, ApiErr> {
    let (dir, name) = give(&s, &id, &name)?;
    Ok(put_chunk(&dir, &name, &q, &body).await)
}

async fn file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, Query(z): Query<ZipQuery>, Query(q): Query<FileQuery>, h: HeaderMap) -> Result<Response, ApiErr> {
    send(&s, &id, &z.who, &name, &q, &h).await
}

async fn zip(State(s): State<Arc<Server>>, Path(id): Path<String>, Query(q): Query<ZipQuery>) -> Result<Response, ApiErr> {
    let l = s.guests().get(&id).ok_or_else(gone)?;
    let title = s.guests().visitor(&id, &q.who).map(|v| v.name).filter(|n| !n.is_empty()).unwrap_or(l.title);
    pack(s.guests().folder(&id, &q.who).ok_or_else(gone)?, q.only.lines().map(str::to_string).collect(), title).await
}

#[cfg(test)]
mod tests {
    use super::super::PART;
    use super::*;

    fn link(kind: Kind, expires: Option<u64>) -> Link {
        Link { id: String::new(), kind, title: "Prova".into(), by: "BANCO-1".into(), created: 0, expires, download: false, choose: true, keep_days: 7, formats: vec![], currency: String::new(), booth: false, mark: false }
    }

    #[test]
    fn only_the_exact_address_opens() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        let l = g.create(link(Kind::Take, None), None).unwrap();
        assert!(is_hex(&l.id, 32));
        assert!(g.open(&l.id).is_some());
        for bad in ["", "..", "../clienti", &l.id[..31], &l.id.to_uppercase().replace(|c: char| c.is_ascii_digit(), "A")] {
            assert!(g.open(bad).is_none(), "{bad}");
        }
        for bad in ["..", "../..", "0123", "0123456789ABCDEF"] {
            assert!(g.folder(&l.id, bad).is_none(), "{bad}");
            assert!(g.note(&l.id, bad, |_| ()).is_none(), "{bad}");
        }
    }

    #[test]
    fn expired_things_go_away() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        let (t0, who) = (now(), "0123456789abcdef");
        let give = g.create(link(Kind::Give, Some(t0 + 100)), None).unwrap();
        let take = g.create(link(Kind::Take, Some(t0 + 100)), None).unwrap();
        g.note(&take.id, who, |v| v.name = "Anna".into()).unwrap();
        let dir = g.folder(&take.id, who).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.jpg"), b"x").unwrap();
        std::fs::write(dir.join(format!(".b.jpg{PART}")), b"x").unwrap();
        assert_eq!(items(&dir).len(), 1, "quello a metà non si vede");
        g.sweep_at(t0 + 50);
        assert_eq!(g.list().len(), 2);
        // Le copie se ne vanno subito, i file ricevuti dopo i giorni scelti.
        g.sweep_at(t0 + 200);
        assert!(g.get(&give.id).is_none());
        assert_eq!(g.visitors(&take.id).len(), 1);
        assert!(dir.join("a.jpg").exists());
        g.sweep_at(t0 + 8 * 86400);
        assert!(g.get(&take.id).is_none() && !dir.exists());
    }

    #[test]
    fn orders_only_what_exists() {
        let have = [Item { name: "a.jpg".into(), size: 1 }, Item { name: "b.jpg".into(), size: 1 }];
        let f = [Format { name: "10×15".into(), price: Some(30) }];
        let l = |file: &str, format: &str, copies| Line { file: file.into(), format: format.into(), copies };
        let o = order(vec![l("a.jpg", "10×15", 2), l("a.jpg", "10×15", 5), l("x.jpg", "10×15", 1), l("b.jpg", "50×70", 1), l("b.jpg", "10×15", 5000)], &have, &f);
        assert_eq!(o, [l("a.jpg", "10×15", 2), l("b.jpg", "10×15", 99)]);
        let mut o = o;
        add_order(&mut o, vec![l("b.jpg", "10×15", 1), l("c.jpg", "10×15", 1)]);
        assert_eq!(o, [l("a.jpg", "10×15", 2), l("b.jpg", "10×15", 1), l("c.jpg", "10×15", 1)]);
    }

    #[test]
    fn a_fixed_sign_stays() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        let l = g.create(link(Kind::Take, None), None).unwrap();
        g.note(&l.id, "0123456789abcdef", |_| ()).unwrap();
        assert_eq!((g.next_number(&l.id), g.next_number(&l.id)), (1, 2));
        assert!(g.set_ready(&l.id, "0123456789abcdef", true) && g.visitors(&l.id)[0].ready);
        assert!(!g.set_ready(&l.id, "fedcba9876543210", true));
        g.sweep_at(now() + 30 * 86400);
        assert!(g.open(&l.id).is_some() && g.visitors(&l.id).is_empty());
    }
}
