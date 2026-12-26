//! LanChoice: quello che va dal server ai tablet dello studio. Un evento può
//! leggere le foto da una o più cartelle ([`super::posti`]) invece di averne
//! una copia: alcune uguali per tutti («Chiesa»), altre con dentro una
//! cartella per ogni cliente. Scelte, ordine e prezzi stanno sul server, e
//! l'evento resta finché il negozio non lo elimina.
//!
//! Una foto letta da una cartella si chiama `chiave/percorso/file.jpg`: la
//! chiave è della cartella e non cambia mai, così le scelte restano anche se
//! il NAS cambia indirizzo.

use super::guests::{gone, items, short, Guests, Item, Kind, Link, Visitor};
use super::ordine::Group;
use super::posti::{self, Look, Place};
use super::{admin, fail, lock, safe_name, ApiErr};
use crate::server::{AuthClient, Server};
use axum::extract::{ConnectInfo, Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const MAX_SOURCES: usize = 40;
/// Le foto di un evento mandate alla pagina del PC: di più non ne mostra.
const SHOWN: usize = 500;
/// Le anteprime più vecchie si rifanno al bisogno.
const KEEP: Duration = Duration::from_secs(3 * 86400);

/// Una cartella di un evento.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// Il primo pezzo del nome delle sue foto. La dà il server.
    #[serde(default)]
    pub key: String,
    pub place: String,
    /// Dentro `place`, con `/`.
    #[serde(default)]
    pub path: String,
    /// Come la legge il cliente.
    #[serde(default)]
    pub name: String,
    /// Ha dentro una cartella per ogni cliente.
    #[serde(default)]
    pub each: bool,
    /// Con `each`: le sottocartelle che non sono di un cliente.
    #[serde(default)]
    pub skip: Vec<String>,
    /// Solo le foto sciolte, non le sottocartelle.
    #[serde(default)]
    pub flat: bool,
}

impl Source {
    /// La foto `rel` si può vedere? `folders`: le cartelle del cliente;
    /// `None` è il negozio, che vede tutto.
    fn shows(&self, rel: &str, folders: Option<&[String]>) -> bool {
        match rel.split_once('/') {
            None => !self.each,
            Some((first, _)) if self.each => !self.skip.iter().any(|s| s == first) && folders.is_none_or(|f| f.iter().any(|x| x == first)),
            Some(_) => !self.flat,
        }
    }

    /// Il gruppo in cui sta di suo.
    fn home(&self, rel: &str) -> String {
        let mut v: Vec<&str> = rel.split('/').collect();
        v.pop();
        if !self.each {
            v.insert(0, &self.name);
        }
        short(&v.join(" · "), 60)
    }
}

/// Le foto di un evento per chi le guarda.
#[derive(Default)]
pub struct View {
    pub files: Vec<Item>,
    pub groups: Vec<Group>,
    /// Una cartella non si legge.
    pub error: Option<String>,
    /// Cambia quando cambia qualcosa.
    pub stamp: u64,
    /// Tutte le cartelle sono state lette almeno una volta.
    pub known: bool,
}

/// Le cartelle pulite: percorsi validi, chiavi uniche; quelle che c'erano già
/// in `old` tengono la loro.
pub fn tidy(new: Vec<Source>, old: &[Source]) -> Result<Vec<Source>, String> {
    let same = |a: &Source, b: &Source| (&a.place, &a.path, a.each, a.flat) == (&b.place, &b.path, b.each, b.flat);
    let mut used: HashSet<String> = old.iter().map(|s| s.key.to_lowercase()).collect();
    let mut out: Vec<Source> = Vec::new();
    for mut s in new.into_iter().take(MAX_SOURCES) {
        s.path = s.path.split('/').filter(|c| !c.is_empty()).collect::<Vec<_>>().join("/");
        if posti::inside(std::path::Path::new(""), &s.path).is_none() {
            return Err(tr!("percorso non valido", "invalid path").into());
        }
        if out.iter().any(|o| same(o, &s)) {
            continue;
        }
        let last = s.path.rsplit('/').next().unwrap_or_default().to_string();
        s.name = short(&s.name.replace(['\n', '/'], " "), 40);
        if s.name.is_empty() {
            s.name = short(if last.is_empty() { tr!("Foto", "Photos") } else { &last }, 40);
        }
        s.key = match old.iter().find(|o| same(o, &s)) {
            Some(o) => o.key.clone(),
            None => {
                let base = safe_name(if last.is_empty() { &s.name } else { &last }).unwrap_or_else(|| "foto".into());
                let k = (1..).map(|i| if i == 1 { base.clone() } else { format!("{base} ({i})") }).find(|k| !used.contains(&k.to_lowercase())).unwrap_or_default();
                used.insert(k.to_lowercase());
                k
            }
        };
        out.push(s);
    }
    Ok(out)
}

impl Link {
    fn source<'a>(&'a self, name: &'a str) -> Option<(&'a Source, &'a str)> {
        let (key, rel) = name.split_once('/')?;
        self.sources.iter().find(|s| s.key == key).map(|s| (s, rel))
    }
}

impl Guests {
    fn look(&self, s: &Source, wait: bool) -> Look {
        match self.places.place(&s.place) {
            None => Look { error: Some(tr!("questa cartella è stata tolta da LanChoice", "this folder has been removed from LanChoice").into()), ..Default::default() },
            Some(p) if wait => self.places.wait(&p, &s.path),
            Some(p) => self.places.look(&p, &s.path),
        }
    }

    /// Le foto di `l` per chi ha le cartelle `folders`, nell'ordine del
    /// negozio: prima le sue, poi quelle uguali per tutti. Senza `wait` torna
    /// subito quello che si sa.
    pub fn view(&self, l: &Link, folders: &[String], wait: bool) -> View {
        if l.sources.is_empty() {
            let layout = self.layout(&l.id, "");
            let list = self.folder(&l.id, "").map(|d| items(&d)).unwrap_or_default();
            let stamp = (list.len() as u64) << 32 | u64::from(layout.rev);
            let (files, groups) = layout.arrange(list, |_| String::new());
            return View { files, groups, stamp, known: true, error: None };
        }
        let looks: Vec<(&Source, Look)> = l.sources.iter().map(|s| (s, self.look(s, wait))).collect();
        let mut v = View { known: looks.iter().all(|x| x.1.known), ..Default::default() };
        v.error = looks.iter().find_map(|x| x.1.error.clone());
        for x in &looks {
            v.stamp = v.stamp.wrapping_mul(1009).wrapping_add(x.1.version ^ u64::from(crc32fast::hash(format!("{}{}", x.0.key, x.0.name).as_bytes())) << 20);
        }
        let mut part = |scope: &str| {
            let mut home = HashMap::new();
            let mut list = Vec::new();
            for (s, look) in looks.iter().filter(|x| x.0.each != scope.is_empty()) {
                for e in look.list.iter().filter(|e| s.shows(&e.rel, Some(&[scope.to_string()]))) {
                    let name = format!("{}/{}", s.key, e.rel);
                    home.insert(name.clone(), s.home(&e.rel));
                    list.push(Item { name, size: e.size });
                }
            }
            let layout = self.layout(&l.id, scope);
            v.stamp = v.stamp.wrapping_mul(1009).wrapping_add(u64::from(layout.rev));
            let (f, g) = layout.arrange(list, |n| home.get(n).cloned().unwrap_or_default());
            let left = f.len() - g.iter().map(|g| g.n).sum::<usize>();
            v.files.extend(f);
            v.groups.extend(g);
            if left > 0 {
                v.groups.push(Group { name: String::new(), n: left });
            }
        };
        for f in folders.iter().filter(|f| !f.is_empty()) {
            part(f);
        }
        part("");
        if v.groups.iter().all(|g| g.name.is_empty()) {
            v.groups.clear();
        }
        v
    }

    /// Il file di una foto, se `folders` la può vedere.
    pub fn path_of(&self, l: &Link, folders: Option<&[String]>, name: &str) -> Option<PathBuf> {
        if l.sources.is_empty() {
            return Some(self.folder(&l.id, "")?.join(safe_name(name)?));
        }
        let (s, rel) = l.source(name)?;
        if !s.shows(rel, folders) || !crate::thumb::can(std::path::Path::new(rel)) {
            return None;
        }
        self.places.root(&self.places.place(&s.place)?, &format!("{}/{rel}", s.path))
    }

    /// L'anteprima di una foto. Se la sua cartella non risponde vale quella
    /// già fatta: un NAS spento può far aspettare mezzo minuto a foto.
    pub fn preview(&self, l: &Link, name: &str, level: u8, mark: bool) -> Option<Vec<u8>> {
        let d = self.dir(&l.id)?;
        let (p, m, dir) = (self.path_of(l, None, name)?, mark.then(|| d.join("mark.png")), d.join(super::tablets::CACHE));
        if l.source(name).is_some_and(|(s, _)| self.look(s, false).error.is_some()) {
            return crate::thumb::kept(&p, level, mark, &dir);
        }
        crate::thumb::cached(&p, level, m.as_deref(), &dir)
    }

    /// Le foto che `v` può scegliere. Se una cartella non risponde valgono
    /// quelle di `asked`: una scelta non si perde perché il NAS è spento.
    pub fn have<'a>(&self, l: &Link, v: &Visitor, asked: impl Iterator<Item = &'a String>) -> Vec<Item> {
        let got = self.view(l, &v.folders, false);
        let mut files = got.files;
        if !got.known || got.error.is_some() {
            let known: HashSet<String> = files.iter().map(|f| f.name.clone()).collect();
            let more: Vec<Item> = asked.filter(|n| !known.contains(*n) && self.path_of(l, Some(&v.folders), n).is_some()).map(|n| Item { name: n.clone(), size: 0 }).collect();
            files.extend(more);
        }
        files
    }

    /// Le cartelle dei clienti, con quante foto hanno.
    fn people(&self, l: &Link, wait: bool) -> Vec<(String, usize)> {
        let mut n: BTreeMap<String, usize> = BTreeMap::new();
        for s in l.sources.iter().filter(|s| s.each) {
            for e in self.look(s, wait).list.iter().filter(|e| s.shows(&e.rel, None)) {
                if let Some((f, _)) = e.rel.split_once('/') {
                    *n.entry(f.to_string()).or_default() += 1;
                }
            }
        }
        let mut v: Vec<_> = n.into_iter().collect();
        v.sort_by_cached_key(|x| posti::natural(&x.0));
        v
    }

    /// Mette le anteprime dentro lo spazio deciso dal negozio.
    pub fn trim(&self) -> u64 {
        let max = self.places.get().cache_mb << 20;
        let mut all: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for e in std::fs::read_dir(self.root()).into_iter().flatten().flatten() {
            for d in [super::tablets::CACHE, super::ritocco::DIR] {
                for f in std::fs::read_dir(e.path().join(d)).into_iter().flatten().flatten() {
                    if let Ok(m) = f.metadata() {
                        all.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), f.path()));
                    }
                }
            }
        }
        all.sort();
        let mut used: u64 = all.iter().map(|x| x.1).sum();
        for (t, n, p) in all {
            if (used > max || t.elapsed().is_ok_and(|e| e > KEEP)) && std::fs::remove_file(p).is_ok() {
                used -= n;
            }
        }
        used
    }
}

/// Quello che l'elenco degli eventi dice dei clienti, senza rileggere tutto.
#[derive(Clone, Default, Serialize)]
struct Crowd {
    people: usize,
    done: usize,
    picks: usize,
    /// Per la ricerca.
    names: Vec<String>,
    /// I numeri da mostrare al banco.
    #[serde(skip)]
    orders: Vec<Order>,
}

/// Un ordine sullo schermo dei numeri: chi, quale, se è pronto.
#[derive(Clone, Serialize)]
pub struct Order {
    k: String,
    n: u32,
    ready: bool,
    at: u64,
}

/// Gli ordini confermati sui tablet.
pub fn orders(g: &Guests) -> Vec<Order> {
    g.list().into_iter().filter(|l| l.kind == Kind::Give && !l.booth).flat_map(|l| crowd(g, &l.id).orders).collect()
}

/// Memoria di [`Crowd`]: vale finché la cartella delle scelte non cambia.
#[derive(Default)]
pub struct Crowds(Mutex<HashMap<String, (SystemTime, Crowd)>>);

fn crowd(g: &Guests, id: &str) -> Crowd {
    let at = g.dir(id).and_then(|d| std::fs::metadata(d.join("in")).ok()).and_then(|m| m.modified().ok());
    if let (Some(at), Some((t, c))) = (at, lock(&g.crowds.0).get(id)) {
        if at == *t {
            return c.clone();
        }
    }
    let v = g.visitors(id);
    let names = v.iter().flat_map(|v| [v.name.clone()].into_iter().chain(v.folders.clone()).chain([if v.number > 0 { v.number.to_string() } else { String::new() }])).filter(|n| !n.is_empty()).collect();
    let c = Crowd { people: v.len(), done: v.iter().filter(|v| v.done).count(), picks: v.iter().map(|v| v.picks.len()).sum(), names, orders: v.iter().filter(|v| v.done && v.number > 0).map(|v| Order { k: format!("{id} {}", v.id), n: v.number, ready: v.ready, at: v.at }).collect() };
    // Appena scritta può cambiare ancora nello stesso istante.
    if let Some(at) = at.filter(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(3))) {
        lock(&g.crowds.0).insert(id.into(), (at, c.clone()));
    }
    c
}

// ------------------------------------------------------------ dai PC

pub fn routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{get, post, put};
    axum::Router::new()
        .route("/api/v1/choice", get(list))
        .route("/api/v1/choice/order", put(order))
        .route("/api/v1/choice/places", get(places).post(save_place))
        .route("/api/v1/choice/places/{id}", axum::routing::delete(del_place))
        .route("/api/v1/choice/cache", put(cache))
        .route("/api/v1/choice/browse", get(browse))
        .route("/api/v1/choice/{id}", get(one))
        .route("/api/v1/choice/{id}/pause", post(pause))
        .route("/api/v1/choice/{id}/sources", put(set_sources))
}

fn broken(e: impl ToString) -> ApiErr {
    fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn heavy<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, ApiErr> {
    tokio::task::spawn_blocking(f).await.map_err(broken)
}

async fn list(State(s): State<Arc<Server>>) -> Result<Json<serde_json::Value>, ApiErr> {
    let s2 = s.clone();
    let (links, tablets) = heavy(move || {
        let g = s2.guests();
        let st = g.places.get();
        let mut l: Vec<Link> = g.list().into_iter().filter(|l| l.kind == Kind::Give && !l.booth).collect();
        // I nuovi in cima, gli altri dove li ha messi il negozio.
        let at: HashMap<&str, usize> = st.order.iter().enumerate().map(|(i, x)| (x.as_str(), i + 1)).collect();
        l.sort_by_key(|x| at.get(x.id.as_str()).copied().unwrap_or(0));
        // Chi sta scegliendo adesso, tablet per tablet.
        let mut tablets = g.tablets.view();
        for t in tablets.as_array_mut().into_iter().flatten() {
            let (id, who) = (t["job"]["link"].as_str().unwrap_or_default(), t["job"]["who"].as_str().unwrap_or_default());
            if let (Some(l), Some(v)) = (l.iter().find(|l| l.id == id), g.visitor(id, who)) {
                t["now"] = serde_json::json!({ "title": l.title, "name": v.name, "done": v.done, "picks": v.picks.len(), "quota": v.prices.as_ref().map_or(l.quota, |p| p.quota) });
            }
        }
        let links: Vec<_> = l
            .into_iter()
            .map(|l| {
                let c = crowd(g, &l.id);
                serde_json::json!({ "link": l, "crowd": c })
            })
            .collect();
        (links, tablets)
    })
    .await?;
    let g = s.guests();
    Ok(Json(serde_json::json!({ "enabled": s.portal_enabled(), "bases": super::lan_urls(&s), "links": links, "tablets": tablets, "outside": g.outside_view() })))
}

/// Un evento con tutto dentro.
async fn one(State(s): State<Arc<Server>>, Path(id): Path<String>) -> Result<Json<serde_json::Value>, ApiErr> {
    let l = s.guests().get(&id).filter(|l| l.kind == Kind::Give).ok_or_else(gone)?;
    heavy(move || {
        let g = s.guests();
        let mut v = g.view(&l, &[], true);
        let total = v.files.len();
        let who = g.visitors(&l.id);
        let mut files: Vec<Item> = Vec::new();
        if !l.sources.is_empty() {
            // Le prime da mostrare, più quelle che i clienti hanno toccato.
            let mut more: HashSet<&String> = who.iter().flat_map(|w| w.picks.iter().chain(w.dropped.keys())).collect();
            files = v.files.drain(..).enumerate().filter(|(i, f)| more.remove(&f.name) || *i < SHOWN).map(|x| x.1).collect();
            let sizes: HashMap<String, u64> = l.sources.iter().filter(|s| s.each).flat_map(|s| g.look(s, false).list.iter().map(|e| (format!("{}/{}", s.key, e.rel), e.size)).collect::<Vec<_>>()).filter(|(n, _)| more.contains(n)).collect();
            files.extend(more.into_iter().map(|n| Item { name: n.clone(), size: sizes.get(n).copied().unwrap_or(0) }));
        } else {
            files.append(&mut v.files);
        }
        let people: Vec<_> = g.people(&l, true).into_iter().map(|(name, photos)| serde_json::json!({ "name": name, "photos": photos })).collect();
        let sources: Vec<_> = l
            .sources
            .iter()
            .map(|x| {
                let (look, p) = (g.look(x, false), g.places.place(&x.place).unwrap_or_default());
                serde_json::json!({ "source": x, "name": x.name, "each": x.each, "at": shown(&p, &x.path), "error": look.error })
            })
            .collect();
        let visitors: Vec<_> = who.into_iter().map(|v| super::guests::visitor_view(v, vec![])).collect();
        Json(serde_json::json!({ "link": l, "files": files, "total": total, "groups": v.groups, "visitors": visitors, "people": people, "sources": sources, "error": v.error }))
    })
    .await
}

/// Il percorso come lo scrive chi usa quel computer.
fn shown(p: &Place, rel: &str) -> String {
    let win = p.path.contains('\\');
    let rel = if win { rel.replace('/', "\\") } else { rel.to_string() };
    let sep = if win { "\\" } else { "/" };
    if rel.is_empty() { p.path.clone() } else { format!("{}{sep}{rel}", p.path.trim_end_matches(['/', '\\'])) }
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<String>,
}

async fn order(State(s): State<Arc<Server>>, Json(b): Json<Ids>) -> Result<StatusCode, ApiErr> {
    let real: HashSet<String> = s.guests().list().into_iter().map(|l| l.id).collect();
    s.guests().places.set(|x| x.order = b.ids.into_iter().filter(|i| real.contains(i)).collect()).map_err(broken)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Pause {
    on: bool,
}

/// In pausa i tablet non lo aprono; non si perde niente.
async fn pause(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<Pause>) -> Result<StatusCode, ApiErr> {
    let l = s.guests().tune(&id, |l| l.paused = b.on).ok_or_else(gone)?;
    tracing::info!("LanChoice: «{}» {}", l.title, if b.on { "in pausa" } else { "di nuovo attivo" });
    Ok(StatusCode::NO_CONTENT)
}

/// Le cartelle chieste, se stanno dentro quelle aperte a LanChoice.
pub fn sources_of(s: &Server, new: Vec<Source>, old: &[Source]) -> Result<Vec<Source>, ApiErr> {
    let places = s.guests().places.get().places;
    if new.iter().any(|n| !places.iter().any(|p| p.id == n.place) && !old.iter().any(|o| o.place == n.place)) {
        return Err(fail(StatusCode::NOT_FOUND, tr!("questa cartella è stata tolta da LanChoice", "this folder has been removed from LanChoice")));
    }
    tidy(new, old).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
}

#[derive(Deserialize)]
struct Sources {
    sources: Vec<Source>,
}

/// Aggiunge, toglie o rinomina le cartelle di un evento. Le scelte restano.
async fn set_sources(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<Sources>) -> Result<StatusCode, ApiErr> {
    // Da una copia a una cartella, o al contrario, le scelte non varrebbero più.
    let old = s.guests().get(&id).filter(|l| !l.sources.is_empty()).ok_or_else(gone)?;
    let new = sources_of(&s, b.sources, &old.sources)?;
    if new.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, tr!("serve almeno una cartella", "at least one folder is needed")));
    }
    for (o, n) in old.sources.iter().filter_map(|o| Some((o, new.iter().find(|n| n.key == o.key && !n.each && n.name != o.name)?))) {
        s.guests().rename_groups(&id, &o.name, &n.name);
    }
    s.guests().tune(&id, |l| l.sources = new).ok_or_else(gone)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn places(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    let boss = admin(&who, a).is_ok();
    heavy(move || {
        let g = s.guests();
        let st = g.places.get();
        let used = g.trim();
        let links = g.list();
        let v: Vec<_> = st
            .places
            .iter()
            .map(|p| {
                let n = links.iter().filter(|l| l.sources.iter().any(|x| x.place == p.id)).count();
                serde_json::json!({ "id": p.id, "name": p.name, "path": p.path, "user": if boss { p.user.as_str() } else { "" }, "secret": boss && !p.password.is_empty(), "events": n })
            })
            .collect();
        Json(serde_json::json!({ "places": v, "cache": { "used": used, "mb": st.cache_mb }, "admin": boss }))
    })
    .await
}

#[derive(Deserialize)]
struct NewPlace {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    path: String,
    #[serde(default)]
    user: String,
    /// `None`: quella di prima.
    #[serde(default)]
    password: Option<String>,
}

/// Solo dal server: è lui che dice quali cartelle si possono leggere.
async fn save_place(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>, Json(b): Json<NewPlace>) -> Result<Json<serde_json::Value>, ApiErr> {
    admin(&who, a)?;
    let bad = |e: String| fail(StatusCode::BAD_REQUEST, e);
    let old = s.guests().places.place(&b.id);
    let path = posti::clean(&b.path).map_err(bad)?;
    let last = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let user = short(&b.user, 120);
    let p = Place {
        id: old.as_ref().map_or_else(posti::new_id, |o| o.id.clone()),
        name: Some(short(&b.name.replace('\n', " "), 40)).filter(|n| !n.is_empty()).unwrap_or_else(|| short(&last, 40)),
        path,
        password: if user.is_empty() { String::new() } else { b.password.or_else(|| old.map(|o| o.password)).filter(|p| !p.contains(['\n', '\r'])).unwrap_or_default() },
        user,
    };
    heavy(move || {
        let g = s.guests();
        let n = g.places.test(&p).map_err(bad)?;
        g.places
            .set(|x| match x.places.iter_mut().find(|o| o.id == p.id) {
                Some(o) => *o = p.clone(),
                None => x.places.push(p.clone()),
            })
            .map_err(broken)?;
        g.places.forget(&p.id);
        tracing::info!("LanChoice: cartella «{}» aggiunta, {n} sottocartelle", p.name);
        Ok(Json(serde_json::json!({ "id": p.id, "path": p.path, "dirs": n })))
    })
    .await?
}

/// Toglie una cartella: le foto non si toccano.
async fn del_place(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    admin(&who, a)?;
    s.guests().places.set(|x| x.places.retain(|p| p.id != id)).map_err(broken)?;
    heavy(move || s.guests().places.release(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Cache {
    mb: u64,
}

async fn cache(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>, Json(b): Json<Cache>) -> Result<StatusCode, ApiErr> {
    admin(&who, a)?;
    s.guests().places.set(|x| x.cache_mb = b.mb.clamp(50, 100_000)).map_err(broken)?;
    heavy(move || s.guests().trim()).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Browse {
    place: String,
    #[serde(default)]
    path: String,
}

async fn browse(State(s): State<Arc<Server>>, Query(q): Query<Browse>) -> Result<Json<serde_json::Value>, ApiErr> {
    let p = s.guests().places.place(&q.place).ok_or_else(gone)?;
    // Una alla volta: un NAS spento può tenere occupato a lungo.
    static TURN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _turn = TURN.acquire().await;
    let at = shown(&p, &q.path);
    let work = heavy(move || s.guests().places.browse(&p, &q.path));
    let r = tokio::time::timeout(Duration::from_secs(40), work).await.map_err(|_| fail(StatusCode::GATEWAY_TIMEOUT, tr!("la cartella non risponde", "the folder is not answering")))?;
    let (dirs, photos) = r?.map_err(|e| fail(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(serde_json::json!({ "dirs": dirs, "photos": photos, "at": at })))
}

/// [`Guests::preview`] come risposta, poche alla volta.
pub async fn preview(s: &Arc<Server>, l: Link, name: String, level: u8, mark: bool) -> Response {
    static TURN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    /// Byte dati dall'ultima pulizia.
    static GIVEN: AtomicU64 = AtomicU64::new(0);
    let _turn = TURN.acquire().await;
    let s = s.clone();
    let work = move || {
        let j = s.guests().preview(&l, &name, level, mark)?;
        // I tablet le prendono tutte in fila: lo spazio non aspetta mezz'ora.
        if GIVEN.fetch_add(j.len() as u64, Ordering::Relaxed) > 64 << 20 {
            GIVEN.store(0, Ordering::Relaxed);
            s.guests().trim();
        }
        Some(j)
    };
    match tokio::task::spawn_blocking(work).await {
        Ok(Some(j)) => ([(header::CONTENT_TYPE, "image/jpeg")], j).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Il turno di chi prepara le foto in anticipo: chi ne sta guardando una non
/// deve aspettare, neanche su un server piccolo.
pub fn ahead() -> &'static tokio::sync::Semaphore {
    static AHEAD: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    AHEAD.get_or_init(|| tokio::sync::Semaphore::new((std::thread::available_parallelism().map_or(1, usize::from) / 2).clamp(1, 3)))
}

/// Una pulizia ogni tanto, non a ogni giro.
pub fn sometimes(g: &Guests) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut l = lock(&LAST);
    if l.is_none_or(|t| t.elapsed() > Duration::from_secs(1800)) {
        *l = Some(Instant::now());
        drop(l);
        g.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> (tempfile::TempDir, Guests, Link) {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("nas");
        for f in ["Cresima/Chiesa/DSC_1.jpg", "Cresima/Chiesa/Altare/DSC_1.jpg", "Cresima/Individuali/Rossi/DSC_1.jpg", "Cresima/Individuali/Rossi/DSC_2.jpg", "Cresima/Individuali/Bianchi/DSC_1.jpg", "Cresima/Individuali/sciolta.jpg"] {
            let p = src.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"12345").unwrap();
        }
        let g = Guests::new(d.path());
        g.places.set(|x| x.places.push(Place { id: "a".into(), name: "NAS".into(), path: src.to_string_lossy().into(), ..Default::default() })).unwrap();
        let s = |path: &str, each| Source { place: "a".into(), path: path.into(), each, ..Default::default() };
        let sources = tidy(vec![s("Cresima/Chiesa", false), s("/Cresima//Individuali/", true)], &[]).unwrap();
        let mut l: Link = serde_json::from_value(serde_json::json!({ "id": "", "kind": "give", "title": "Cresima", "by": "", "created": 0, "expires": null, "keep_days": 7, "choose": true })).unwrap();
        l.sources = sources;
        let l = g.create(l, None).unwrap();
        (d, g, l)
    }

    #[test]
    fn everyone_sees_theirs_and_the_shared_ones() {
        let (_d, g, l) = world();
        let rossi = ["Rossi".to_string()];
        let v = g.view(&l, &rossi, true);
        assert_eq!(v.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Individuali/Rossi/DSC_1.jpg", "Individuali/Rossi/DSC_2.jpg", "Chiesa/DSC_1.jpg", "Chiesa/Altare/DSC_1.jpg"]);
        assert_eq!(v.groups.iter().map(|g| (g.name.as_str(), g.n)).collect::<Vec<_>>(), [("Rossi", 2), ("Chiesa", 1), ("Chiesa · Altare", 1)]);
        assert_eq!(g.people(&l, true), [("Bianchi".to_string(), 1), ("Rossi".to_string(), 2)]);
        // Le foto di un altro non si aprono, neanche sapendone il nome.
        let p = |n: &str, f: Option<&[String]>| g.path_of(&l, f, n).is_some();
        assert!(p("Individuali/Rossi/DSC_1.jpg", Some(&rossi)) && p("Chiesa/DSC_1.jpg", Some(&[])));
        assert!(!p("Individuali/Bianchi/DSC_1.jpg", Some(&rossi)) && p("Individuali/Bianchi/DSC_1.jpg", None));
        for bad in ["Individuali/Rossi/../Bianchi/DSC_1.jpg", "Chiesa/../../segreto.jpg", "Altro/DSC_1.jpg", "Chiesa/note.txt", "Individuali/sciolta.jpg", "Chiesa", ""] {
            assert!(!p(bad, Some(&rossi)), "{bad}");
        }
    }

    #[test]
    fn a_choice_survives_a_nas_that_is_off() {
        let (d, g, l) = world();
        std::fs::rename(d.path().join("nas"), d.path().join("spento")).unwrap();
        // Il server è ripartito con il NAS spento: non sa ancora niente.
        assert!(g.view(&l, &[], true).error.is_some());
        let v = Visitor { folders: vec!["Rossi".into()], ..Default::default() };
        let asked: Vec<String> = ["Individuali/Rossi/DSC_1.jpg", "Individuali/Bianchi/DSC_1.jpg", "Altro/x.jpg"].map(String::from).into();
        assert_eq!(g.have(&l, &v, asked.iter()).iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Individuali/Rossi/DSC_1.jpg"]);
    }

    #[test]
    fn the_key_never_changes() {
        let s = |path: &str| Source { place: "a".into(), path: path.into(), ..Default::default() };
        let one = tidy(vec![s("2026/Chiesa"), s("2027/chiesa"), s("2026/Chiesa")], &[]).unwrap();
        assert_eq!(one.iter().map(|s| s.key.as_str()).collect::<Vec<_>>(), ["Chiesa", "chiesa (2)"]);
        let two = tidy(vec![s("2028/Chiesa"), Source { name: "Funzione".into(), ..s("2027/chiesa") }], &one).unwrap();
        assert_eq!(two.iter().map(|s| (s.key.as_str(), s.name.as_str())).collect::<Vec<_>>(), [("Chiesa (3)", "Chiesa"), ("chiesa (2)", "Funzione")]);
        assert!(tidy(vec![s("../fuori")], &[]).is_err());
    }

    #[test]
    fn a_renamed_folder_renames_its_groups() {
        let (_d, g, l) = world();
        let at = g.dir(&l.id).unwrap().join("ordine.json");
        std::fs::write(&at, r#"{"rev":1,"sections":[{"name":"Chiesa","files":["Chiesa/DSC_1.jpg"]},{"name":"Chiesa · Altare","files":["Chiesa/Altare/DSC_1.jpg"]},{"name":"Chiesastica","files":[]}]}"#).unwrap();
        g.rename_groups(&l.id, "Chiesa", "In chiesa");
        let n = g.layout(&l.id, "");
        assert_eq!((n.rev, n.sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>()), (2, vec!["In chiesa", "In chiesa · Altare", "Chiesastica"]));
    }

    #[test]
    fn paused_is_not_lost() {
        let (_d, g, l) = world();
        assert!(l.expires.is_none() && g.open(&l.id).is_some());
        g.tune(&l.id, |l| l.paused = true).unwrap();
        assert!(g.open(&l.id).is_none() && g.get(&l.id).is_some());
        g.sweep();
        g.tune(&l.id, |l| l.paused = false).unwrap();
        assert!(g.open(&l.id).is_some_and(|l| l.sources.len() == 2));
    }

    #[test]
    fn previews_stay_small() {
        let (_d, g, l) = world();
        g.places.set(|x| x.cache_mb = 1).unwrap();
        let c = g.dir(&l.id).unwrap().join(super::super::tablets::CACHE);
        std::fs::create_dir_all(&c).unwrap();
        for i in 0..4 {
            std::fs::write(c.join(format!("{i}.jpg")), vec![0; 400 << 10]).unwrap();
        }
        assert_eq!(g.trim(), 800 << 10);
    }
}
