//! Quello che il negozio decide una volta per tutti i lavori (dalla 0.4.13): i
//! listini, l'intestazione del registro e la stampante che lo stampa da sola.

use super::combinati::{is_digital, Combo, How};
use super::guests::{gone, short, Format, Kind, Link, Show, Visitor};
use super::{excel, fail, lock, random_hex, ApiErr};
use crate::server::Server;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::Json;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

pub const FILE: &str = "negozio.json";
const MAX_LISTS: usize = 200;
const MAX_FORMATS: usize = 100;

/// Un listino: si assegna a un lavoro, o a un solo cliente.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PriceList {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub currency: String,
    /// Foto comprese (0: senza numero) e centesimi per ognuna in più.
    #[serde(default)]
    pub quota: u32,
    #[serde(default)]
    pub extra: Option<u32>,
    #[serde(default)]
    pub formats: Vec<Format>,
    /// Prodotti che insieme costano meno.
    #[serde(default)]
    pub combos: Vec<Combo>,
}

/// Solo nomi veri, una volta sola.
pub fn clean_formats(f: Vec<Format>) -> Vec<Format> {
    let mut out: Vec<Format> = Vec::new();
    for f in f.into_iter().take(MAX_FORMATS) {
        let name = short(&f.name.replace('\n', " "), 40);
        if !name.is_empty() && !out.iter().any(|x| x.name == name) {
            out.push(Format { digital: is_digital(&name), name, ..f });
        }
    }
    out
}

impl PriceList {
    pub fn clean(self) -> Self {
        let quota = self.quota.min(10_000);
        let (formats, combos) = super::combinati::tidy(self.formats, self.combos);
        Self { id: self.id, name: short(&self.name.replace('\n', " "), 60), currency: short(&self.currency, 4), quota, extra: self.extra.filter(|e| quota > 0 && *e > 0), formats, combos }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Shop {
    /// In cima al registro: nome, indirizzo, telefono.
    #[serde(default)]
    pub heading: String,
    /// In fondo: orari, ringraziamento.
    #[serde(default)]
    pub footer: String,
    /// Come si usano i dati dei clienti; vuoto = il testo di LanUSB.
    #[serde(default)]
    pub privacy: String,
    /// Coda di stampa del server per il registro; vuota = si stampa a mano.
    #[serde(default)]
    pub queue: String,
    /// Alla conferma si stampa da solo.
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub lists: Vec<PriceList>,
}

pub struct Store {
    file: PathBuf,
    shop: Mutex<Shop>,
}

impl Store {
    pub fn new(data_dir: &FsPath) -> Self {
        let file = data_dir.join(FILE);
        let shop = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, shop: Mutex::new(shop) }
    }

    pub fn get(&self) -> Shop {
        lock(&self.shop).clone()
    }

    pub fn list(&self, id: &str) -> Option<PriceList> {
        lock(&self.shop).lists.iter().find(|l| l.id == id).cloned()
    }

    fn change<T>(&self, f: impl FnOnce(&mut Shop) -> T) -> std::io::Result<T> {
        let mut s = lock(&self.shop);
        let mut n = s.clone();
        let r = f(&mut n);
        lanusb_core::fsutil::write_atomic(&self.file, &serde_json::to_vec(&n)?)?;
        *s = n;
        Ok(r)
    }
}

impl Link {
    /// Il lavoro con i prezzi che valgono per quel cliente.
    pub fn terms(mut self, v: Option<&Visitor>) -> Self {
        if let Some(v) = v {
            // Le due versioni crescono soltanto: la somma cambia sempre.
            self.rev = self.rev.wrapping_add(v.prices_rev);
            if let Some(p) = &v.prices {
                (self.quota, self.extra, self.formats, self.combos) = (p.quota, p.extra, p.formats.clone(), p.combos.clone());
                if !p.currency.is_empty() {
                    self.currency.clone_from(&p.currency);
                }
            }
        }
        self
    }

    /// Chi manda foto da stampare sceglie il formato anche dal prezzo; chi
    /// guarda le sue foto lo vede alla fine.
    pub fn showing(&self) -> Show {
        self.show.unwrap_or(if self.kind == Kind::Take { Show::Always } else { Show::End })
    }

    /// Quello che arriva al cliente: senza prezzi, se li dice il negozio.
    pub fn seen(mut self) -> Self {
        if self.showing() == Show::Never {
            (self.extra, self.combos) = (None, vec![]);
            self.formats.iter_mut().for_each(|f| f.price = None);
        }
        self
    }

    /// I combinati di questo lavoro, con il conto fatto.
    pub fn pairs(&self) -> Vec<super::combinati::Pair> {
        super::combinati::pairs(&self.formats, &self.combos)
    }
}

pub fn routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{delete, get, post};
    axum::Router::new()
        .route("/api/v1/shop", get(view).put(set))
        .route("/api/v1/shop/lists", post(save))
        .route("/api/v1/shop/lists/{id}", delete(remove))
        .route("/api/v1/shop/import", post(import).layer(axum::extract::DefaultBodyLimit::max(excel::MAX)))
        .route("/api/v1/shop/lists.xlsx", get(export))
        .route("/api/v1/guests/{id}/v/{who}", axum::routing::put(customer))
}

fn io(e: impl std::fmt::Display) -> ApiErr {
    fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn view(State(s): State<Arc<Server>>) -> Json<serde_json::Value> {
    let sp = s.spooler();
    // Una stampante di rete spenta non deve bloccare la pagina.
    let q = tokio::time::timeout(std::time::Duration::from_secs(4), tokio::task::spawn_blocking(move || sp.queues().unwrap_or_default())).await;
    let mut queues = q.ok().and_then(Result::ok).unwrap_or_default();
    let shop = s.guests().shop.get();
    if !shop.queue.is_empty() && !queues.contains(&shop.queue) {
        queues.push(shop.queue.clone());
    }
    Json(serde_json::json!({ "shop": shop, "queues": queues }))
}

#[derive(Deserialize)]
struct SetShop {
    heading: String,
    footer: String,
    #[serde(default)]
    privacy: String,
    queue: String,
    auto: bool,
}

async fn set(State(s): State<Arc<Server>>, Json(b): Json<SetShop>) -> Result<StatusCode, ApiErr> {
    s.guests()
        .shop
        .change(|x| {
            (x.heading, x.footer, x.queue) = (short(&b.heading, 400), short(&b.footer, 400), short(&b.queue, 200));
            x.privacy = short(&b.privacy, 2000);
            x.auto = b.auto && !x.queue.is_empty();
        })
        .map_err(io)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Salva un listino: nuovo senza `id`, altrimenti al posto di quello.
async fn save(State(s): State<Arc<Server>>, Json(l): Json<PriceList>) -> Result<Json<PriceList>, ApiErr> {
    let mut l = l.clean();
    if l.name.is_empty() || (l.formats.is_empty() && l.quota == 0) {
        return Err(fail(StatusCode::BAD_REQUEST, tr!("scrivi il nome del listino e almeno un formato", "write the name of the price list and at least one format")));
    }
    let r = s.guests().shop.change(|x| {
        if let Some(o) = x.lists.iter_mut().find(|o| o.id == l.id) {
            *o = l.clone();
        } else if x.lists.len() < MAX_LISTS {
            l.id = random_hex(8);
            x.lists.push(l.clone());
        } else {
            return None;
        }
        x.lists.sort_by_key(|l| l.name.to_lowercase());
        Some(l)
    });
    r.map_err(io)?.map(Json).ok_or_else(|| fail(StatusCode::CONFLICT, tr!("troppi listini: eliminane uno", "too many price lists: delete one")))
}

/// Chi ha già quel listino tiene i suoi prezzi: ne ha una copia.
async fn remove(State(s): State<Arc<Server>>, Path(id): Path<String>) -> Result<StatusCode, ApiErr> {
    s.guests().shop.change(|x| x.lists.retain(|l| l.id != id)).map_err(io)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct NameQuery {
    #[serde(default)]
    name: String,
    /// Solo questo listino.
    #[serde(default)]
    id: String,
}

/// Legge un file e dice cosa ha capito, senza salvare.
async fn import(Query(q): Query<NameQuery>, b: Bytes) -> Result<Json<Vec<PriceList>>, ApiErr> {
    // Qui e non nell'altro filo: gli errori sono nella lingua di chi chiede.
    excel::lists(&b, &q.name).map(Json).map_err(|e| fail(StatusCode::BAD_REQUEST, e))
}

/// I listini in un file Excel; senza listini, un esempio da riempire.
async fn export(State(s): State<Arc<Server>>, Query(q): Query<NameQuery>) -> Response {
    use axum::response::IntoResponse;
    let mut l = s.guests().shop.get().lists;
    if !q.id.is_empty() {
        l.retain(|l| l.id == q.id);
    }
    if l.is_empty() {
        let f = |n: &str, p| Format { name: n.into(), price: Some(p), ..Default::default() };
        let file = tr!("File digitale", "Digital file");
        l.push(PriceList { name: tr!("Cresima", "Confirmation").into(), quota: 40, extra: Some(500), formats: vec![f("10×15", 30), f("13×18", 60), f("15×20", 500), f("20×30", 600), f(file, 500)], combos: vec![Combo { a: "15×20".into(), b: file.into(), how: How::Total, amount: 700 }], ..Default::default() });
    }
    let name = tr!("listini.xlsx", "price-lists.xlsx");
    ([(header::CONTENT_TYPE, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))], excel::write(&l)).into_response()
}

/// I dati di un cliente scritti dal negozio. Quello che manca resta com'è.
#[derive(Default, Deserialize)]
pub(super) struct Customer {
    pub name: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub address: Option<String>,
    /// Listino solo per lui: vuoto = quello del lavoro.
    pub list: Option<String>,
    /// Le sue cartelle, se il lavoro ne ha una per cliente.
    pub folders: Option<Vec<String>>,
}

impl Customer {
    /// Il listino chiesto, prima di toccare la scheda.
    pub fn prices(&self, s: &Server) -> Result<Option<Option<PriceList>>, ApiErr> {
        match self.list.as_deref() {
            None => Ok(None),
            Some("") => Ok(Some(None)),
            Some(id) => s.guests().shop.list(id).map(|l| Some(Some(l))).ok_or_else(|| fail(StatusCode::NOT_FOUND, tr!("questo listino non c'è più", "this price list no longer exists"))),
        }
    }

    pub fn put(self, prices: Option<Option<PriceList>>, l: &Link, v: &mut Visitor) {
        let set = |to: &mut String, t: Option<String>, n| {
            if let Some(t) = t {
                *to = short(&t.replace('\n', " "), n);
            }
        };
        set(&mut v.name, self.name, 60);
        set(&mut v.phone, self.phone, 40);
        set(&mut v.email, self.email, 120);
        set(&mut v.address, self.address, 200);
        if let Some(f) = self.folders {
            v.folders = f.into_iter().filter(|f| super::safe_name(f).is_some_and(|n| n == *f)).take(20).collect();
        }
        if let Some(p) = prices.filter(|p| *p != v.prices) {
            v.prices = p;
            v.prices_rev += 1;
            v.reprice(l);
        }
    }
}

async fn customer(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, Json(b): Json<Customer>) -> Result<StatusCode, ApiErr> {
    let g = s.guests();
    let l = g.get(&id).ok_or_else(gone)?;
    g.visitor(&id, &who).ok_or_else(gone)?;
    let p = b.prices(&s)?;
    g.change(&id, &who, |v| b.put(p, &l, v)).ok_or_else(gone)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_stay_after_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path());
        s.change(|x| x.lists.push(PriceList { id: "a".into(), name: "Cresime".into(), ..Default::default() })).unwrap();
        assert_eq!(Store::new(d.path()).list("a").unwrap().name, "Cresime");
        assert!(Store::new(d.path()).list("b").is_none());
    }

    #[test]
    fn a_price_list_makes_sense() {
        let l = PriceList { name: " A\nB ".into(), quota: 0, extra: Some(5), formats: ["x", "x ", " "].map(|n| Format { name: n.into(), ..Default::default() }).to_vec(), ..Default::default() }.clean();
        assert_eq!((l.name.as_str(), l.extra, l.formats.len()), ("A B", None, 1));
    }
}
