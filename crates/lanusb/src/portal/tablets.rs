//! Tablet del negozio (dalla 0.4.12): si collega una volta sola e resta sul
//! banco. Dal PC gli si manda un lavoro da consegnare ([`Kind::Give`]) e si apre
//! da solo; il cliente sceglie, conferma, e il tablet torna libero.
//!
//! L'indirizzo contiene 128 bit casuali e apre solo il lavoro del momento. La
//! scelta sta sul server mentre si fa: se il tablet si spegne non si perde
//! niente, e si può riprendere su un altro. Una famiglia può averne più d'uno
//! sullo stesso ordine: ognuno manda solo le foto che tocca ([`Touch`]) e vede
//! quello che fanno gli altri. Solo dalla rete locale: da fuori
//! ([`super::guests::outside`]) e dal Wi‑Fi dei clienti queste strade non ci sono.

use super::guests::{finish, gone, own_page, short, Done, Format, Item, Kind, Line, Link, Visitor};
use super::negozio::Customer;
use super::ritocco::Edit;
use super::{disabled, fail, local_ip, lock, random_hex, ApiErr, FileQuery};
use crate::server::Server;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const FILE: &str = "tablet.json";
const MAX: usize = 50;
/// La pagina chiede ogni 2 secondi: oltre questo tempo è spento o lontano.
const ALIVE: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tablet {
    pub id: String,
    /// Come lo chiama il negozio («iPad banco»).
    pub name: String,
    /// Scritta dello schermo in attesa: di solito il nome del negozio.
    #[serde(default)]
    pub sign: String,
    #[serde(default)]
    pub job: Option<Job>,
}

/// Quello che il tablet mostra adesso: una scelta su un lavoro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub link: String,
    pub who: String,
    /// Con la scritta sopra le foto, se il lavoro ne ha una.
    #[serde(default)]
    pub mark: bool,
    /// Cambia a ogni invio: il tablet riparte dall'inizio.
    #[serde(default)]
    pub turn: String,
}

pub struct Tablets {
    file: PathBuf,
    list: Mutex<Vec<Tablet>>,
    seen: Mutex<HashMap<String, Instant>>,
    /// Quante foto (su cento) ogni tablet ha già in memoria, e per quale giro.
    ready: Mutex<HashMap<String, (String, u8)>>,
    /// Lavori di cui si stanno preparando le anteprime.
    warming: Mutex<HashSet<String>>,
}

impl Tablets {
    pub fn new(data_dir: &FsPath) -> Self {
        let file = data_dir.join(FILE);
        let list = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, list: Mutex::new(list), seen: Mutex::default(), ready: Mutex::default(), warming: Mutex::default() }
    }

    fn change<T>(&self, f: impl FnOnce(&mut Vec<Tablet>) -> T) -> T {
        let mut l = lock(&self.list);
        let r = f(&mut l);
        if let Err(e) = serde_json::to_vec(&*l).map_err(std::io::Error::other).and_then(|b| lanusb_core::fsutil::write_atomic(&self.file, &b)) {
            tracing::warn!("tablet: {} non scritto: {e}", self.file.display());
        }
        r
    }

    pub fn get(&self, id: &str) -> Option<Tablet> {
        lock(&self.list).iter().find(|t| t.id == id).cloned()
    }

    fn add(&self, name: String, sign: String) -> Option<Tablet> {
        self.change(|l| {
            (l.len() < MAX).then(|| {
                let t = Tablet { id: random_hex(16), name, sign, job: None };
                l.push(t.clone());
                t
            })
        })
    }

    fn remove(&self, id: &str) -> bool {
        self.change(|l| {
            let n = l.len();
            l.retain(|t| t.id != id);
            l.len() < n
        })
    }

    /// Lo stesso ordine può stare su più tablet insieme.
    fn send(&self, id: &str, job: Job) -> bool {
        self.change(|l| {
            let t = l.iter_mut().find(|t| t.id == id);
            t.map(|t| t.job = Some(job)).is_some()
        })
    }

    /// Libera il tablet; con `turn` solo se sta ancora facendo quel giro.
    fn free(&self, id: &str, turn: Option<&str>) -> bool {
        self.change(|l| match l.iter_mut().find(|t| t.id == id) {
            Some(t) => {
                if turn.is_none_or(|w| t.job.as_ref().is_some_and(|j| j.turn == w)) {
                    t.job = None;
                }
                true
            }
            None => false,
        })
    }

    /// Il lavoro (o quel cliente) non c'è più.
    pub fn forget(&self, link: &str, who: Option<&str>) {
        let busy = |t: &Tablet| t.job.as_ref().is_some_and(|j| j.link == link && who.is_none_or(|w| w == j.who));
        if lock(&self.list).iter().any(busy) {
            self.change(|l| l.iter_mut().filter(|t| busy(t)).for_each(|t| t.job = None));
        }
    }

    /// Chi altro sta lavorando adesso sullo stesso ordine.
    fn others(&self, id: &str, j: &Job) -> Vec<String> {
        let seen = lock(&self.seen);
        let same = |t: &&Tablet| t.id != id && t.job.as_ref().is_some_and(|x| x.link == j.link && x.who == j.who) && seen.get(&t.id).is_some_and(|i| i.elapsed() < ALIVE);
        lock(&self.list).iter().filter(same).map(|t| t.name.clone()).collect()
    }

    /// La prima scritta d'attesa: di solito è il nome del negozio.
    pub fn sign(&self) -> String {
        lock(&self.list).iter().map(|t| t.sign.clone()).find(|s| !s.is_empty()).unwrap_or_default()
    }

    pub fn view(&self) -> serde_json::Value {
        let seen = lock(&self.seen);
        let ready = lock(&self.ready);
        let l = lock(&self.list);
        let got = |t: &Tablet| ready.get(&t.id).filter(|r| t.job.as_ref().is_some_and(|j| j.turn == r.0)).map(|r| r.1);
        l.iter().map(|t| serde_json::json!({ "id": t.id, "name": t.name, "sign": t.sign, "job": t.job, "ready": got(t), "online": seen.get(&t.id).is_some_and(|i| i.elapsed() < ALIVE) })).collect()
    }
}

/// Percorsi aperti a chi ha l'indirizzo di un tablet.
pub fn public_path(path: &str) -> bool {
    path.starts_with("/api/v1/t/")
}

pub fn routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{delete, get, post, put};
    axum::Router::new()
        .route("/api/v1/t/{id}", get(t_state))
        .route("/api/v1/t/{id}/file/{name}", get(t_file))
        .route("/api/v1/t/{id}/qr", get(t_qr))
        .route("/api/v1/t/{id}/draft", put(t_draft))
        .route("/api/v1/t/{id}/done", post(t_done))
        .route("/api/v1/t/{id}/free", post(t_free))
        // Dai PC abbinati.
        .route("/api/v1/tablets", post(add))
        .route("/api/v1/tablets/{id}", delete(remove))
        .route("/api/v1/tablets/{id}/job", post(send).delete(free))
}

// ------------------------------------------------------------ dal tablet

fn removed() -> ApiErr {
    fail(StatusCode::NOT_FOUND, tr!("questo tablet non è più collegato: ricollegalo dal PC", "this tablet is no longer connected: connect it again from the PC"))
}

fn enter(s: &Server, id: &str, a: SocketAddr) -> Result<Tablet, ApiErr> {
    if !s.portal_enabled() {
        return Err(disabled());
    }
    if !local_ip(a.ip()) {
        return Err(fail(StatusCode::FORBIDDEN, tr!("solo dalla rete locale", "local network only")));
    }
    s.guests().tablets.get(id).ok_or_else(removed)
}

/// Il lavoro che il tablet ha davanti, se si può ancora aprire.
fn at_work(s: &Server, t: &Tablet) -> Option<(Job, Link)> {
    let j = t.job.clone()?;
    let l = s.guests().open(&j.link).filter(|l| l.kind == Kind::Give)?;
    Some((j, l))
}

#[derive(Deserialize)]
struct StateQuery {
    /// Quello che il tablet mostra già.
    #[serde(default)]
    key: String,
    /// Quante foto su cento ha già caricato.
    got: Option<u8>,
}

async fn t_state(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<StateQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let t = enter(&s, &id, a)?;
    lock(&s.guests().tablets.seen).insert(id.clone(), Instant::now());
    let Some((j, l)) = at_work(&s, &t) else {
        return Ok(Json(serde_json::json!({ "key": "", "name": t.name, "sign": t.sign, "job": null })));
    };
    if let Some(n) = q.got.filter(|_| q.key.starts_with(&j.turn)) {
        lock(&s.guests().tablets.ready).insert(id, (j.turn.clone(), n.min(100)));
    }
    let v = s.guests().visitor(&l.id, &j.who).unwrap_or_default();
    let l = l.terms(Some(&v)).seen();
    let with = s.guests().tablets.others(&t.id, &j);
    let see = s.guests().view(&l, &v.folders, false);
    let key = format!("{}.{}.{:x}.{}.{}", j.turn, l.rev, see.stamp, v.step, with.len());
    if key == q.key {
        return Ok(Json(serde_json::json!({ "key": key, "same": true })));
    }
    Ok(Json(serde_json::json!({
        "key": key, "name": t.name, "sign": t.sign,
        "job": {
            "turn": j.turn, "pics": pics(&s, &l, j.mark && l.mark), "title": l.title, "rev": l.rev, "quota": l.quota, "extra": l.extra, "formats": l.formats, "pairs": l.pairs(), "show": l.showing(), "currency": l.currency, "files": see.files, "groups": see.groups, "loading": !see.known, "step": v.step, "with": with,
            // Il registro sul telefono del cliente, se la pagina è aperta anche da fuori.
            "take": s.guests().outside_ready().is_some(), "printed": s.guests().shop.get().auto, "privacy": s.guests().shop.get().privacy, "until": l.expires,
            "mine": { "name": v.name, "note": v.note, "phone": v.phone, "email": v.email, "address": v.address, "picks": v.picks, "maybe": v.maybe, "no": v.no, "order": v.order, "notes": v.notes, "edits": v.edits, "by": v.by, "done": v.done, "number": v.number },
        },
    })))
}

/// Il QR del riepilogo, da portare via sul telefono.
async fn t_qr(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Response, ApiErr> {
    let t = enter(&s, &id, a)?;
    let (j, l) = at_work(&s, &t).ok_or_else(gone)?;
    let svg = s.guests().outside_ready().and_then(|b| super::qr_svg(&format!("{b}/api/v1/c/{}/register/{}", l.id, j.who)));
    Ok(([(header::CONTENT_TYPE, "image/svg+xml"), (header::CACHE_CONTROL, "no-store")], svg.ok_or_else(gone)?).into_response())
}

/// Cambia quando le anteprime di prima non valgono più. Non cambia da un
/// cliente all'altro: quelle uguali per tutti restano già sul tablet.
fn pics(s: &Server, l: &Link, mark: bool) -> String {
    let drawn = mark.then(|| s.guests().dir(&l.id)?.join("mark.png").metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()).flatten();
    super::hash(&format!("{}{mark}{}", l.id, drawn.map_or(0, |d| d.as_millis())))[..12].into()
}

async fn t_file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<FileQuery>, h: axum::http::HeaderMap) -> Result<Response, ApiErr> {
    let t = enter(&s, &id, a)?;
    let (j, l) = at_work(&s, &t).ok_or_else(gone)?;
    let v = s.guests().visitor(&l.id, &j.who).unwrap_or_default();
    s.guests().path_of(&l, Some(&v.folders), &name).ok_or_else(gone)?;
    let level = if q.thumb == Some(3) { 3 } else { 1 };
    let mark = j.mark && l.mark;
    let _turn = if h.contains_key("x-lanusb-ahead") { super::choice::ahead().acquire().await.ok() } else { None };
    let mut r = super::choice::preview(&s, l, name, level, mark).await;
    // Bastano per la giornata, anche se il Wi‑Fi cade; poi il tablet le toglie.
    if r.status().is_success() {
        r.headers_mut().insert(header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, max-age=43200"));
    }
    Ok(r)
}

/// Il cliente ha toccato una foto: com'è adesso, tutta intera.
#[derive(Default, Deserialize)]
struct Touch {
    /// «y», «m», «n» o niente.
    #[serde(default)]
    v: String,
    /// Copie per formato.
    #[serde(default)]
    order: BTreeMap<String, u32>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    edit: Option<Edit>,
}

/// Solo quello che è cambiato su questo tablet: il resto dell'ordine può
/// averlo cambiato qualcun altro nel frattempo.
#[derive(Deserialize)]
struct Draft {
    turn: String,
    #[serde(default)]
    set: BTreeMap<String, Touch>,
    #[serde(default)]
    note: Option<String>,
    #[serde(flatten)]
    who: Customer,
    #[serde(default)]
    lang: String,
    /// «Voglio cambiare qualcosa» dopo la conferma.
    #[serde(default)]
    reopen: bool,
    /// Alla conferma: la versione del lavoro che il cliente aveva davanti.
    #[serde(default)]
    rev: Option<u32>,
}

/// Scrive nella scheda le foto toccate e i dati del cliente.
fn apply(v: &mut Visitor, mut b: Draft, have: &[Item], l: &Link, tablet: &str) {
    // Il listino e le cartelle li sceglie solo il negozio.
    (b.who.list, b.who.folders) = (None, None);
    let l = l.clone().terms(Some(v));
    let format = |n: &str| l.formats.iter().find(|f: &&Format| f.name == n);
    let touched: Vec<String> = b.set.keys().cloned().collect();
    for (n, t) in b.set {
        if !have.iter().any(|h| h.name == n) {
            continue;
        }
        if t.v == "y" {
            v.dropped.remove(&n);
        } else if v.picks.contains(&n) {
            v.drop_pick(&n, tablet);
        }
        for x in [&mut v.picks, &mut v.maybe, &mut v.no] {
            x.retain(|p| *p != n);
        }
        match t.v.as_str() {
            "y" => v.picks.push(n.clone()),
            "m" => v.maybe.push(n.clone()),
            "n" => v.no.push(n.clone()),
            _ => {}
        }
        v.order.retain(|o| o.file != n);
        if t.v == "y" {
            v.order.extend(t.order.into_iter().filter(|(_, k)| *k > 0).filter_map(|(f, k)| format(&f).map(|x| Line { file: n.clone(), copies: x.copies(k), price: x.price, format: f })));
        }
        match short(&t.note, 300) {
            x if x.is_empty() => v.notes.remove(&n),
            x => v.notes.insert(n.clone(), x),
        };
        match t.edit.and_then(Edit::clean) {
            None => v.edits.remove(&n),
            Some(e) => v.edits.insert(n.clone(), e),
        };
        v.by.insert(n, tablet.to_string());
    }
    if let Some(n) = b.note {
        v.note = short(&n, 1000);
    }
    if let Some(l) = lanusb_core::i18n::Lang::known(&b.lang) {
        v.lang = l.code().into();
    }
    b.who.put(None, &l, v);
    v.low.clear();
    v.price_extra(&l);
    v.combine(&l, |f| touched.iter().any(|t| t == f));
}

/// Il giro di `turn`, se è ancora quello del tablet.
fn turn(s: &Server, id: &str, a: SocketAddr, h: &HeaderMap, turn: &str) -> Result<(Job, Link), ApiErr> {
    own_page(h)?;
    let t = enter(s, id, a)?;
    at_work(s, &t).filter(|(j, _)| j.turn == turn).ok_or_else(|| fail(StatusCode::GONE, tr!("il negozio ha chiuso questo lavoro", "the shop has closed this job")))
}

/// Scrive quello che è cambiato; il numero di versione dice al tablet se nel
/// frattempo ha scritto anche qualcun altro.
fn write(s: &Server, id: &str, j: &Job, l: &Link, b: Draft) -> Result<Visitor, ApiErr> {
    let have = s.guests().have(l, &s.guests().visitor(&l.id, &j.who).unwrap_or_default(), b.set.keys());
    let t = s.guests().tablets.get(id).ok_or_else(removed)?;
    let mut closed = false;
    let v = s.guests().note(&l.id, &j.who, |v| {
        // Un altro tablet ha già confermato: niente modifiche di nascosto.
        if v.done && !b.reopen {
            closed = true;
            return;
        }
        apply(v, b, &have, l, &t.name);
        (v.done, v.ready) = (false, false);
    });
    if closed {
        return Err(fail(StatusCode::CONFLICT, tr!("l’ordine è già stato confermato", "the order has already been confirmed")));
    }
    v.ok_or_else(gone)
}

/// La scelta a metà: il negozio la vede crescere.
async fn t_draft(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Draft>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (j, l) = turn(&s, &id, a, &h, &b.turn)?;
    let v = write(&s, &id, &j, &l, b)?;
    Ok(Json(serde_json::json!({ "step": v.step })))
}

async fn t_done(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Draft>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (j, l) = turn(&s, &id, a, &h, &b.turn)?;
    let (rev, link) = (b.rev, l.id.clone());
    let v = write(&s, &id, &j, &l, b)?;
    let d = Done { name: v.name, note: v.note, picks: v.picks, order: v.order, notes: v.notes, rev, ..Default::default() };
    let r = finish(&s, l, &j.who, d)?;
    super::registro::auto(&s, &link, &j.who);
    Ok(Json(r))
}

#[derive(Deserialize)]
struct Free {
    turn: String,
}

async fn t_free(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Free>) -> Result<StatusCode, ApiErr> {
    own_page(&h)?;
    enter(&s, &id, a)?;
    s.guests().tablets.free(&id, Some(&b.turn));
    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------- dai PC

#[derive(Deserialize)]
struct NewTablet {
    name: String,
    #[serde(default)]
    sign: String,
}

async fn add(State(s): State<Arc<Server>>, Json(b): Json<NewTablet>) -> Result<Json<Tablet>, ApiErr> {
    if !s.portal_enabled() {
        return Err(disabled());
    }
    let one = |t: &str, n| short(&t.replace('\n', " "), n);
    let name = one(&b.name, 40);
    let t = s.guests().tablets.add(if name.is_empty() { "Tablet".into() } else { name }, one(&b.sign, 60));
    t.map(Json).ok_or_else(|| fail(StatusCode::CONFLICT, tr!("troppi tablet: togline uno", "too many tablets: remove one")))
}

async fn remove(State(s): State<Arc<Server>>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    s.guests().tablets.remove(&id).then_some(StatusCode::NO_CONTENT).ok_or_else(removed)
}

async fn free(State(s): State<Arc<Server>>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    s.guests().tablets.free(&id, None).then_some(StatusCode::NO_CONTENT).ok_or_else(removed)
}

#[derive(Deserialize)]
struct Send {
    link: String,
    /// Riprende la scelta di questo cliente; altrimenti ne comincia una.
    #[serde(default)]
    who: Option<String>,
    /// Quello che il negozio sa già del cliente, e il suo listino.
    #[serde(flatten)]
    customer: Customer,
    #[serde(default)]
    mark: bool,
}

async fn send(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<Send>) -> Result<Json<Job>, ApiErr> {
    let g = s.guests();
    g.tablets.get(&id).ok_or_else(removed)?;
    let l = g.open(&b.link).filter(|l| l.kind == Kind::Give).ok_or_else(gone)?;
    if !l.choose {
        return Err(fail(StatusCode::BAD_REQUEST, tr!("su questo lavoro il cliente non può scegliere: permettilo in «Modifica»", "the customer cannot choose on this job: allow it in “Change”")));
    }
    let who = match b.who {
        Some(w) if g.visitor(&l.id, &w).is_some() => w,
        Some(_) => return Err(gone()),
        None => random_hex(8),
    };
    let p = b.customer.prices(&s)?;
    g.note(&l.id, &who, |v| b.customer.put(p, &l, v)).ok_or_else(gone)?;
    let job = Job { link: l.id.clone(), who: who.clone(), mark: b.mark, turn: random_hex(8) };
    if !g.tablets.send(&id, job.clone()) {
        return Err(removed());
    }
    let mark = job.mark && l.mark;
    warm(s.clone(), l, who, mark);
    Ok(Json(job))
}

// ---------------------------------------------------------- anteprime pronte

/// Le anteprime già fatte, accanto a `files`.
pub(super) const CACHE: &str = "anteprime";
/// Sotto questo spazio libero si preparano solo le piccole.
const ROOM: u64 = 5 << 30;

/// Prepara le anteprime una alla volta, prima tutte le piccole: su un server
/// lento il cliente non le aspetta foto per foto. Quelle grandi solo finché
/// stanno in metà dello spazio deciso dal negozio: prima le sue, poi le altre.
fn warm(s: Arc<Server>, l: Link, who: String, mark: bool) {
    let key = format!("{}{who}{mark}", l.id);
    if !lock(&s.guests().tablets.warming).insert(key.clone()) {
        return;
    }
    let rt = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let g = s.guests();
        let folders = g.visitor(&l.id, &who).unwrap_or_default().folders;
        let files = g.view(&l, &folders, true).files;
        // Una grande pesa intorno a 400 KB.
        let big = (g.places.get().cache_mb * 1024 / 2 / 400) as usize;
        for level in [1, 3] {
            if level == 3 && super::free_space(s.data_dir()).is_some_and(|f| f < ROOM) {
                break;
            }
            for f in files.iter().take(if level == 3 { big } else { usize::MAX }) {
                // Lavoro tolto o cambiato di mano nel frattempo.
                if g.open(&l.id).is_none() || g.visitor(&l.id, &who).is_none() {
                    break;
                }
                let _turn = rt.block_on(super::choice::ahead().acquire());
                g.preview(&l, &f.name, level, mark);
            }
        }
        lock(&g.tablets.warming).remove(&key);
        g.trim();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(who: &str) -> Job {
        Job { link: "a".repeat(32), who: who.into(), mark: false, turn: random_hex(8) }
    }

    #[test]
    fn a_family_on_the_same_order() {
        let have: Vec<Item> = ["a.jpg", "b.jpg", "c.jpg"].map(|n| Item { name: n.into(), size: 1 }).into();
        let l: Link = serde_json::from_value(serde_json::json!({ "id": "a", "kind": "give", "title": "", "by": "", "created": 0, "expires": null, "keep_days": 7, "quota": 1, "extra": 500, "formats": [{ "name": "20×30", "price": 600 }] })).unwrap();
        let send = |v: &mut Visitor, who: &str, j: serde_json::Value| apply(v, serde_json::from_value(j).unwrap(), &have, &l, who);
        let mut v = Visitor::default();
        send(&mut v, "papà", serde_json::json!({ "turn": "1", "set": { "a.jpg": { "v": "y", "order": { "20×30": 2, "finto": 3 } }, "x.jpg": { "v": "y" } }, "name": "Demo" }));
        // La mamma non sa niente di a.jpg: resta com'è.
        send(&mut v, "mamma", serde_json::json!({ "turn": "2", "set": { "b.jpg": { "v": "y", "note": "più chiara", "edit": { "crop": [0.1, 0.1, 0.5, 0.5], "bw": true } } }, "phone": "555 0100" }));
        assert_eq!((v.picks.as_slice(), v.extra, v.extra_price), (["a.jpg".to_string(), "b.jpg".into()].as_slice(), 1, Some(500)));
        assert_eq!((v.order.len(), v.order[0].copies, v.order[0].price), (1, 2, Some(600)));
        assert_eq!((v.name.as_str(), v.phone.as_str(), v.by["a.jpg"].as_str(), v.by["b.jpg"].as_str()), ("Demo", "555 0100", "papà", "mamma"));
        assert!(v.edits["b.jpg"].bw && v.notes["b.jpg"] == "più chiara");
        // La figlia cambia idea su a.jpg: vale l'ultima, e le copie vanno via.
        send(&mut v, "figlia", serde_json::json!({ "turn": "3", "set": { "a.jpg": { "v": "n" }, "b.jpg": { "v": "y" } }, "list": "altro" }));
        assert_eq!((v.picks.as_slice(), v.no.as_slice(), v.order.len(), v.extra), (["b.jpg".to_string()].as_slice(), ["a.jpg".to_string()].as_slice(), 0, 0));
        // Scelta e poi tolta: il negozio lo vede, e com'era.
        assert_eq!(v.dropped.iter().map(|(f, d)| (f.as_str(), d.was.contains("×2"))).collect::<Vec<_>>(), [("a.jpg", true)]);
        assert!(v.edits.is_empty() && v.notes.is_empty() && v.prices.is_none());
        // Un listino solo per loro cambia il conto già fatto.
        send(&mut v, "papà", serde_json::json!({ "turn": "1", "set": { "b.jpg": { "v": "y", "order": { "20×30": 1 } } } }));
        let p = super::super::negozio::PriceList { name: "Amici".into(), formats: vec![Format { name: "20×30".into(), price: Some(400), ..Default::default() }], ..Default::default() };
        Customer::default().put(Some(Some(p)), &l, &mut v);
        assert_eq!((v.order[0].price, v.prices_rev, l.clone().terms(Some(&v)).quota), (Some(400), 1, 0));
    }

    #[test]
    fn one_job_on_more_tablets() {
        let d = tempfile::tempdir().unwrap();
        let t = Tablets::new(d.path());
        let (a, b) = (t.add("A".into(), String::new()).unwrap().id, t.add("B".into(), String::new()).unwrap().id);
        assert!(t.send(&a, job("anna")) && t.send(&b, job("bruno")));
        assert!(!t.send("x", job("anna")));
        assert!(t.others(&a, &job("anna")).is_empty());
        // Tutti e due sull'ordine di Anna: ognuno vede l'altro.
        assert!(t.send(&b, job("anna")));
        lock(&t.seen).insert(b.clone(), Instant::now());
        assert_eq!(t.others(&a, &job("anna")), ["B"]);
        assert!(t.get(&a).unwrap().job.is_some());
        assert_eq!(t.get(&b).unwrap().job.unwrap().who, "anna");
        // Le foto già caricate valgono solo per il giro di adesso.
        let turn = t.get(&b).unwrap().job.unwrap().turn;
        for (say, want) in [(turn, serde_json::json!(80)), ("vecchio".into(), serde_json::Value::Null)] {
            lock(&t.ready).insert(b.clone(), (say, 80));
            assert_eq!(t.view()[1]["ready"], want);
        }
        // Un tablet rimasto indietro non chiude il giro di un altro cliente.
        t.free(&b, Some("vecchio"));
        assert!(t.get(&b).unwrap().job.is_some());
        t.forget(&"a".repeat(32), Some("bruno"));
        assert!(t.get(&b).unwrap().job.is_some());
        // Dopo un riavvio è tutto come prima.
        let t = Tablets::new(d.path());
        assert_eq!(t.get(&b).unwrap().job.unwrap().who, "anna");
        t.forget(&"a".repeat(32), None);
        assert!(t.get(&b).unwrap().job.is_none());
        assert!(t.remove(&b) && !t.remove(&b) && t.get(&b).is_none());
    }

    #[test]
    fn only_its_own_paths_are_open() {
        assert!(public_path("/api/v1/t/abc/draft"));
        assert!(!public_path("/api/v1/tablets") && !public_path("/api/v1/tablets/abc/job"));
        assert!(!super::super::guests::public_path("/api/v1/t/abc"), "non dal Wi-Fi dei clienti");
    }
}
