//! Clienti con il telefono (dalla 0.4.4), senza abbinamento: un PC prepara un
//! collegamento, il cliente inquadra il QR. Dalla rete locale, oppure da fuori
//! se sul server lo si accende (vedi [`outside`]).
//!
//! - [`Kind::Take`]: il cliente manda foto e documenti da stampare. Ognuno
//!   vede solo i propri; il negozio li trova divisi per cliente.
//! - [`Kind::Give`]: il cliente guarda le foto preparate per lui, segna quelle
//!   che vuole e, se permesso, le scarica.
//!
//! L'indirizzo contiene 128 bit casuali e apre solo quel collegamento. Alla
//! scadenza le copie preparate si cancellano; i file ricevuti restano i giorni
//! scelti e poi si cancellano anche loro. I cartelli fissi stanno anche in
//! `cartelli.json`, che va nel backup: il QR stampato vale pure dopo un ripristino.

use super::choice::Source;
use super::combinati::{Combo, Deal};
use super::negozio::PriceList;
use super::ritocco::Edit;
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
use std::collections::{BTreeMap, HashSet};
use std::net::SocketAddr;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Mutex};

const DIR: &str = "clienti";
pub const SIGNS: &str = "cartelli.json";
/// Porta della sola pagina dei clienti, aperta solo su 127.0.0.1: ci arriva il
/// tunnel (Cloudflare, Tailscale Funnel…) del negozio.
pub const OUTSIDE_PORT: u16 = 7347;
/// Da fuori un pezzo è al massimo così (la pagina ne manda da 8 MB).
const OUTSIDE_BODY: usize = 9 << 20;
/// Da fuori ci si ferma prima: 10 GB liberi, 50 GB in attesa per cartello.
const OUTSIDE_FREE: u64 = 10 << 30;
const OUTSIDE_MAX: u64 = 50 << 30;
/// Un cliente non può riempire il server.
const MAX_FILE: u64 = 2 << 30;
const MAX_FILES: usize = 500;
const MAX_VISITORS: usize = 2000;
const KEEP_FREE: u64 = 2 << 30;
/// Dopo quanto un numero d'ordine si può ridare.
const NUMBER_TTL: u64 = 48 * 3600;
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
    /// La scritta di `mark.png`, per rivederla in «Modifica».
    #[serde(default)]
    pub mark_text: String,
    /// Cresce a ogni modifica: il telefono sa di avere una pagina vecchia.
    #[serde(default)]
    pub rev: u32,
    /// Indirizzo scritto nell'ultimo cartello stampato.
    #[serde(default)]
    pub printed: String,
    /// Foto comprese nel servizio (0: senza numero).
    #[serde(default)]
    pub quota: u32,
    /// Centesimi per ogni foto in più.
    #[serde(default)]
    pub extra: Option<u32>,
    /// Prodotti che insieme costano meno.
    #[serde(default)]
    pub combos: Vec<Combo>,
    /// Quando il cliente vede i prezzi; vuoto = [`Link::showing`].
    #[serde(default)]
    pub show: Option<Show>,
    /// Le foto da consegnare si guardano sul tablet del negozio; dal telefono
    /// del cliente solo se il negozio lo permette ([`Link::reaches`]).
    #[serde(default)]
    pub phones: bool,
    /// Le foto si leggono da qui, senza copiarle ([`super::choice`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<Source>,
    /// Messo da parte dal negozio: non si apre e non si cancella.
    #[serde(default)]
    pub paused: bool,
    /// Il giorno dell'evento, «2026-05-10», se il negozio lo scrive.
    #[serde(default)]
    pub day: String,
}

impl Link {
    /// Si apre dal telefono di chi ha il codice? Su un telefono uno screenshot
    /// non si può impedire: per le foto del negozio, di base no.
    fn reaches(&self) -> bool {
        self.kind == Kind::Take || self.booth || (self.phones && self.sources.is_empty())
    }

    /// Gli originali si scaricano solo dalla cabina foto: è lì per quello.
    fn saves(&self) -> bool {
        self.booth && self.download
    }
}

/// Un prezzo sotto ogni foto fa pensare al conto e non alla foto: di solito
/// si sceglie prima e si guarda il totale alla fine, prima di confermare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    Always,
    End,
    /// Il totale lo dice il negozio al banco.
    Never,
}

/// Una foto scelta e poi tolta: la vede solo il negozio.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Dropped {
    pub at: u64,
    /// Il tablet; vuoto dal telefono.
    #[serde(default)]
    pub by: String,
    /// Come la voleva: «15×20 ×2, File digitale».
    #[serde(default)]
    pub was: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Format {
    pub name: String,
    /// Centesimi per copia.
    #[serde(default)]
    pub price: Option<u32>,
    /// Un file, non una stampa: uno per foto.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub digital: bool,
}

impl Format {
    pub(super) fn copies(&self, n: u32) -> u32 {
        n.clamp(1, if self.digital { 1 } else { 99 })
    }
}

/// Una riga dell'ordine: quella foto, in quel formato, quante copie.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub file: String,
    pub format: String,
    pub copies: u32,
    /// Prezzo al momento dell'ordine, scritto dal server: se il listino cambia
    /// dopo, il cliente paga quello che ha visto.
    #[serde(default)]
    pub price: Option<u32>,
}

/// Solo righe possibili: foto che ci sono, formati del negozio.
pub(super) fn order(lines: Vec<Line>, have: &[Item], formats: &[Format]) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for l in lines {
        let Some(f) = formats.iter().find(|f| f.name == l.format) else { continue };
        if have.iter().any(|f| f.name == l.file) && !out.iter().any(|o| o.file == l.file && o.format == l.format) {
            out.push(Line { copies: f.copies(l.copies), price: f.price, ..l });
        }
    }
    out
}

/// Le richieste foto per foto («togli il riflesso»), solo per quelle che ci sono.
pub(super) fn notes(n: BTreeMap<String, String>, have: &[Item]) -> BTreeMap<String, String> {
    n.into_iter().filter(|(f, _)| have.iter().any(|h| h.name == *f)).map(|(f, t)| (f, short(&t, 300))).filter(|(_, t)| !t.is_empty()).collect()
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
    /// Quanto risparmia con i prodotti combinati.
    #[serde(default)]
    pub deals: Vec<Deal>,
    /// Foto con pochi punti per il formato scelto (lo misura il telefono).
    #[serde(default)]
    pub low: Vec<String>,
    /// Numero d'ordine, dato al primo «Ho finito».
    #[serde(default)]
    pub number: u32,
    /// Il negozio ha finito: sul telefono compare «pronte».
    #[serde(default)]
    pub ready: bool,
    /// Dal tablet: le foto in forse e quelle scartate.
    #[serde(default)]
    pub maybe: Vec<String>,
    #[serde(default)]
    pub no: Vec<String>,
    /// Richieste su una foto sola.
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    /// Foto oltre quelle comprese, e il loro prezzo quando ha confermato.
    #[serde(default)]
    pub extra: u32,
    #[serde(default)]
    pub extra_price: Option<u32>,
    /// Come vuole le singole foto: ritaglio, bianco e nero.
    #[serde(default)]
    pub edits: BTreeMap<String, Edit>,
    /// Contatti, scritti da lui o dal negozio.
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub address: String,
    /// La lingua del suo registro.
    #[serde(default)]
    pub lang: String,
    /// Prezzi solo per lui, copiati dal listino quando gli si assegna.
    #[serde(default)]
    pub prices: Option<PriceList>,
    #[serde(default)]
    pub prices_rev: u32,
    /// Cresce a ogni modifica: i tablet sullo stesso ordine si allineano.
    #[serde(default)]
    pub step: u32,
    /// Su quale tablet è stata toccata per ultima ogni foto.
    #[serde(default)]
    pub by: BTreeMap<String, String>,
    /// Le foto scelte e poi tolte.
    #[serde(default)]
    pub dropped: BTreeMap<String, Dropped>,
    /// Le sue cartelle, nei lavori che ne hanno una per cliente.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
}

impl Visitor {
    /// Prima di togliere `file` dalle scelte: si segna com'era.
    pub(super) fn drop_pick(&mut self, file: &str, by: &str) {
        let was = self.order.iter().filter(|o| o.file == file).map(|o| format!("{} ×{}", o.format, o.copies)).collect::<Vec<_>>().join(", ");
        self.dropped.insert(file.into(), Dropped { at: now(), by: by.into(), was });
    }

    /// `l` con i prezzi che valgono per lui ([`Link::terms`]).
    pub(super) fn price_extra(&mut self, l: &Link) {
        self.extra = if l.quota == 0 { 0 } else { (self.picks.len() as u32).saturating_sub(l.quota) };
        self.extra_price = l.extra.filter(|_| self.extra > 0);
    }

    /// I combinati delle foto toccate; le altre tengono quello che avevano.
    pub(super) fn combine(&mut self, l: &Link, touched: impl Fn(&str) -> bool) {
        self.deals.retain(|d| !touched(&d.file) && self.order.iter().any(|o| o.file == d.file));
        let new: Vec<Line> = self.order.iter().filter(|o| touched(&o.file)).cloned().collect();
        self.deals.extend(super::combinati::deals(&new, &l.pairs()));
    }

    /// Listino cambiato: l'ordine già scritto prende i prezzi nuovi.
    pub(super) fn reprice(&mut self, l: &Link) {
        let l = l.clone().terms(Some(self));
        for o in &mut self.order {
            o.price = l.formats.iter().find(|f| f.name == o.format).and_then(|f| f.price);
        }
        self.price_extra(&l);
        self.combine(&l, |_| true);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub name: String,
    pub size: u64,
}

/// `cartelli.json`: quello che non si deve perdere mai, perché è stampato.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Signs {
    #[serde(default)]
    links: Vec<Link>,
    /// Indirizzo pubblico della pagina dei clienti («https://…»).
    #[serde(default)]
    address: String,
    #[serde(default)]
    on: bool,
    /// L'indirizzo ha risposto almeno una volta: può andare nei QR.
    #[serde(default)]
    ok: bool,
}

pub struct Guests {
    root: PathBuf,
    /// Una modifica per volta alle schede.
    turn: Mutex<()>,
    signs: Mutex<Signs>,
    /// Risposta alla prova dell'indirizzo pubblico: dice che è proprio questo server.
    nonce: String,
    /// Ultima prova: `None` non ancora fatta, altrimenti il motivo (vuoto = va).
    reach: Mutex<Option<String>>,
    pub tablets: super::tablets::Tablets,
    pub shop: super::negozio::Store,
    /// Le cartelle aperte a LanChoice.
    pub places: super::posti::Places,
    pub(super) crowds: super::choice::Crowds,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn short(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control() || *c == '\n').take(max).collect::<String>().trim().to_string()
}

pub(super) fn items(dir: &FsPath) -> Vec<Item> {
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
        let signs: Signs = std::fs::read(data_dir.join(SIGNS)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let g = Self { root: data_dir.join(DIR), turn: Mutex::default(), signs: Mutex::new(signs), nonce: random_hex(16), reach: Mutex::default(), tablets: super::tablets::Tablets::new(data_dir), shop: super::negozio::Store::new(data_dir), places: super::posti::Places::new(data_dir), crowds: Default::default() };
        // Dopo un ripristino su un altro PC i cartelli ci sono solo qui.
        let missing: Vec<Link> = lock(&g.signs).links.iter().filter(|l| is_hex(&l.id, 32) && g.get(&l.id).is_none()).cloned().collect();
        for l in &missing {
            let _ = g.write(l);
        }
        if !missing.is_empty() || lock(&g.signs).links.len() != g.fixed().len() {
            g.keep_signs();
        }
        g
    }

    fn write(&self, l: &Link) -> std::io::Result<()> {
        let d = self.root.join(&l.id);
        std::fs::create_dir_all(d.join("files"))?;
        lanusb_core::fsutil::write_atomic(&d.join("link.json"), &serde_json::to_vec(l)?)
    }

    fn fixed(&self) -> Vec<Link> {
        self.list().into_iter().filter(|l| l.expires.is_none()).collect()
    }

    /// Riscrive `cartelli.json`.
    fn keep_signs(&self) {
        let fixed = self.fixed();
        let mut s = lock(&self.signs);
        s.links = fixed;
        let p = self.root.with_file_name(SIGNS);
        if let Err(e) = serde_json::to_vec(&*s).map_err(std::io::Error::other).and_then(|b| lanusb_core::fsutil::write_atomic(&p, &b)) {
            tracing::warn!("clienti: {} non scritto: {e}", p.display());
        }
    }

    /// Cambia un collegamento già fatto: codice, QR e ordini restano.
    /// `mark`: `None` lascia la filigrana com'è, `Some(None)` la toglie.
    fn edit(&self, id: &str, mark: Option<Option<Vec<u8>>>, f: impl FnOnce(&mut Link)) -> Option<Link> {
        let _g = lock(&self.turn);
        let mut l = self.get(id)?;
        let png = self.dir(id)?.join("mark.png");
        match mark {
            Some(Some(m)) => {
                lanusb_core::fsutil::write_atomic(&png, &m).ok()?;
                l.mark = true;
            }
            Some(None) => l.mark = false,
            None => {}
        }
        f(&mut l);
        l.rev += 1;
        self.write(&l).ok()?;
        // Per ultima: finché la scheda dice «filigrana» il disegno c'è.
        if !l.mark {
            let _ = std::fs::remove_file(png);
        }
        self.keep_signs();
        Some(l)
    }

    /// Una modifica che chi sta scegliendo non deve notare.
    pub(super) fn tune(&self, id: &str, f: impl FnOnce(&mut Link)) -> Option<Link> {
        let _g = lock(&self.turn);
        let mut l = self.get(id)?;
        f(&mut l);
        self.write(&l).ok()?;
        self.keep_signs();
        Some(l)
    }

    pub(super) fn root(&self) -> &FsPath {
        &self.root
    }

    /// Il cartello di `id` è stato stampato con l'indirizzo `base`.
    fn set_printed(&self, id: &str, base: &str) -> bool {
        let _g = lock(&self.turn);
        let Some(mut l) = self.get(id) else { return false };
        l.printed = base.to_string();
        let ok = self.write(&l).is_ok();
        self.keep_signs();
        ok
    }

    /// L'indirizzo pubblico, se la pagina è aperta anche da fuori.
    fn outside_address(&self) -> Option<String> {
        let s = lock(&self.signs);
        (s.on && !s.address.is_empty()).then(|| s.address.clone())
    }

    /// L'indirizzo pubblico, se ha già risposto: si può dare a un cliente.
    pub(super) fn outside_ready(&self) -> Option<String> {
        self.outside_address().filter(|_| lock(&self.signs).ok)
    }

    /// Accende o spegne la pagina da fuori. Un indirizzo nuovo va riprovato.
    fn set_outside(&self, on: bool, address: String) {
        {
            let mut s = lock(&self.signs);
            s.ok = s.ok && s.address == address;
            (s.on, s.address) = (on, address);
        }
        *lock(&self.reach) = None;
        self.keep_signs();
    }

    fn set_reach(&self, r: Result<(), String>) {
        if r.is_ok() && !lock(&self.signs).ok {
            lock(&self.signs).ok = true;
            self.keep_signs();
        }
        *lock(&self.reach) = Some(r.err().unwrap_or_default());
    }

    pub(super) fn outside_view(&self) -> serde_json::Value {
        let s = lock(&self.signs).clone();
        serde_json::json!({ "on": s.on, "address": s.address, "ok": s.ok, "error": *lock(&self.reach), "port": OUTSIDE_PORT })
    }

    pub(super) fn dir(&self, id: &str) -> Option<PathBuf> {
        is_hex(id, 32).then(|| self.root.join(id))
    }

    /// Un collegamento, anche scaduto.
    pub fn get(&self, id: &str) -> Option<Link> {
        serde_json::from_slice(&std::fs::read(self.dir(id)?.join("link.json")).ok()?).ok()
    }

    /// La pagina che si apre sulla rete dei clienti: `want` se c'è ancora,
    /// altrimenti il primo cartello che riceve foto.
    pub(super) fn landing(&self, want: &str) -> Option<String> {
        self.open(want).map(|l| l.id).or_else(|| {
            let mut l: Vec<Link> = self.list().into_iter().filter(|l| l.kind == Kind::Take && !l.booth && self.open(&l.id).is_some()).collect();
            // Prima quelli stampati, senza scadenza.
            l.sort_by_key(|l| l.expires.is_some());
            l.into_iter().next().map(|l| l.id)
        })
    }

    /// Un collegamento che il cliente può ancora aprire.
    pub(super) fn open(&self, id: &str) -> Option<Link> {
        self.get(id).filter(|l| !l.paused && l.expires.is_none_or(|e| e > now()))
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
        self.write(&l)?;
        if l.expires.is_none() {
            self.keep_signs();
        }
        Ok(l)
    }

    pub fn remove(&self, id: &str) -> bool {
        let _g = lock(&self.turn);
        let fixed = self.get(id).is_some_and(|l| l.expires.is_none());
        let ok = self.dir(id).is_some_and(|d| std::fs::remove_dir_all(d).is_ok());
        self.tablets.forget(id, None);
        if fixed {
            self.keep_signs();
        }
        ok
    }

    pub(super) fn visitor(&self, id: &str, who: &str) -> Option<Visitor> {
        if !is_hex(who, 16) {
            return None;
        }
        serde_json::from_slice(&std::fs::read(self.dir(id)?.join("in").join(format!("{who}.json"))).ok()?).ok()
    }

    pub(super) fn visitors(&self, id: &str) -> Vec<Visitor> {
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
    pub(super) fn note(&self, id: &str, who: &str, f: impl FnOnce(&mut Visitor)) -> Option<Visitor> {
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
        v.step = v.step.wrapping_add(1);
        std::fs::create_dir_all(&d).ok()?;
        lanusb_core::fsutil::write_atomic(&d.join(format!("{who}.json")), &serde_json::to_vec(&v).ok()?).ok()?;
        Some(v)
    }

    /// Numero d'ordine: tre cifre a caso, diverso da tutti gli altri di questo
    /// server (non solo dello stesso cartello). Dopo 48 ore torna libero.
    /// `have` resta com'è finché vale.
    fn number(&self, have: u32, now: u64) -> u32 {
        let _g = lock(&self.turn);
        let p = self.root.join("numeri.json");
        let mut given: BTreeMap<u32, u64> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        given.retain(|_, t| now.saturating_sub(*t) < NUMBER_TTL);
        if given.contains_key(&have) {
            return have;
        }
        // Meglio uno che non compaia nemmeno negli ordini vecchi ancora in elenco.
        let seen: HashSet<u32> = self.list().iter().flat_map(|l| self.visitors(&l.id)).map(|v| v.number).collect();
        let mut free: Vec<u32> = (100..1000).filter(|n| !given.contains_key(n) && !seen.contains(n)).collect();
        if free.is_empty() {
            free = (100..1000).filter(|n| !given.contains_key(n)).collect();
        }
        if free.is_empty() {
            free = (1000..10_000).filter(|n| !given.contains_key(n)).collect();
        }
        let mut b = [0u8; 4];
        super::random_bytes(&mut b);
        let n = free.get(u32::from_le_bytes(b) as usize % free.len().max(1)).copied().unwrap_or(0);
        given.insert(n, now);
        if let Err(e) = serde_json::to_vec(&given).map_err(std::io::Error::other).and_then(|b| lanusb_core::fsutil::write_atomic(&p, &b)) {
            tracing::warn!("clienti: numeri non scritti: {e}");
        }
        n
    }

    /// «Pronto» del negozio (non allunga la vita delle foto).
    fn set_ready(&self, id: &str, who: &str, on: bool) -> bool {
        self.change(id, who, |v| v.ready = on).is_some()
    }

    /// Una modifica del negozio alla scheda di un cliente che c'è già.
    pub(super) fn change(&self, id: &str, who: &str, f: impl FnOnce(&mut Visitor)) -> Option<Visitor> {
        let _g = lock(&self.turn);
        let (d, mut v) = (self.dir(id)?, self.visitor(id, who)?);
        f(&mut v);
        v.step = v.step.wrapping_add(1);
        lanusb_core::fsutil::write_atomic(&d.join("in").join(format!("{who}.json")), &serde_json::to_vec(&v).ok()?).ok()?;
        Some(v)
    }

    pub fn remove_visitor(&self, id: &str, who: &str) -> bool {
        let _g = lock(&self.turn);
        let (Some(d), true) = (self.dir(id), is_hex(who, 16)) else { return false };
        let _ = std::fs::remove_dir_all(d.join("in").join(who));
        super::ritocco::forget(&d, who);
        self.tablets.forget(id, Some(who));
        std::fs::remove_file(d.join("in").join(format!("{who}.json"))).is_ok()
    }

    /// Cartella dei file preparati, o di un cliente.
    pub(super) fn folder(&self, id: &str, who: &str) -> Option<PathBuf> {
        let d = self.dir(id)?;
        match who {
            "" => Some(d.join("files")),
            w if is_hex(w, 16) => Some(d.join("in").join(w)),
            _ => None,
        }
    }

    /// Spazio occupato da quello che hanno mandato i clienti.
    fn held(&self, id: &str) -> u64 {
        self.visitors(id).iter().filter_map(|v| self.folder(id, &v.id)).flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten()).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
    }

    /// Cancella quello che è scaduto.
    pub fn sweep(&self) {
        self.sweep_at(now());
        super::choice::sometimes(self);
    }

    fn sweep_at(&self, now: u64) {
        for l in self.list() {
            let old = !l.paused && l.expires.is_some_and(|e| e <= now);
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
    path.starts_with("/api/v1/c/") || path == super::hotspot::FREE
}

/// Quello che può chiedere un cliente, e nient'altro.
pub(super) fn guest_routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{get, post, put};
    let big = || axum::extract::DefaultBodyLimit::max(MAX_CHUNK + 4096);
    axum::Router::new()
        .route("/api/v1/c/{id}", get(c_info))
        .route("/api/v1/c/{id}/file/{name}", get(c_file))
        .route("/api/v1/c/{id}/zip", get(c_zip))
        .route("/api/v1/c/{id}/up/{who}/{name}", put(c_up).get(c_part).delete(c_del).layer(big()))
        .route("/api/v1/c/{id}/done/{who}", post(c_done).get(c_state))
        .route("/api/v1/c/{id}/register/{who}", get(c_register))
        .route(super::hotspot::FREE, post(super::hotspot::free))
}

pub fn routes() -> axum::Router<Arc<Server>> {
    use axum::routing::{delete, get, post, put};
    let big = || axum::extract::DefaultBodyLimit::max(MAX_CHUNK + 4096);
    guest_routes()
        // Dai PC abbinati.
        .route("/api/v1/guests/outside", post(set_outside))
        .route("/api/v1/guests/hotspot", get(super::hotspot::cards).post(super::hotspot::set))
        .route("/api/v1/guests/{id}/printed", post(printed))
        .route("/api/v1/guests", get(list).post(create))
        .route("/api/v1/guests/{id}", delete(remove).put(edit))
        .route("/api/v1/guests/{id}/v/{who}", delete(remove_visitor).post(ready))
        .route("/api/v1/guests/{id}/put/{name}", put(give_put).get(give_part).delete(give_del).layer(big()))
        .route("/api/v1/guests/{id}/file/{name}", get(file))
        .route("/api/v1/guests/{id}/zip", get(zip))
        .route("/api/v1/guests/{id}/register/{who}", get(register).post(print_register))
}

// ------------------------------------------------ anche fuori dal Wi‑Fi

/// Richiesta arrivata dall'indirizzo pubblico.
#[derive(Clone)]
struct Outside;

/// Passata da un proxy o da un tunnel: chi chiede non è chi sembra.
pub fn forwarded(h: &HeaderMap) -> bool {
    h.keys().any(|k| {
        let k = k.as_str();
        matches!(k, "forwarded" | "via" | "x-real-ip" | "true-client-ip") || k.starts_with("x-forwarded-") || k.starts_with("cf-") || k.starts_with("tailscale-")
    })
}

/// Solo la pagina dei clienti: né comandi, né dispositivi, né abbinamento.
fn outside_router(s: Arc<Server>) -> axum::Router {
    let nonce = s.guests().nonce.clone();
    let ping = move || std::future::ready(Json(serde_json::json!({ "lanusb": nonce })));
    guest_routes()
        .merge(super::guest_pages())
        .route("/api/v1/c-ping", axum::routing::get(ping))
        .layer(axum::middleware::from_fn_with_state(s.clone(), outside_door))
        .layer(axum::middleware::from_fn(crate::guard::layer))
        .with_state(s)
}

/// Poche richieste insieme, pezzi piccoli, e niente appena si spegne.
async fn outside_door(State(s): State<Arc<Server>>, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    use axum::response::IntoResponse;
    use tokio::sync::Semaphore;
    static READ: Semaphore = Semaphore::const_new(64);
    static WRITE: Semaphore = Semaphore::const_new(24);
    if s.guests().outside_address().is_none() {
        return gone().into_response();
    }
    let write = req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD;
    let work = async {
        let _turn = if write { &WRITE } else { &READ }.acquire().await;
        let (parts, body) = req.into_parts();
        let Ok(body) = axum::body::to_bytes(body, OUTSIDE_BODY).await else {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        let mut req = axum::extract::Request::from_parts(parts, axum::body::Body::from(body));
        req.extensions_mut().insert(Outside);
        next.run(req).await
    };
    tokio::time::timeout(std::time::Duration::from_secs(180), work).await.unwrap_or_else(|_| StatusCode::REQUEST_TIMEOUT.into_response())
}

/// Tiene aperta la porta della pagina dei clienti finché è accesa, e ogni
/// tanto prova l'indirizzo pubblico: se il tunnel cade, il negozio lo sa.
pub fn outside(s: Arc<Server>) -> tokio::task::JoinHandle<()> {
    use std::time::Duration;
    tokio::spawn(async move {
        let on = || s.portal_enabled() && s.guests().outside_address().is_some();
        loop {
            if !on() {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
            let l = match tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, OUTSIDE_PORT)).await {
                Ok(l) => l,
                Err(e) => {
                    s.guests().set_reach(Err(tr!(format!("la porta {OUTSIDE_PORT} di questo PC è occupata: {e}"), format!("port {OUTSIDE_PORT} on this PC is in use: {e}"))));
                    tokio::time::sleep(Duration::from_secs(10)).await;
                    continue;
                }
            };
            tracing::info!("clienti: pagina aperta anche da fuori");
            let app = outside_router(s.clone()).into_make_service_with_connect_info::<SocketAddr>();
            let watch = async {
                let mut next = tokio::time::Instant::now();
                while on() {
                    // Appena accesa, o indirizzo cambiato: subito.
                    let new = lock(&s.guests().reach).is_none();
                    if new || tokio::time::Instant::now() >= next {
                        if let Some(a) = s.guests().outside_address() {
                            let r = reach(&a, &s.guests().nonce).await;
                            next = tokio::time::Instant::now() + Duration::from_secs(if r.is_ok() { 600 } else { 30 });
                            // Nel frattempo può essere cambiato.
                            if s.guests().outside_address().as_ref() == Some(&a) {
                                if let (Err(e), true) = (&r, new) {
                                    tracing::warn!("clienti: indirizzo pubblico: {e}");
                                }
                                s.guests().set_reach(r);
                            }
                        }
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            };
            tokio::select! {
                r = async { axum::serve(l, app).await } => { if let Err(e) = r { tracing::warn!("clienti: pagina da fuori ferma: {e}"); } }
                () = watch => tracing::info!("clienti: pagina di nuovo solo in rete locale"),
            }
        }
    })
}

/// L'indirizzo pubblico porta davvero alla pagina di questo server?
async fn reach(address: &str, nonce: &str) -> Result<(), String> {
    let http = reqwest::Client::builder().user_agent("LanUSB").timeout(std::time::Duration::from_secs(12)).redirect(reqwest::redirect::Policy::none()).build().map_err(|e| e.to_string())?;
    let r = http.get(format!("{address}/api/v1/c-ping")).send().await.map_err(|_| tr!("l'indirizzo non risponde: il tunnel è acceso?", "the address does not answer: is the tunnel running?").to_string())?;
    let code = r.status();
    let ok = r.json::<serde_json::Value>().await.is_ok_and(|j| j["lanusb"] == nonce);
    ok.then_some(()).ok_or_else(|| {
        tr!(
            format!("l'indirizzo risponde ({}) ma non è questo server: il tunnel deve portare a http://127.0.0.1:{OUTSIDE_PORT}", code.as_u16()),
            format!("the address answers ({}) but it is not this server: the tunnel must lead to http://127.0.0.1:{OUTSIDE_PORT}", code.as_u16())
        )
    })
}

/// «https://nome.dominio», senza altro.
fn clean_address(a: &str) -> Option<String> {
    let a = a.trim();
    let u = reqwest::Url::parse(&if a.contains("://") { a.to_string() } else { format!("https://{a}") }).ok()?;
    let host = u.domain().filter(|h| h.contains('.') && !h.ends_with(".local") && !h.ends_with('.'))?;
    let plain = u.scheme() == "https" && u.path() == "/" && u.query().is_none() && u.fragment().is_none() && u.username().is_empty() && u.password().is_none();
    plain.then(|| u.port().map_or_else(|| format!("https://{host}"), |p| format!("https://{host}:{p}")))
}

#[derive(Deserialize)]
struct OutsideBody {
    on: bool,
    #[serde(default)]
    address: String,
}

/// Solo dalla finestra del server.
async fn set_outside(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>, Json(b): Json<OutsideBody>) -> Result<Json<serde_json::Value>, ApiErr> {
    super::admin(&who, a)?;
    let address = match clean_address(&b.address) {
        Some(x) => x,
        None if !b.on => String::new(),
        None => return Err(fail(StatusCode::BAD_REQUEST, tr!("scrivi l'indirizzo così: https://clienti.tuodominio.it", "write the address like this: https://customers.yourdomain.com"))),
    };
    s.guests().set_outside(b.on, address);
    // La prova la fa chi tiene aperta la porta: si aspetta l'esito.
    for _ in 0..80 {
        if !b.on || lock(&s.guests().reach).is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    Ok(Json(s.guests().outside_view()))
}

#[derive(Deserialize)]
struct PrintedBody {
    base: String,
}

async fn printed(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<PrintedBody>) -> StatusCode {
    if s.guests().set_printed(&id, &short(&b.base, 200)) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

pub(super) fn gone() -> ApiErr {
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
    let l = s.guests().open(id).filter(|l| kind.is_none_or(|k| k == l.kind)).ok_or_else(gone)?;
    if !l.reaches() {
        return Err(fail(StatusCode::FORBIDDEN, SHOP_ONLY));
    }
    Ok(l)
}

/// La pagina del cliente lo riconosce e lo dice nella sua lingua.
const SHOP_ONLY: &str = "shop-only";

/// Contro le pagine di altri siti: un'intestazione che non possono mettere.
pub(super) fn own_page(h: &HeaderMap) -> Result<(), ApiErr> {
    h.contains_key("x-lanusb").then_some(()).ok_or_else(|| fail(StatusCode::FORBIDDEN, "x-lanusb"))
}

async fn c_info(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<ZipQuery>) -> Result<Json<serde_json::Value>, ApiErr> {
    let l = enter(&s, &id, a, None)?;
    let l = l.terms(s.guests().visitor(&id, &q.who).as_ref()).seen();
    let (files, groups) = if l.kind == Kind::Give { s.guests().photos(&id).ok_or_else(gone)? } else { Default::default() };
    Ok(Json(serde_json::json!({
        "kind": l.kind, "title": l.title, "server": s.name(), "expires": l.expires, "quota": l.quota, "extra": l.extra, "download": l.saves(), "choose": l.choose, "mark": l.mark,
        "rev": l.rev, "keep_days": l.keep_days, "formats": l.formats, "pairs": l.pairs(), "show": l.showing(), "currency": l.currency, "files": files, "groups": groups, "max_chunk": MAX_CHUNK, "max_file": MAX_FILE, "types": TYPES, "privacy": s.guests().shop.get().privacy,
    })))
}

async fn c_file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<FileQuery>, h: HeaderMap) -> Result<Response, ApiErr> {
    let l = enter(&s, &id, a, Some(Kind::Give))?;
    // Senza permesso di scaricare si vedono solo le miniature.
    if q.thumb.is_none() && !l.saves() {
        return Err(fail(StatusCode::FORBIDDEN, tr!("si possono solo guardare", "viewing only")));
    }
    if let (true, Some(level), Some(n), Some(d)) = (l.mark, q.thumb, safe_name(&name), s.guests().dir(&id)) {
        // Con la filigrana si può dare anche grande, da guardare per bene.
        return Ok(crate::thumb::serve_with(d.join("files").join(n), if level == 3 { 3 } else { 1 }, Some(d.join("mark.png"))).await);
    }
    send(&s, &id, "", &name, &q, &h).await
}

async fn send(s: &Arc<Server>, id: &str, who: &str, name: &str, q: &FileQuery, h: &HeaderMap) -> Result<Response, ApiErr> {
    if let Some(l) = s.guests().get(id).filter(|l| !l.sources.is_empty() && who.is_empty()) {
        let p = s.guests().path_of(&l, None, name).ok_or_else(gone)?;
        if q.thumb.is_some() {
            return Ok(super::choice::preview(s, l, name.to_string(), 1, false).await);
        }
        return Ok(crate::transfer::serve_file(&p, name.rsplit('/').next().unwrap_or_default(), None, h, q.inline == Some(1)).await);
    }
    let (Some(name), Some(dir)) = (safe_name(name), s.guests().folder(id, who)) else { return Err(gone()) };
    let p = dir.join(&name);
    if let Some(level) = q.thumb {
        return Ok(crate::thumb::serve(p, level.min(1)).await);
    }
    Ok(crate::transfer::serve_file(&p, &name, None, h, q.inline == Some(1)).await)
}

/// I file di un collegamento, da mettere in uno ZIP: quelli di `who`, o le
/// foto da consegnare divise per gruppo. Da una cartella del negozio escono
/// solo quelle scelte.
fn to_pack(s: &Server, l: &Link, who: &str, only: &[String]) -> Vec<crate::transfer::ZipEntry> {
    use crate::transfer::ZipEntry;
    let g = s.guests();
    if !who.is_empty() {
        let dir = g.folder(&l.id, who).unwrap_or_default();
        return items(&dir).into_iter().filter(|f| only.is_empty() || only.contains(&f.name)).map(|f| ZipEntry { path: dir.join(&f.name), name: f.name }).collect();
    }
    if !l.sources.is_empty() {
        return only.iter().filter_map(|n| g.path_of(l, None, n).map(|path| ZipEntry { path, name: n.clone() })).collect();
    }
    let v = g.view(l, &[], false);
    // Un gruppo, una cartella.
    let mut at = v.groups.iter().flat_map(|g| std::iter::repeat_n(super::ordine::zip_folder(&g.name), g.n));
    let files = v.files.into_iter().map(|f| (at.next().unwrap_or_default(), f)).filter(|(_, f)| only.is_empty() || only.contains(&f.name));
    files.filter_map(|(d, f)| g.path_of(l, None, &f.name).map(|path| ZipEntry { path, name: format!("{d}{}", f.name) })).collect()
}

async fn pack(s: Arc<Server>, l: Link, who: String, only: Vec<String>, title: String, more: Vec<crate::transfer::ZipEntry>) -> Result<Response, ApiErr> {
    let mut list = tokio::task::spawn_blocking(move || to_pack(&s, &l, &who, &only))
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    list.extend(more);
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
    /// Con i ritocchi chiesti da questo cliente.
    #[serde(default, rename = "as")]
    like: String,
}

async fn c_zip(State(s): State<Arc<Server>>, Path(id): Path<String>, ConnectInfo(a): ConnectInfo<SocketAddr>, Query(q): Query<ZipQuery>) -> Result<Response, ApiErr> {
    let l = enter(&s, &id, a, Some(Kind::Give))?;
    if !l.saves() {
        return Err(fail(StatusCode::FORBIDDEN, tr!("si possono solo guardare", "viewing only")));
    }
    let title = l.title.clone();
    pack(s, l, String::new(), q.only.lines().map(str::to_string).collect(), title, vec![]).await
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
    out: Option<axum::Extension<Outside>>,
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
        let keep = if out.is_some() { OUTSIDE_FREE } else { KEEP_FREE };
        if n >= MAX_FILES || free_space(s.data_dir()).is_some_and(|f| f < total + keep) {
            return Err(full());
        }
        if out.is_some() {
            let (s2, id2) = (s.clone(), id.clone());
            let held = tokio::task::spawn_blocking(move || s2.guests().held(&id2)).await.unwrap_or(0);
            if held + total > OUTSIDE_MAX {
                return Err(full());
            }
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

#[derive(Default, Deserialize)]
pub(super) struct Done {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub picks: Vec<String>,
    #[serde(default)]
    pub order: Vec<Line>,
    #[serde(default)]
    pub notes: BTreeMap<String, String>,
    #[serde(default)]
    pub low: Vec<String>,
    /// Segnate e poi tolte prima di mandare la scelta.
    #[serde(default)]
    pub dropped: Vec<String>,
    /// Contatti, se li scrive: quelli già scritti dal negozio restano.
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub email: String,
    /// Versione della pagina che il cliente aveva davanti.
    #[serde(default)]
    pub rev: Option<u32>,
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
    let r = finish(&s, l, &who, b)?;
    super::registro::auto(&s, &id, &who);
    Ok(Json(r))
}

#[derive(Deserialize)]
struct RegisterQuery {
    /// Copia per il cliente, per il negozio o tutte e due.
    #[serde(default)]
    copy: super::registro::Side,
}

/// Il registro del cliente, dal telefono: lo apre chi ha tutti e due i codici.
async fn c_register(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Response, ApiErr> {
    // Anche se le foto non si aprono dal telefono: qui dentro non ci sono.
    let l = match enter(&s, &id, a, None) {
        Err((StatusCode::FORBIDDEN, Json(e))) if e.error == SHOP_ONLY => s.guests().open(&id).ok_or_else(gone)?,
        r => r?,
    };
    if !s.guests().visitor(&id, &who).is_some_and(|v| v.done) {
        return Err(gone());
    }
    // Dal telefono, anche da fuori: uno alla volta.
    static TURN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    let _turn = TURN.acquire().await;
    super::registro::pdf(s, id, who, super::registro::Side::Customer, l.kind == Kind::Take).await
}

async fn register(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, Query(q): Query<RegisterQuery>) -> Result<Response, ApiErr> {
    super::registro::pdf(s, id, who, q.copy, true).await
}

async fn print_register(State(s): State<Arc<Server>>, Path((id, who)): Path<(String, String)>, Query(q): Query<RegisterQuery>) -> Result<StatusCode, ApiErr> {
    super::registro::print(s, id, who, q.copy).await.map(|()| StatusCode::NO_CONTENT)
}

/// «Ho finito»: l'ordine è completo, il negozio riceve l'avviso.
pub(super) fn finish(s: &Server, l: Link, who: &str, b: Done) -> Result<serde_json::Value, ApiErr> {
    let id = l.id.clone();
    let l = l.terms(s.guests().visitor(&id, who).as_ref());
    if b.rev.is_some_and(|r| r != l.rev) {
        return Err(fail(StatusCode::CONFLICT, tr!("il negozio ha appena cambiato formati o prezzi: controlla l'ordine e rimandalo", "the shop has just changed formats or prices: check the order and send it again")));
    }
    let have = if l.kind == Kind::Give {
        s.guests().have(&l, &s.guests().visitor(&id, who).unwrap_or_default(), b.picks.iter())
    } else {
        items(&s.guests().folder(&id, who).ok_or_else(gone)?)
    };
    let picks: Vec<String> = if l.kind == Kind::Give && l.choose { b.picks.into_iter().filter(|p| have.iter().any(|f| f.name == *p)).collect() } else { vec![] };
    let n = if l.kind == Kind::Give { picks.len() } else { have.len() };
    if n == 0 {
        return Err(fail(StatusCode::BAD_REQUEST, tr!("non c'è ancora nessuna foto", "there are no photos yet")));
    }
    let low: Vec<String> = have.iter().filter(|f| b.low.contains(&f.name)).map(|f| f.name.clone()).collect();
    let mut order = order(b.order, &have, &l.formats);
    if l.kind == Kind::Give {
        order.retain(|o| picks.contains(&o.file));
    }
    let notes = notes(b.notes, &have);
    let name = short(&b.name, 60);
    let number = s.guests().number(s.guests().visitor(&id, who).map_or(0, |v| v.number), now());
    let v = s
        .guests()
        .note(&id, who, |v| {
            v.name = name.clone();
            let note = short(&b.note, 1000);
            let mine: Vec<String> = order.iter().map(|o| o.file.clone()).collect();
            if l.kind == Kind::Take {
                // Foto aggiunte dopo: l'ordine di prima resta.
                add_order(&mut v.order, order);
                if v.note.is_empty() || note.is_empty() {
                    v.note.push_str(&note);
                } else if !v.note.contains(&note) {
                    v.note = short(&format!("{}\n{note}", v.note), 1000);
                }
            } else {
                for f in v.picks.clone().iter().chain(&b.dropped).filter(|f| !picks.contains(f) && have.iter().any(|h| h.name == **f)) {
                    if !v.dropped.contains_key(f) {
                        v.drop_pick(f, "");
                    }
                }
                v.dropped.retain(|f, _| !picks.contains(f));
                v.order = order;
                v.note = note;
                v.notes = notes;
            }
            for (to, t, n) in [(&mut v.phone, &b.phone, 40), (&mut v.email, &b.email, 120)] {
                let t = short(&t.replace('\n', " "), n);
                if !t.is_empty() {
                    *to = t;
                }
            }
            if v.lang.is_empty() {
                v.lang = lanusb_core::i18n::lang().code().into();
            }
            v.done = true;
            v.ready = false;
            v.number = number;
            v.low.retain(|n| !low.contains(n) && have.iter().any(|f| f.name == *n));
            v.low.extend(low);
            v.picks = picks;
            v.price_extra(&l);
            v.combine(&l, |f| mine.iter().any(|m| m == f));
        })
        .ok_or_else(|| fail(StatusCode::BAD_REQUEST, "who"))?;
    tracing::info!("clienti: «{}», {n} foto", l.title);
    s.events().push("", &l.title, crate::events::EventKind::Guest { client: l.by, name: v.name, count: n as u32, chosen: l.kind == Kind::Give });
    Ok(serde_json::json!({ "number": v.number }))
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
    combos: Vec<Combo>,
    #[serde(default)]
    show: Option<Show>,
    #[serde(default)]
    currency: String,
    #[serde(default)]
    booth: bool,
    /// Filigrana: PNG trasparente in base64.
    #[serde(default)]
    mark: Option<String>,
    #[serde(default)]
    mark_text: String,
    /// In modifica: la scadenza resta quella di prima.
    #[serde(default)]
    keep_time: bool,
    #[serde(default)]
    quota: u32,
    #[serde(default)]
    extra: Option<u32>,
    #[serde(default)]
    phones: bool,
    /// Solo per un lavoro nuovo: poi si cambiano da LanChoice.
    #[serde(default)]
    sources: Vec<Source>,
    #[serde(default)]
    day: Option<String>,
}

/// Una scheda come la vede il negozio.
pub(super) fn visitor_view(v: Visitor, files: Vec<Item>) -> serde_json::Value {
    let dropped = v.dropped.iter().map(|(f, d)| serde_json::json!({ "file": f, "at": d.at, "by": d.by, "was": d.was, "maybe": v.maybe.contains(f) })).collect::<Vec<_>>();
    serde_json::json!({ "id": v.id, "name": v.name, "note": v.note, "at": v.at, "done": v.done, "number": v.number, "ready": v.ready, "picks": v.picks, "low": v.low, "order": v.order, "deals": v.deals, "dropped": dropped, "maybe": v.maybe.len(), "notes": v.notes, "extra": v.extra, "extra_price": v.extra_price, "edits": v.edits, "phone": v.phone, "email": v.email, "address": v.address, "prices": v.prices, "folders": v.folders, "files": files })
}

#[derive(Deserialize)]
struct ListQuery {
    /// Senza gli eventi di LanChoice, che hanno il loro elenco: di quelli
    /// solo i numeri d'ordine, per lo schermo del banco.
    #[serde(default)]
    desk: u8,
}

async fn list(State(s): State<Arc<Server>>, Query(q): Query<ListQuery>) -> Json<serde_json::Value> {
    let s2 = s.clone();
    let desk = q.desk == 1;
    let links = tokio::task::spawn_blocking(move || {
        let g = s2.guests();
        g.sweep();
        g.list()
            .into_iter()
            .filter(|l| l.kind == Kind::Take || l.booth || (!desk && l.sources.is_empty()))
            .map(|l| {
                let (files, groups) = g.photos(&l.id).unwrap_or_default();
                let who: Vec<_> = g
                    .visitors(&l.id)
                    .into_iter()
                    .map(|v| {
                        let f = if l.kind == Kind::Take { items(&g.folder(&l.id, &v.id).unwrap_or_default()) } else { vec![] };
                        serde_json::json!({ "id": v.id, "name": v.name, "note": v.note, "at": v.at, "done": v.done, "number": v.number, "ready": v.ready, "picks": v.picks, "low": v.low, "order": v.order, "deals": v.deals, "dropped": v.dropped.iter().map(|(f, d)| serde_json::json!({ "file": f, "at": d.at, "by": d.by, "was": d.was, "maybe": v.maybe.contains(f) })).collect::<Vec<_>>(), "maybe": v.maybe.len(), "notes": v.notes, "extra": v.extra, "extra_price": v.extra_price, "edits": v.edits, "phone": v.phone, "email": v.email, "address": v.address, "prices": v.prices, "files": f })
                    })
                    .collect();
                serde_json::json!({ "link": l, "files": files, "groups": groups, "visitors": who })
            })
            .collect::<Vec<_>>()
    })
    .await
    .unwrap_or_default();
    let s2 = s.clone();
    let orders = if desk { tokio::task::spawn_blocking(move || super::choice::orders(s2.guests())).await.unwrap_or_default() } else { vec![] };
    Json(serde_json::json!({ "orders": orders, "enabled": s.portal_enabled(), "bases": super::lan_urls(&s).into_iter().filter(|u| !s.hotspot().is_mine(u)).collect::<Vec<_>>(), "links": links, "tablets": s.guests().tablets.view(), "outside": s.guests().outside_view(), "hotspot": s.hotspot().view(s.portal_http_port()) }))
}

async fn create(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, Json(b): Json<NewLink>) -> Result<Json<Link>, ApiErr> {
    if !s.portal_enabled() {
        return Err(disabled());
    }
    let sources = if b.kind == Kind::Give { super::choice::sources_of(&s, b.sources.clone(), &[])? } else { vec![] };
    let (l, mark) = link_of(b, who.map(|w| w.0.name))?;
    let l = Link { sources, ..l };
    s.guests().create(l, mark.as_deref()).map(Json).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Formati, prezzi, permessi, scritta e scadenza di un collegamento già fatto.
async fn edit(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<NewLink>) -> Result<Json<Link>, ApiErr> {
    let old = s.guests().get(&id).ok_or_else(gone)?;
    let (keep_time, wanted) = (b.keep_time, !b.mark_text.trim().is_empty());
    let day = b.day.is_some();
    let (n, mark) = link_of(NewLink { kind: old.kind, ..b }, None)?;
    // La stessa scritta non serve rimandarla.
    let mark = if mark.is_some() || !wanted { Some(mark) } else { None };
    let l = s.guests().edit(&id, mark, |l| {
        *l = Link { id: l.id.clone(), by: std::mem::take(&mut l.by), created: l.created, expires: if keep_time { l.expires } else { n.expires }, booth: l.booth, mark: l.mark, rev: l.rev, printed: std::mem::take(&mut l.printed), paused: l.paused, sources: std::mem::take(&mut l.sources), day: if day { n.day } else { std::mem::take(&mut l.day) }, ..n };
    });
    let l = l.ok_or_else(gone)?;
    tracing::info!("clienti: «{}» modificato", l.title);
    Ok(Json(l))
}

/// «2026-05-10», o niente.
fn day_of(d: &str) -> String {
    let c: Vec<&str> = d.split('-').collect();
    let n = |i: usize, len: usize, max: u32| c.get(i).is_some_and(|x: &&str| x.len() == len && x.bytes().all(|b| b.is_ascii_digit()) && x.parse::<u32>().is_ok_and(|v| (1..=max).contains(&v)));
    if c.len() == 3 && n(0, 4, 9999) && n(1, 2, 12) && n(2, 2, 31) { d.into() } else { String::new() }
}

fn link_of(b: NewLink, by: Option<String>) -> Result<(Link, Option<Vec<u8>>), ApiErr> {
    let title = short(&b.title.replace('\n', " "), 80);
    let mark = match b.mark.filter(|_| b.kind == Kind::Give) {
        None => None,
        Some(m) => Some(base64::engine::general_purpose::STANDARD.decode(m).ok().filter(|m| crate::thumb::Mark::open(m).is_some()).ok_or_else(|| fail(StatusCode::BAD_REQUEST, tr!("filigrana non valida", "invalid watermark")))?),
    };
    let hours = b.hours.map(|h| u64::from(h.clamp(1, 24 * 366 * 10)));
    // Le copie della cabina non restano in giro per sempre; un evento sì,
    // se il negozio non gli dà una scadenza.
    let hours = hours.or(b.booth.then_some(24 * 7));
    let (formats, combos) = super::combinati::tidy(b.formats, b.combos);
    let l = Link {
        id: String::new(),
        kind: b.kind,
        formats,
        combos,
        show: b.show,
        currency: short(&b.currency, 4),
        title: if title.is_empty() { tr!("Foto", "Photos").into() } else { title },
        by: by.unwrap_or(b.client),
        created: 0,
        expires: hours.map(|h| now() + h * 3600),
        download: b.booth && b.download,
        choose: b.choose,
        keep_days: b.keep_days.unwrap_or(7).clamp(1, 90),
        booth: b.booth,
        mark: false,
        mark_text: short(&b.mark_text.replace('\n', " "), 40),
        rev: 0,
        printed: String::new(),
        quota: if b.kind == Kind::Give { b.quota.min(10_000) } else { 0 },
        extra: b.extra.filter(|e| b.kind == Kind::Give && b.quota > 0 && *e > 0),
        phones: b.kind == Kind::Give && b.phones,
        sources: vec![],
        paused: false,
        day: day_of(b.day.as_deref().unwrap_or_default().trim()),
    };
    Ok((l, mark))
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
    // Anche in pausa: il negozio può prepararlo con calma.
    s.guests().get(id).filter(|l| l.kind == Kind::Give && l.sources.is_empty()).ok_or_else(gone)?;
    match (s.guests().folder(id, ""), safe_name(name)) {
        (Some(d), Some(n)) => Ok((d, n)),
        _ => Err(fail(StatusCode::BAD_REQUEST, tr!("nome non valido", "invalid name"))),
    }
}

async fn give_part(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>) -> Result<Json<serde_json::Value>, ApiErr> {
    let (dir, name) = give(&s, &id, &name)?;
    Ok(part_size(&dir, &name).await)
}

/// Toglie una foto preparata.
async fn give_del(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>) -> Result<StatusCode, ApiErr> {
    let (dir, name) = give(&s, &id, &name)?;
    let _ = tokio::fs::remove_file(super::part_path(&dir, &name)).await;
    tokio::fs::remove_file(dir.join(name)).await.map(|()| StatusCode::NO_CONTENT).map_err(|_| gone())
}

async fn give_put(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, Query(q): Query<FileQuery>, body: Bytes) -> Result<Response, ApiErr> {
    let (dir, name) = give(&s, &id, &name)?;
    Ok(put_chunk(&dir, &name, &q, &body).await)
}

async fn file(State(s): State<Arc<Server>>, Path((id, name)): Path<(String, String)>, Query(z): Query<ZipQuery>, Query(q): Query<FileQuery>, h: HeaderMap) -> Result<Response, ApiErr> {
    if let (false, Some(d)) = (z.like.is_empty(), s.guests().dir(&id)) {
        // Come la vuole quel cliente; se non si sa fare, com'è.
        if let Some(e) = s.guests().visitor(&id, &z.like).and_then(|v| v.edits.get(&name).cloned()) {
            let who = z.like.clone();
            let src = s.guests().get(&id).and_then(|l| s.guests().path_of(&l, None, &name));
            if let Some(p) = heavy(move || super::ritocco::edited(&d, &who, &src?, &e)).await {
                return Ok(match q.thumb {
                    Some(level) => crate::thumb::serve(p, level.min(1)).await,
                    None => crate::transfer::serve_file(&p, &super::ritocco::out_name(name.rsplit('/').next().unwrap_or_default()), None, &h, q.inline == Some(1)).await,
                });
            }
        }
    }
    send(&s, &id, &z.who, &name, &q, &h).await
}

/// Due foto intere alla volta: il server può avere altro da fare.
async fn heavy<T: Send + 'static>(f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    static TURN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _turn = TURN.acquire().await;
    tokio::task::spawn_blocking(f).await.ok().flatten()
}

async fn zip(State(s): State<Arc<Server>>, Path(id): Path<String>, Query(q): Query<ZipQuery>) -> Result<Response, ApiErr> {
    let l = s.guests().get(&id).ok_or_else(gone)?;
    let name = |w: &str| s.guests().visitor(&id, w).map(|v| v.name).filter(|n| !n.is_empty());
    let title = name(&q.who).or_else(|| name(&q.like)).unwrap_or_else(|| l.title.clone());
    let only: Vec<String> = q.only.lines().map(str::to_string).collect();
    let edits = s.guests().visitor(&id, &q.like).map(|v| v.edits).unwrap_or_default();
    // Gli originali, e in una cartella a parte quelle ritoccate come vuole lui.
    let mut more = Vec::new();
    if let Some(d) = s.guests().dir(&id) {
        for (n, e) in edits.into_iter().filter(|(n, _)| only.contains(n)) {
            let (d, who, Some(p)) = (d.clone(), q.like.clone(), s.guests().path_of(&l, None, &n)) else { continue };
            let name = format!("{}/{}", tr!("come le vuole il cliente", "as the customer wants them"), super::ritocco::out_name(&n));
            more.extend(heavy(move || super::ritocco::edited(&d, &who, &p, &e)).await.map(|path| crate::transfer::ZipEntry { path, name }));
        }
    }
    pack(s, l, q.who, only, title, more).await
}

#[cfg(test)]
mod tests {
    use super::super::PART;
    use super::*;

    fn link(kind: Kind, expires: Option<u64>) -> Link {
        Link { id: String::new(), kind, title: "Prova".into(), by: "BANCO-1".into(), created: 0, expires, download: false, choose: true, keep_days: 7, formats: vec![], combos: vec![], show: None, phones: false, sources: vec![], paused: false, day: String::new(), currency: String::new(), booth: false, mark: false, mark_text: String::new(), rev: 0, printed: String::new(), quota: 0, extra: None }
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
    fn shop_photos_stay_in_the_shop() {
        let new = |x: &str| link_of(serde_json::from_str(&format!(r#"{{"title":"Cresima",{x}}}"#)).unwrap(), None).unwrap().0;
        // Di base né telefoni né originali, anche se una versione vecchia li chiede.
        let l = new(r#""kind":"give","choose":true,"download":true"#);
        assert!(!l.reaches() && !l.saves() && !l.download);
        let l = new(r#""kind":"give","phones":true,"download":true"#);
        assert!(l.reaches() && !l.saves());
        // Un lavoro fatto prima, con il permesso di scaricare.
        let old: Link = serde_json::from_value(serde_json::json!({ "id": "", "kind": "give", "title": "x", "by": "", "created": 0, "expires": 1, "download": true, "keep_days": 7 })).unwrap();
        assert!(!old.reaches() && !old.saves());
        // Le foto che manda il cliente, e la cabina, restano come sono.
        assert!(new(r#""kind":"take""#).reaches());
        let b = new(r#""kind":"give","download":true,"booth":true"#);
        assert!(b.reaches() && b.saves());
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
    fn numbers_are_never_the_same() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        std::fs::create_dir_all(d.path().join(DIR)).unwrap();
        let t = now();
        let mut all: Vec<u32> = (0..900).map(|_| g.number(0, t)).collect();
        assert!(all.windows(2).any(|w| w[1] != w[0] + 1), "non in fila");
        // Finiti quelli di tre cifre si va a quattro, mai un doppione.
        assert!(all.iter().all(|n| (100..1000).contains(n)) && g.number(0, t) >= 1000);
        assert_eq!(g.number(all[0], t + 3600), all[0], "chi aggiunge foto tiene il suo");
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 900);
        // Dopo 48 ore tornano liberi, ma non quello di un ordine ancora in elenco.
        let l = g.create(link(Kind::Take, None), None).unwrap();
        g.note(&l.id, "0123456789abcdef", |v| v.number = 555).unwrap();
        let again: HashSet<u32> = (0..899).map(|_| g.number(0, t + NUMBER_TTL)).collect();
        assert!(again.len() == 899 && !again.contains(&555) && again.iter().all(|n| (100..1000).contains(n)));
    }

    #[test]
    fn editing_keeps_code_and_mark() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        let l = g.create(link(Kind::Give, Some(now() + 100)), Some(b"uno")).unwrap();
        let png = d.path().join(DIR).join(&l.id).join("mark.png");
        let e = g.edit(&l.id, None, |l| l.title = "Nuovo".into()).unwrap();
        assert!(e.id == l.id && e.mark && e.rev == 1 && png.exists());
        assert!(g.edit(&l.id, Some(Some(b"due".to_vec())), |_| ()).unwrap().mark);
        assert_eq!(std::fs::read(&png).unwrap(), b"due");
        assert!(!g.edit(&l.id, Some(None), |_| ()).unwrap().mark && !png.exists());
        assert_eq!(g.get(&l.id).unwrap().title, "Nuovo");
        assert!(g.edit("0123456789abcdef0123456789abcdef", None, |_| ()).is_none());
    }

    #[test]
    fn printed_signs_survive_a_restore() {
        let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let g = Guests::new(a.path());
        let l = g.create(link(Kind::Take, None), None).unwrap();
        let old = g.create(link(Kind::Take, None), None).unwrap();
        g.create(link(Kind::Give, Some(now() + 100)), None).unwrap();
        assert!(g.set_printed(&l.id, "http://192.0.2.2:7340") && g.remove(&old.id));
        // Un altro PC, con il solo file che sta nel backup.
        std::fs::copy(a.path().join(SIGNS), b.path().join(SIGNS)).unwrap();
        let h = Guests::new(b.path());
        assert!(h.open(&l.id).is_some_and(|x| x.printed == "http://192.0.2.2:7340"));
        assert_eq!(h.list().len(), 1, "solo i cartelli fissi, non quello tolto");
        assert!(h.note(&l.id, "0123456789abcdef", |_| ()).is_some());
        assert!(h.remove(&l.id));
        assert!(Guests::new(b.path()).list().is_empty(), "tolto resta tolto");
    }

    #[test]
    fn public_addresses() {
        for (a, w) in [("https://clienti.example.com/", "https://clienti.example.com"), (" clienti.example.com ", "https://clienti.example.com"), ("https://pc.rete.ts.net:8443", "https://pc.rete.ts.net:8443")] {
            assert_eq!(clean_address(a).as_deref(), Some(w));
        }
        for a in ["", "http://clienti.example.com", "https://192.0.2.2", "https://localhost", "https://server.local", "https://a.example.com/x", "https://a.example.com/?q", "https://u:p@a.example.com", "https://a b.com"] {
            assert_eq!(clean_address(a), None, "{a}");
        }
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        g.set_outside(true, "https://a.example.com".into());
        g.set_reach(Ok(()));
        assert_eq!(Guests::new(d.path()).outside_view()["ok"], true);
        // Un altro indirizzo non è ancora provato.
        g.set_outside(true, "https://b.example.com".into());
        assert_eq!(g.outside_view()["ok"], false);
        g.set_outside(false, "https://b.example.com".into());
        assert!(g.outside_address().is_none());
    }

    #[test]
    fn orders_only_what_exists() {
        let have = [Item { name: "a.jpg".into(), size: 1 }, Item { name: "b.jpg".into(), size: 1 }];
        let f = [Format { name: "10×15".into(), price: Some(30), ..Default::default() }];
        let l = |file: &str, format: &str, copies| Line { file: file.into(), format: format.into(), copies, price: Some(30) };
        let o = order(vec![l("a.jpg", "10×15", 2), l("a.jpg", "10×15", 5), l("x.jpg", "10×15", 1), l("b.jpg", "50×70", 1), l("b.jpg", "10×15", 5000)], &have, &f);
        assert_eq!(o, [l("a.jpg", "10×15", 2), l("b.jpg", "10×15", 99)]);
        let mut o = o;
        add_order(&mut o, vec![l("b.jpg", "10×15", 1), l("c.jpg", "10×15", 1)]);
        assert_eq!(o, [l("a.jpg", "10×15", 2), l("b.jpg", "10×15", 1), l("c.jpg", "10×15", 1)]);
    }

    #[test]
    fn photos_beyond_the_package_are_counted() {
        let mut v = Visitor { picks: vec!["a".into(), "b".into(), "c".into()], ..Default::default() };
        let l = |quota, extra| Link { quota, extra, ..link(Kind::Give, None) };
        for (q, e, want) in [(0, Some(500), (0, None)), (3, Some(500), (0, None)), (1, Some(500), (2, Some(500))), (2, None, (1, None))] {
            v.price_extra(&l(q, e));
            assert_eq!((v.extra, v.extra_price), want);
        }
        let have = [Item { name: "a".into(), size: 1 }];
        let n = notes([("a".to_string(), " più chiara ".to_string()), ("x".into(), "no".into())].into(), &have);
        assert_eq!(n, [("a".to_string(), "più chiara".to_string())].into());
    }

    #[test]
    fn a_fixed_sign_stays() {
        let d = tempfile::tempdir().unwrap();
        let g = Guests::new(d.path());
        let l = g.create(link(Kind::Take, None), None).unwrap();
        g.note(&l.id, "0123456789abcdef", |_| ()).unwrap();
        assert!(g.set_ready(&l.id, "0123456789abcdef", true) && g.visitors(&l.id)[0].ready);
        assert!(!g.set_ready(&l.id, "fedcba9876543210", true));
        g.sweep_at(now() + 30 * 86400);
        assert!(g.open(&l.id).is_some() && g.visitors(&l.id).is_empty());
    }
}
