//! Tablet del negozio (dalla 0.4.12): si collega una volta sola e resta sul
//! banco. Dal PC gli si manda un lavoro da consegnare ([`Kind::Give`]) e si apre
//! da solo; il cliente sceglie, conferma, e il tablet torna libero.
//!
//! L'indirizzo contiene 128 bit casuali e apre solo il lavoro del momento. La
//! scelta sta sul server mentre si fa: se il tablet si spegne non si perde
//! niente, e si può riprendere su un altro. Solo dalla rete locale: da fuori
//! ([`super::guests::outside`]) e dal Wi‑Fi dei clienti queste strade non ci sono.

use super::guests::{finish, gone, items, own_page, short, Done, Kind, Line, Link};
use super::{disabled, fail, local_ip, lock, random_hex, safe_name, ApiErr, FileQuery};
use crate::server::Server;
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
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
    /// Lavori di cui si stanno preparando le anteprime.
    warming: Mutex<HashSet<String>>,
}

impl Tablets {
    pub fn new(data_dir: &FsPath) -> Self {
        let file = data_dir.join(FILE);
        let list = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, list: Mutex::new(list), seen: Mutex::default(), warming: Mutex::default() }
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

    /// Una scelta sta su un tablet solo: se era su un altro, quello si libera.
    fn send(&self, id: &str, job: Job) -> bool {
        self.change(|l| {
            if !l.iter().any(|t| t.id == id) {
                return false;
            }
            for t in l.iter_mut() {
                if t.id == id {
                    t.job = Some(job.clone());
                } else if t.job.as_ref().is_some_and(|j| j.who == job.who && j.link == job.link) {
                    t.job = None;
                }
            }
            true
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

    pub fn view(&self) -> serde_json::Value {
        let seen = lock(&self.seen);
        let l = lock(&self.list);
        l.iter().map(|t| serde_json::json!({ "id": t.id, "name": t.name, "sign": t.sign, "job": t.job, "online": seen.get(&t.id).is_some_and(|i| i.elapsed() < ALIVE) })).collect()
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
}

async fn t_state(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<StateQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let t = enter(&s, &id, a)?;
    lock(&s.guests().tablets.seen).insert(id, Instant::now());
    let Some((j, l)) = at_work(&s, &t) else {
        return Ok(Json(serde_json::json!({ "key": "", "name": t.name, "sign": t.sign, "job": null })));
    };
    let dir = s.guests().folder(&l.id, "").ok_or_else(gone)?;
    let n = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
    let key = format!("{}.{}.{n}", j.turn, l.rev);
    if key == q.key {
        return Ok(Json(serde_json::json!({ "key": key, "same": true })));
    }
    let v = s.guests().visitor(&l.id, &j.who).unwrap_or_default();
    Ok(Json(serde_json::json!({
        "key": key, "name": t.name, "sign": t.sign,
        "job": {
            "turn": j.turn, "title": l.title, "rev": l.rev, "quota": l.quota, "extra": l.extra, "formats": l.formats, "currency": l.currency, "files": items(&dir),
            "mine": { "name": v.name, "note": v.note, "picks": v.picks, "maybe": v.maybe, "no": v.no, "order": v.order, "notes": v.notes, "done": v.done, "number": v.number },
        },
    })))
}

async fn t_file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<FileQuery>) -> Result<Response, ApiErr> {
    let t = enter(&s, &id, a)?;
    let (j, l) = at_work(&s, &t).ok_or_else(gone)?;
    let (Some(n), Some(d)) = (safe_name(&name), s.guests().dir(&l.id)) else { return Err(gone()) };
    let level = if q.thumb == Some(3) { 3 } else { 1 };
    let mark = (j.mark && l.mark).then(|| d.join("mark.png"));
    let mut r = crate::thumb::serve_cached(d.join("files").join(n), level, mark, d.join(CACHE)).await;
    // Il tablet passa di mano: le foto non ci restano per giorni.
    if r.status().is_success() {
        r.headers_mut().insert(header::CACHE_CONTROL, axum::http::HeaderValue::from_static("private, max-age=1800"));
    }
    Ok(r)
}

#[derive(Deserialize)]
struct Draft {
    turn: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    picks: Vec<String>,
    #[serde(default)]
    maybe: Vec<String>,
    #[serde(default)]
    no: Vec<String>,
    #[serde(default)]
    order: Vec<Line>,
    #[serde(default)]
    notes: BTreeMap<String, String>,
    /// Alla conferma: la versione del lavoro che il cliente aveva davanti.
    #[serde(default)]
    rev: Option<u32>,
}

/// Il giro di `turn`, se è ancora quello del tablet.
fn turn(s: &Server, id: &str, a: SocketAddr, h: &HeaderMap, turn: &str) -> Result<(Job, Link), ApiErr> {
    own_page(h)?;
    let t = enter(s, id, a)?;
    at_work(s, &t).filter(|(j, _)| j.turn == turn).ok_or_else(|| fail(StatusCode::GONE, tr!("il negozio ha chiuso questo lavoro", "the shop has closed this job")))
}

/// La scelta a metà: il negozio la vede crescere.
async fn t_draft(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Draft>) -> Result<StatusCode, ApiErr> {
    let (j, l) = turn(&s, &id, a, &h, &b.turn)?;
    let have = items(&s.guests().folder(&l.id, "").ok_or_else(gone)?);
    let known: HashSet<&str> = have.iter().map(|f| f.name.as_str()).collect();
    let only = |v: Vec<String>| v.into_iter().filter(|n| known.contains(n.as_str())).collect::<Vec<_>>();
    let (picks, maybe, no) = (only(b.picks), only(b.maybe), only(b.no));
    let mut order = super::guests::order(b.order, &have, &l.formats);
    order.retain(|o| picks.contains(&o.file));
    let notes = super::guests::notes(b.notes, &have);
    s.guests()
        .note(&l.id, &j.who, |v| {
            (v.name, v.note) = (short(&b.name, 60), short(&b.note, 1000));
            (v.picks, v.maybe, v.no, v.order, v.notes) = (picks, maybe, no, order, notes);
            (v.done, v.ready) = (false, false);
            v.low.clear();
            v.price_extra(&l);
        })
        .ok_or_else(gone)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn t_done(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, Json(b): Json<Draft>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (j, l) = turn(&s, &id, a, &h, &b.turn)?;
    let d = Done { name: b.name, note: b.note, picks: b.picks, order: b.order, notes: b.notes, low: vec![], rev: b.rev };
    finish(&s, l, &j.who, d).map(Json)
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
    /// Nome del cliente, se il negozio lo sa già.
    #[serde(default)]
    name: String,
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
    let name = short(&b.name, 60);
    g.note(&l.id, &who, |v| {
        if !name.is_empty() {
            v.name = name;
        }
    })
    .ok_or_else(gone)?;
    let job = Job { link: l.id.clone(), who, mark: b.mark, turn: random_hex(8) };
    if !g.tablets.send(&id, job.clone()) {
        return Err(removed());
    }
    warm(s.clone(), l.id, job.mark && l.mark);
    Ok(Json(job))
}

// ---------------------------------------------------------- anteprime pronte

/// Le anteprime già fatte, accanto a `files`.
const CACHE: &str = "anteprime";
/// Sotto questo spazio libero si preparano solo le piccole.
const ROOM: u64 = 5 << 30;

/// Prepara le anteprime una alla volta, prima tutte le piccole: su un server
/// lento il cliente non le aspetta foto per foto.
fn warm(s: Arc<Server>, link: String, mark: bool) {
    let key = format!("{link}{mark}");
    if !lock(&s.guests().tablets.warming).insert(key.clone()) {
        return;
    }
    tokio::task::spawn_blocking(move || {
        let g = s.guests();
        let Some(d) = g.dir(&link) else { return };
        let (dir, m) = (d.join("files"), mark.then(|| d.join("mark.png")));
        for level in [1, 3] {
            if level == 3 && super::free_space(s.data_dir()).is_some_and(|f| f < ROOM) {
                break;
            }
            for f in items(&dir) {
                // Lavoro tolto nel frattempo.
                if g.open(&link).is_none() {
                    break;
                }
                crate::thumb::cached(&dir.join(f.name), level, m.as_deref(), &d.join(CACHE));
            }
        }
        lock(&g.tablets.warming).remove(&key);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(who: &str) -> Job {
        Job { link: "a".repeat(32), who: who.into(), mark: false, turn: random_hex(8) }
    }

    #[test]
    fn one_choice_on_one_tablet() {
        let d = tempfile::tempdir().unwrap();
        let t = Tablets::new(d.path());
        let (a, b) = (t.add("A".into(), String::new()).unwrap().id, t.add("B".into(), String::new()).unwrap().id);
        assert!(t.send(&a, job("anna")) && t.send(&b, job("bruno")));
        assert!(!t.send("x", job("anna")));
        // Riprendendola sull'altro, il primo si libera.
        assert!(t.send(&b, job("anna")));
        assert!(t.get(&a).unwrap().job.is_none());
        assert_eq!(t.get(&b).unwrap().job.unwrap().who, "anna");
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
