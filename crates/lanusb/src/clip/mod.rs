//! **Appunti condivisi** (dalla 0.4.4): quello che si copia su un PC si
//! incolla sugli altri, da solo e subito: testo (anche formattato),
//! immagini, file e cartelle.
//!
//! * È spento finché non lo si accende su ogni PC, scegliendo con chi: gli
//!   appunti passano tra due PC solo se **tutti e due** si sono scelti.
//! * Viaggiano nello stesso canale cifrato dell'USB fisico, passando dal
//!   server, che li inoltra e non li scrive da nessuna parte.
//! * Le password copiate dai gestori di password (che lo segnalano) non
//!   partono.
//! * I file arrivano subito nella cartella di lavoro dell'altro PC, così
//!   incollare è immediato; oltre la misura scelta non partono.
//!
//! Il formato sul canale: messaggi con un byte di tipo, 1 = comando JSON,
//! 2 = dati (16 byte di identificativo, poi i byte dei formati e dei file
//! uno dopo l'altro, nell'ordine dell'annuncio).

pub mod hub;
#[cfg(target_os = "macos")]
#[path = "os_mac.rs"]
mod os;
#[cfg(all(unix, not(target_os = "macos")))]
#[path = "os_x11.rs"]
mod os;
#[cfg(windows)]
#[path = "os_windows.rs"]
mod os;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
fn lock_child(m: &Mutex<std::process::Child>) -> std::sync::MutexGuard<'_, std::process::Child> {
    lock(m)
}

/// Tutti i PC (i telefoni si scelgono per nome).
pub const ALL: &str = "*";
/// Dati per messaggio.
const BLOCK: usize = 256 * 1024;
/// Testo, immagini e formati dei programmi, tutti insieme.
pub const MAX_MEMORY: u64 = 96 << 20;
/// File e cartelle in una copia.
const MAX_FILES: usize = 5000;
/// Avviso «pronti da incollare» quando i file sono grossi.
const TELL_OVER: u64 = 20 << 20;

pub const TEXT: &str = "text/plain";
pub const HTML: &str = "text/html";
pub const RTF: &str = "text/rtf";
pub const PNG: &str = "image/png";

type Id = [u8; 16];

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

// ------------------------------------------------------------ scelte

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Con chi: [`ALL`] e/o i nomi.
    pub with: Vec<String>,
    pub images: bool,
    pub files: bool,
    /// Oltre questa misura (MB) i file copiati non partono.
    pub max_mb: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { on: false, with: vec![ALL.into()], images: true, files: true, max_mb: 500 }
    }
}

fn settings_file() -> PathBuf {
    crate::gui::user_dir().join("appunti.json")
}
fn state_file() -> PathBuf {
    crate::gui::user_dir().join("appunti-stato.json")
}
/// File ricevuti con gli appunti, in attesa di essere incollati.
fn spool() -> PathBuf {
    crate::gui::user_dir().join("appunti")
}

pub fn load() -> Settings {
    std::fs::read(settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(s: &Settings) -> std::io::Result<()> {
    if let Some(d) = settings_file().parent() {
        std::fs::create_dir_all(d)?;
    }
    lanusb_core::fsutil::write_atomic(&settings_file(), &serde_json::to_vec_pretty(s).unwrap_or_default())
}

/// Com'è messo adesso, scritto dall'agente per la finestra. Mai il
/// contenuto degli appunti.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// Collegato ad almeno un server.
    pub connected: bool,
    /// Chi li condivide con questo PC in questo momento.
    pub who: Vec<String>,
    /// Perché non funziona su questo PC.
    pub error: String,
    pub last: Option<Last>,
    /// File in arrivo o in partenza: fatti e totale.
    pub moving: Option<(u64, u64)>,
    pub at: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Last {
    /// Da chi è arrivato (vuoto: copiato qui).
    pub from: String,
    /// A chi è andato.
    pub to: Vec<String>,
    /// `text`, `image`, `files`, `too_big`.
    pub what: String,
    pub count: usize,
    pub size: u64,
    pub at: u64,
}

pub fn state() -> State {
    std::fs::read(state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

// ------------------------------------------------------------ contenuto

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Format {
    pub m: String,
    pub n: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Percorso dentro la copia, con «/».
    pub p: String,
    #[serde(default)]
    pub n: u64,
    /// Cartella.
    #[serde(default)]
    pub d: bool,
}

/// Annuncio di una copia: poi arrivano i dati, nello stesso ordine.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub id: String,
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub formats: Vec<Format>,
    #[serde(default)]
    pub files: Vec<Entry>,
}

impl Manifest {
    pub fn memory(&self) -> u64 {
        self.formats.iter().fold(0, |a, f| a.saturating_add(f.n))
    }
    pub fn disk(&self) -> u64 {
        self.files.iter().fold(0, |a, f| a.saturating_add(f.n))
    }
    fn what(&self) -> &'static str {
        if !self.files.is_empty() {
            "files"
        } else if self.formats.iter().any(|f| f.m != PNG) {
            "text"
        } else {
            "image"
        }
    }
    fn last(&self) -> Last {
        Last { what: self.what().into(), count: self.files.iter().filter(|f| !f.p.contains('/')).count(), size: if self.files.is_empty() { self.memory() } else { self.disk() }, at: now(), ..Default::default() }
    }
}

/// Comandi sul canale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Msg {
    /// Dal PC: con chi condivide.
    Hello { with: Vec<String> },
    /// Dal server: chi condivide con te adesso.
    Who { names: Vec<String> },
    Clip(Manifest),
    /// Dal server a chi ha copiato: a chi sta andando.
    To { id: String, names: Vec<String> },
    /// Copia superata da una nuova.
    Cancel { id: String },
    Ping,
    #[serde(other)]
    Other,
}

pub fn encode(m: &Msg) -> Vec<u8> {
    let mut v = vec![1u8];
    v.extend(serde_json::to_vec(m).unwrap_or_default());
    v
}

fn data(id: &Id, bytes: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(17 + bytes.len());
    v.push(2);
    v.extend_from_slice(id);
    v.extend_from_slice(bytes);
    v
}

pub enum Packet<'a> {
    Msg(Msg),
    Data(Id, &'a [u8]),
}

pub fn decode(b: &[u8]) -> Option<Packet<'_>> {
    match *b.first()? {
        1 => serde_json::from_slice(&b[1..]).ok().map(Packet::Msg),
        2 => Some(Packet::Data(b.get(1..17)?.try_into().ok()?, &b[17..])),
        _ => None,
    }
}

/// Quello che c'è negli appunti di questo PC.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Content {
    /// Prima il testo semplice, se c'è.
    pub formats: Vec<(String, Vec<u8>)>,
    pub files: Vec<PathBuf>,
}

impl Content {
    fn is_empty(&self) -> bool {
        self.formats.iter().all(|f| f.1.is_empty()) && self.files.is_empty()
    }
}

/// Una copia fatta qui, pronta da mandare.
struct Outgoing {
    id: Id,
    manifest: Manifest,
    formats: Vec<Vec<u8>>,
    files: Vec<PathBuf>,
}

/// Elenco dei file e delle cartelle scelti (i collegamenti si saltano).
fn walk(roots: &[PathBuf]) -> Option<Vec<(Entry, PathBuf)>> {
    fn add(p: &Path, rel: String, out: &mut Vec<(Entry, PathBuf)>) -> Option<()> {
        if out.len() >= MAX_FILES {
            return None;
        }
        let Ok(m) = std::fs::symlink_metadata(p) else { return Some(()) };
        if m.is_dir() {
            out.push((Entry { p: rel.clone(), n: 0, d: true }, p.into()));
            let mut l: Vec<_> = std::fs::read_dir(p).into_iter().flatten().flatten().collect();
            l.sort_by_key(std::fs::DirEntry::file_name);
            for e in l {
                add(&e.path(), format!("{rel}/{}", crate::exchange::fix_file_name(&e.file_name().to_string_lossy())), out)?;
            }
        } else if m.is_file() {
            out.push((Entry { p: rel, n: m.len(), d: false }, p.into()));
        }
        Some(())
    }
    let mut out = Vec::new();
    for r in roots {
        // Un disco intero (`D:\`) non ha nome: non si manda.
        let name = r.file_name()?.to_string_lossy().into_owned();
        add(r, crate::exchange::fix_file_name(&name), &mut out)?;
    }
    Some(out)
}

impl Outgoing {
    /// `Err`: troppo grande (byte).
    fn new(c: Content, st: &Settings) -> Result<Option<Self>, u64> {
        let mut formats: Vec<(String, Vec<u8>)> = c.formats.into_iter().filter(|f| !f.1.is_empty() && (st.images || !f.0.starts_with("image/"))).collect();
        formats.sort_by_key(|f| f.0 != TEXT);
        let list = if st.files && !c.files.is_empty() { walk(&c.files).ok_or(u64::MAX)? } else { Vec::new() };
        if list.is_empty() && formats.is_empty() {
            return Ok(None);
        }
        // Con i file non serve altro (i percorsi di qui non valgono altrove).
        if !list.is_empty() {
            formats.clear();
        }
        while formats.iter().map(|f| f.1.len() as u64).sum::<u64>() > MAX_MEMORY {
            // Prima si rinuncia al formato più grosso.
            let Some(i) = (0..formats.len()).max_by_key(|&i| formats[i].1.len()) else { break };
            let n = formats.remove(i).1.len() as u64;
            if formats.is_empty() {
                return Err(n);
            }
        }
        let id: Id = *uuid::Uuid::new_v4().as_bytes();
        let manifest = Manifest { id: hex(&id), from: String::new(), formats: formats.iter().map(|(m, b)| Format { m: m.clone(), n: b.len() as u64 }).collect(), files: list.iter().map(|x| x.0.clone()).collect() };
        if manifest.disk() > u64::from(st.max_mb) << 20 {
            return Err(manifest.disk());
        }
        Ok(Some(Self { id, manifest, formats: formats.into_iter().map(|f| f.1).collect(), files: list.into_iter().filter(|x| !x.0.d).map(|x| x.1).collect() }))
    }
}

fn hex(b: &[u8]) -> String {
    lanusb_core::identity::hex(b)
}

fn unhex(s: &str) -> Option<Id> {
    lanusb_core::identity::unhex(s)?.try_into().ok()
}

/// Legge a blocchi i dati di una copia.
struct Pump {
    o: Arc<Outgoing>,
    part: usize,
    off: u64,
    file: Option<std::fs::File>,
    sent: u64,
}

impl Pump {
    fn new(o: Arc<Outgoing>) -> Self {
        Self { o, part: 0, off: 0, file: None, sent: 0 }
    }

    /// `Ok(None)`: finita. Errore: un file è cambiato o non si legge più.
    fn next(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        let sizes = |i: usize| self.o.manifest.formats.get(i).map(|f| f.n).or_else(|| self.o.manifest.files.iter().filter(|f| !f.d).nth(i - self.o.formats.len()).map(|f| f.n));
        loop {
            let Some(size) = sizes(self.part) else { return Ok(None) };
            if self.off >= size {
                self.part += 1;
                self.off = 0;
                self.file = None;
                continue;
            }
            let n = (size - self.off).min(BLOCK as u64) as usize;
            let mut buf = vec![0u8; n];
            if let Some(f) = self.o.formats.get(self.part) {
                let a = self.off as usize;
                buf.copy_from_slice(&f[a..a + n]);
            } else {
                if self.file.is_none() {
                    self.file = Some(std::fs::File::open(&self.o.files[self.part - self.o.formats.len()])?);
                }
                self.file.as_mut().expect("aperto").read_exact(&mut buf)?;
            }
            self.off += n as u64;
            self.sent += n as u64;
            return Ok(Some(data(&self.o.id, &buf)));
        }
    }
}

/// Una copia in arrivo da un altro PC.
struct Incoming {
    m: Manifest,
    dir: PathBuf,
    /// Ordine di arrivo: vale l'ultima copia, non l'ultima finita.
    order: u64,
    part: usize,
    off: u64,
    formats: Vec<Vec<u8>>,
    file: Option<std::fs::File>,
    got: u64,
}

/// Percorso sicuro dentro la cartella: niente «..», radici, nomi speciali.
fn safe_rel(p: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    let mut n = 0;
    for c in p.split('/') {
        if c.is_empty() || c == "." || c == ".." || c.contains(['\\', ':']) || c.chars().any(char::is_control) || crate::exchange::fix_file_name(c) != c {
            return None;
        }
        out.push(c);
        n += 1;
    }
    (n > 0 && n < 64).then_some(out)
}

impl Incoming {
    fn new(m: Manifest, base: &Path, order: u64, max_disk: u64) -> Option<Self> {
        let id = unhex(&m.id)?;
        if m.memory() > MAX_MEMORY || m.disk() > max_disk || m.files.len() > MAX_FILES || m.formats.len() > 32 || m.files.iter().any(|f| safe_rel(&f.p).is_none()) {
            return None;
        }
        let dir = base.join(hex(&id));
        let formats = m.formats.iter().map(|f| Vec::with_capacity(f.n as usize)).collect();
        let mut me = Self { m, dir, order, part: 0, off: 0, formats, file: None, got: 0 };
        if !me.m.files.is_empty() {
            std::fs::create_dir_all(&me.dir).ok()?;
            for d in me.m.files.iter().filter(|f| f.d) {
                std::fs::create_dir_all(me.dir.join(safe_rel(&d.p)?)).ok()?;
            }
        }
        me.skip_empty().ok()?;
        Some(me)
    }

    fn total(&self) -> u64 {
        self.m.memory() + self.m.disk()
    }

    /// Elemento corrente: misura e percorso (None per i formati).
    fn current(&self) -> Option<(u64, Option<PathBuf>)> {
        if let Some(f) = self.m.formats.get(self.part) {
            return Some((f.n, None));
        }
        let f = self.m.files.iter().filter(|f| !f.d).nth(self.part - self.m.formats.len())?;
        Some((f.n, Some(self.dir.join(safe_rel(&f.p)?))))
    }

    /// Crea i file vuoti e passa al primo elemento che aspetta dati.
    fn skip_empty(&mut self) -> std::io::Result<()> {
        while let Some((n, path)) = self.current() {
            if let (Some(p), None) = (&path, &self.file) {
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d)?;
                }
                self.file = Some(std::fs::File::create(p)?);
            }
            if self.off < n {
                break;
            }
            self.part += 1;
            self.off = 0;
            self.file = None;
        }
        Ok(())
    }

    /// Aggiunge dati; `true` quando c'è tutto.
    fn push(&mut self, mut b: &[u8]) -> std::io::Result<bool> {
        while !b.is_empty() {
            let Some((n, _)) = self.current() else { return Err(std::io::Error::other("dati in più")) };
            let k = ((n - self.off).min(b.len() as u64)) as usize;
            match &mut self.file {
                Some(f) => f.write_all(&b[..k])?,
                None => self.formats[self.part].extend_from_slice(&b[..k]),
            }
            self.off += k as u64;
            self.got += k as u64;
            b = &b[k..];
            self.skip_empty()?;
        }
        Ok(self.current().is_none())
    }

    fn content(self) -> Content {
        let files = self.m.files.iter().filter(|f| !f.p.contains('/')).filter_map(|f| safe_rel(&f.p)).map(|p| self.dir.join(p)).collect();
        Content { formats: self.m.formats.into_iter().map(|f| f.m).zip(self.formats).collect(), files }
    }
}

/// Toglie i file ricevuti con le copie di prima: dopo un'ora (qualcuno può
/// star ancora incollando) e comunque oltre le ultime cinque.
fn tidy(base: &Path, keep: &str, age: Duration) {
    let mut l: Vec<(Duration, PathBuf)> = std::fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy() != keep && unhex(&e.file_name().to_string_lossy()).is_some())
        .map(|e| (e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).unwrap_or_default(), e.path()))
        .collect();
    l.sort();
    for (i, (a, p)) in l.into_iter().enumerate() {
        if a > age || i >= 5 {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

// ------------------------------------------------------------ HTML di Windows

/// Da «HTML Format» di Windows all'HTML vero.
pub fn from_cf_html(b: &[u8]) -> Option<Vec<u8>> {
    let head = String::from_utf8_lossy(&b[..b.len().min(600)]).into_owned();
    let num = |k: &str| head.lines().find_map(|l| l.trim().strip_prefix(k)).and_then(|v| v.trim().parse::<i64>().ok());
    let (mut a, mut z) = (num("StartHTML:")?, num("EndHTML:")?);
    if a < 0 || z < 0 {
        (a, z) = (num("StartFragment:")?, num("EndFragment:")?);
    }
    let (a, z) = (usize::try_from(a).ok()?, usize::try_from(z).ok()?.min(b.len()));
    let h = b.get(a..z)?;
    let end = h.iter().rposition(|&c| c != 0).map_or(0, |i| i + 1);
    (end > 0).then(|| h[..end].to_vec())
}

/// Dall'HTML a «HTML Format» di Windows.
pub fn to_cf_html(html: &[u8]) -> Vec<u8> {
    const S: &str = "<!--StartFragment-->";
    const E: &str = "<!--EndFragment-->";
    let t = String::from_utf8_lossy(html);
    let t = if t.contains(S) && t.contains(E) {
        t.into_owned()
    } else {
        // Dentro il corpo, se c'è.
        let low = t.to_ascii_lowercase();
        let a = low.find("<body").and_then(|i| low[i..].find('>').map(|j| i + j + 1));
        match (a, low.rfind("</body")) {
            (Some(a), Some(z)) if a <= z => format!("{}{S}{}{E}{}", &t[..a], &t[a..z], &t[z..]),
            _ => format!("<html><body>{S}{t}{E}</body></html>"),
        }
    };
    let head = |a: usize, b: usize, c: usize, d: usize| format!("Version:0.9\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n");
    let n = head(0, 0, 0, 0).len();
    let (c, d) = (t.find(S).unwrap_or(0) + S.len(), t.find(E).unwrap_or(t.len()));
    let mut out = head(n, n + t.len(), n + c, n + d).into_bytes();
    out.extend_from_slice(t.as_bytes());
    out
}

// ------------------------------------------------------------ immagini

/// Immagine «DIB» degli appunti di Windows → PNG.
pub fn dib_to_png(b: &[u8]) -> Option<Vec<u8>> {
    let u32_ = |o: usize| b.get(o..o + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    let u16_ = |o: usize| b.get(o..o + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let head = u32_(0)? as usize;
    let (w, h, bits, comp) = (u32_(4)? as i32, u32_(8)? as i32, u16_(14)?, u32_(16)?);
    let (down, w, rows) = (h < 0, usize::try_from(w).ok()?, h.unsigned_abs() as usize);
    if w == 0 || rows == 0 || w.checked_mul(rows)? > 400_000_000 || !matches!((bits, comp), (24, 0) | (32, 0 | 3)) {
        return None;
    }
    // Le maschere dopo l'intestazione corta; in quella lunga (V4/V5) sono dentro.
    let masks = comp == 3;
    let start = head + if masks && head == 40 { 12 } else { 0 };
    let (rm, gm, bm) = if masks { (u32_(40)?, u32_(44)?, u32_(48)?) } else { (0xff_0000, 0xff00, 0xff) };
    let alpha_mask = if masks && head >= 56 { u32_(52)? } else { 0 };
    let bytes = usize::from(bits) / 8;
    let stride = (w * bytes).div_ceil(4) * 4;
    let px = b.get(start..start + stride.checked_mul(rows)?)?;
    let sh = |m: u32| if m == 0 { 0 } else { m.trailing_zeros() };
    let alpha = alpha_mask == 0xff00_0000 && px.chunks_exact(4).any(|p| p[3] != 0);
    let ch = if alpha { 4 } else { 3 };
    let mut out = Vec::with_capacity(w * rows * ch);
    for y in 0..rows {
        let r = &px[if down { y } else { rows - 1 - y } * stride..][..w * bytes];
        for p in r.chunks_exact(bytes) {
            if bytes == 3 {
                out.extend_from_slice(&[p[2], p[1], p[0]]);
            } else {
                let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                out.extend_from_slice(&[(((v & rm) >> sh(rm)) & 255) as u8, (((v & gm) >> sh(gm)) & 255) as u8, (((v & bm) >> sh(bm)) & 255) as u8]);
                if alpha {
                    out.push(p[3]);
                }
            }
        }
    }
    let mut f = Vec::new();
    let mut e = png::Encoder::new(&mut f, w as u32, rows as u32);
    e.set_color(if alpha { png::ColorType::Rgba } else { png::ColorType::Rgb });
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    e.write_header().ok()?.write_image_data(&out).ok()?;
    Some(f)
}

/// PNG → immagine «DIB» a 32 bit, che capiscono tutti i programmi.
pub fn png_to_dib(b: &[u8]) -> Option<Vec<u8>> {
    let mut d = png::Decoder::new(std::io::Cursor::new(b));
    d.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut r = d.read_info().ok()?;
    let mut px = vec![0u8; r.output_buffer_size().filter(|n| *n <= 1_600_000_000)?];
    let i = r.next_frame(&mut px).ok()?;
    let (w, h, ch) = (i.width as usize, i.height as usize, i.color_type.samples());
    let mut out = Vec::with_capacity(40 + w * h * 4);
    out.extend(40u32.to_le_bytes());
    out.extend((w as i32).to_le_bytes());
    out.extend((h as i32).to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(32u16.to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(((w * h * 4) as u32).to_le_bytes());
    out.extend([0u8; 16]);
    for y in (0..h).rev() {
        for p in px[y * i.line_size..][..w * ch].chunks_exact(ch) {
            let (r, g, b, a) = match ch {
                1 => (p[0], p[0], p[0], 255),
                2 => (p[0], p[0], p[0], p[1]),
                3 => (p[0], p[1], p[2], 255),
                _ => (p[0], p[1], p[2], p[3]),
            };
            // Il DIB non ha trasparenza: si posa sul bianco.
            let on = |c: u8| ((u32::from(c) * u32::from(a) + 255 * (255 - u32::from(a))) / 255) as u8;
            out.extend_from_slice(&[on(b), on(g), on(r), 255]);
        }
    }
    Some(out)
}

// ------------------------------------------------------------ agente

/// Riconosce la stessa copia rimessa negli appunti da un altro programma
/// (gestori degli appunti, desktop remoto): non si rimanda.
fn fingerprint(c: &Content) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    if let Some(t) = c.formats.iter().find(|f| f.0 == TEXT) {
        // Gli a capo cambiano da un sistema all'altro.
        t.1.iter().filter(|b| **b != b'\r').for_each(|b| b.hash(&mut h));
    } else {
        c.formats.hash(&mut h);
    }
    for f in &c.files {
        f.hash(&mut h);
        std::fs::metadata(f).ok().map(|m| (m.len(), m.modified().ok())).hash(&mut h);
    }
    h.finish()
}

/// Ordine al filo che tiene gli appunti del sistema.
pub enum Cmd {
    Set(Content),
    Stop,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Server collegati e chi c'è su ognuno.
    who: Mutex<HashMap<String, Vec<String>>>,
    order: std::sync::atomic::AtomicU64,
    applied: std::sync::atomic::AtomicU64,
    print: std::sync::atomic::AtomicU64,
    /// Copie già viste: lo stesso PC può essere collegato a più server.
    seen: Mutex<std::collections::VecDeque<Id>>,
}

impl Shared {
    fn update(&self, f: impl FnOnce(&mut State)) {
        let mut g = lock(&self.state);
        let before = g.clone();
        f(&mut g);
        if *g != before {
            g.at = now();
            let _ = std::fs::write(state_file(), serde_json::to_vec(&*g).unwrap_or_default());
        }
    }

    fn refresh_who(&self) {
        let (on, mut names) = {
            let w = lock(&self.who);
            (!w.is_empty(), w.values().flatten().cloned().collect::<Vec<_>>())
        };
        names.sort();
        names.dedup();
        self.update(|s| {
            s.connected = on;
            s.who = names;
        });
    }

    /// `false` se questa copia sta già arrivando per un'altra strada.
    fn first(&self, id: Id) -> bool {
        let mut g = lock(&self.seen);
        if g.contains(&id) {
            return false;
        }
        g.push_back(id);
        if g.len() > 50 {
            g.pop_front();
        }
        true
    }

    fn next(&self) -> u64 {
        self.order.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }
}

/// Appunti condivisi di questo PC, finché l'agente è aperto. `local`: il
/// server è su questo PC.
pub async fn run(local: bool) {
    let mut active: Option<(Settings, Vec<String>, Running)> = None;
    loop {
        let st = load();
        let mut servers: Vec<String> = crate::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
        if local {
            servers.push(String::new());
        }
        let same = active.as_ref().is_some_and(|(s, v, r)| *s == st && *v == servers && r.alive());
        if !same {
            // Spento o cambiato: si chiude tutto e, se serve, si riparte.
            drop(active.take());
            if st.on {
                tidy(&spool(), "", Duration::from_secs(3600));
                active = Some((st.clone(), servers.clone(), Running::start(st, servers)));
            } else if state().connected {
                let _ = std::fs::write(state_file(), serde_json::to_vec(&State::default()).unwrap_or_default());
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

struct Running {
    tasks: Vec<tokio::task::JoinHandle<()>>,
    os: std::sync::mpsc::Sender<Cmd>,
    thread: std::thread::JoinHandle<()>,
    retry: Instant,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.os.send(Cmd::Stop);
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

impl Running {
    /// Il filo degli appunti può fermarsi (sessione grafica non ancora
    /// pronta): si riprova dopo un po'.
    fn alive(&self) -> bool {
        !self.thread.is_finished() || self.retry.elapsed() < Duration::from_secs(30)
    }

    fn start(st: Settings, servers: Vec<String>) -> Self {
        let sh = Arc::new(Shared::default());
        sh.update(|s| *s = State { at: 1, ..Default::default() });
        let (os_tx, os_rx) = std::sync::mpsc::channel();
        let (tx, _) = tokio::sync::broadcast::channel::<(u64, Arc<Outgoing>)>(8);
        let (tx2, sh2, st2) = (tx.clone(), sh.clone(), st.clone());
        let thread = std::thread::Builder::new()
            .name("appunti".into())
            .spawn(move || {
                let sh3 = sh2.clone();
                let r = os::run(os_rx, st2.images, move |c| {
                    if c.is_empty() || sh2.print.swap(fingerprint(&c), std::sync::atomic::Ordering::SeqCst) == fingerprint(&c) {
                        return;
                    }
                    let order = sh2.next();
                    sh2.applied.store(order, std::sync::atomic::Ordering::SeqCst);
                    match Outgoing::new(c, &st2) {
                        Ok(Some(o)) => {
                            sh2.update(|s| s.last = Some(o.manifest.last()));
                            let _ = tx2.send((order, Arc::new(o)));
                        }
                        Ok(None) => {}
                        Err(size) => sh2.update(|s| s.last = Some(Last { what: "too_big".into(), size: if size == u64::MAX { 0 } else { size }, at: now(), ..Default::default() })),
                    }
                });
                if let Err(e) = r {
                    tracing::warn!("appunti condivisi: {e}");
                    sh3.update(|s| s.error = e);
                }
            })
            .expect("filo degli appunti");
        let tasks = servers
            .into_iter()
            .map(|id| {
                let (sh, st, tx, os) = (sh.clone(), st.clone(), tx.clone(), os_tx.clone());
                tokio::spawn(async move {
                    let mut pause = 2;
                    loop {
                        let t = Instant::now();
                        if let Err(e) = follow(&id, &st, &sh, tx.subscribe(), &os).await {
                            tracing::debug!("appunti condivisi: {e:#}");
                        }
                        lock(&sh.who).remove(&id);
                        sh.refresh_who();
                        // Server spento o di una versione di prima: con calma.
                        pause = if t.elapsed() > Duration::from_secs(60) { 2 } else { (pause * 2).min(60) };
                        tokio::time::sleep(Duration::from_secs(pause)).await;
                    }
                })
            })
            .collect();
        Self { tasks, os: os_tx, thread, retry: Instant::now() }
    }
}

/// Un collegamento a un server, finché regge.
async fn follow(id: &str, st: &Settings, sh: &Arc<Shared>, mut copies: tokio::sync::broadcast::Receiver<(u64, Arc<Outgoing>)>, os: &std::sync::mpsc::Sender<Cmd>) -> anyhow::Result<()> {
    let ch = if id.is_empty() {
        let addr = crate::client::ApiClient::new("127.0.0.1")?.clip_addr().await?;
        crate::tunnel::connect_clip(None, &addr).await?
    } else {
        let api = crate::net::Connector::system().connect(Some(id)).await?;
        let peer = api.tunnel_peer().ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("server non abbinato", "server not paired")))?;
        crate::tunnel::connect_clip(Some(&peer), &api.clip_addr().await?).await?
    };
    let (mut rx, mut tx) = ch.messages();
    tx.send(&encode(&Msg::Hello { with: st.with.clone() })).await?;
    lock(&sh.who).insert(id.into(), Vec::new());
    sh.refresh_who();

    let (sh2, os2, id2) = (sh.clone(), os.clone(), id.to_string());
    let max_disk = if st.files { u64::from(st.max_mb) << 20 } else { 0 };
    let receive = async move {
        let base = spool();
        let mut arriving: HashMap<Id, Incoming> = HashMap::new();
        let mut shown = Instant::now();
        loop {
            // Il server manda almeno un segno ogni 20 secondi.
            let b = tokio::time::timeout(Duration::from_secs(65), rx.recv()).await??;
            let Some(b) = b else { anyhow::bail!("chiuso dal server") };
            match decode(&b) {
                Some(Packet::Msg(Msg::Who { names })) => {
                    lock(&sh2.who).insert(id2.clone(), names);
                    sh2.refresh_who();
                }
                Some(Packet::Msg(Msg::To { names, .. })) => sh2.update(|s| {
                    if let Some(l) = s.last.as_mut().filter(|l| l.from.is_empty()) {
                        l.to.extend(names);
                        l.to.sort();
                        l.to.dedup();
                    }
                }),
                Some(Packet::Msg(Msg::Clip(m))) => {
                    let order = sh2.next();
                    let Some(key) = unhex(&m.id).filter(|k| sh2.first(*k)) else { continue };
                    if !m.files.is_empty() && max_disk == 0 {
                        continue;
                    }
                    let room = crate::storage::space(base.parent().unwrap_or(&base)).is_none_or(|(_, free)| free > m.disk() + (1 << 30));
                    if let Some(mut i) = Incoming::new(m, &base, order, max_disk).filter(|_| room) {
                        // Solo elementi vuoti: è già completa.
                        if i.push(&[]).unwrap_or(false) {
                            apply(&sh2, &os2, i);
                        } else {
                            arriving.insert(key, i);
                        }
                    }
                }
                Some(Packet::Data(key, d)) => {
                    let Some(i) = arriving.get_mut(&key) else { continue };
                    let big = i.total() > 4 << 20;
                    match tokio::task::block_in_place(|| i.push(d)) {
                        Ok(true) => {
                            if let Some(i) = arriving.remove(&key) {
                                apply(&sh2, &os2, i);
                            }
                            sh2.update(|s| s.moving = None);
                        }
                        Ok(false) if big && shown.elapsed() > Duration::from_millis(400) => {
                            shown = Instant::now();
                            let p = (i.got, i.total());
                            sh2.update(|s| s.moving = Some(p));
                        }
                        Ok(false) => {}
                        Err(e) => {
                            tracing::warn!("appunti condivisi: copia non ricevuta: {e}");
                            if let Some(i) = arriving.remove(&key) {
                                let _ = std::fs::remove_dir_all(&i.dir);
                            }
                            sh2.update(|s| s.moving = None);
                        }
                    }
                }
                Some(Packet::Msg(Msg::Cancel { id })) => {
                    if let Some(i) = unhex(&id).and_then(|k| arriving.remove(&k)) {
                        let _ = std::fs::remove_dir_all(&i.dir);
                        sh2.update(|s| s.moving = None);
                    }
                }
                _ => {}
            }
        }
    };

    let sh3 = sh.clone();
    let send = async move {
        let mut pump: Option<Pump> = None;
        let mut beat = tokio::time::interval(Duration::from_secs(20));
        let mut shown = Instant::now();
        loop {
            // Una copia nuova passa davanti a quella che sta partendo.
            let new = if pump.is_some() {
                match copies.try_recv() {
                    Ok(c) => Some(c),
                    Err(tokio::sync::broadcast::error::TryRecvError::Closed) => return Ok(()),
                    Err(_) => None,
                }
            } else {
                tokio::select! {
                    c = copies.recv() => match c {
                        Ok(c) => Some(c),
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(_) => return Ok(()),
                    },
                    _ = beat.tick() => { tx.send(&encode(&Msg::Ping)).await?; None }
                }
            };
            if let Some((_, o)) = new {
                if let Some(p) = pump.take() {
                    tx.send(&encode(&Msg::Cancel { id: p.o.manifest.id.clone() })).await?;
                }
                tx.send(&encode(&Msg::Clip(o.manifest.clone()))).await?;
                pump = Some(Pump::new(o));
            }
            let Some(p) = &mut pump else { continue };
            match tokio::task::block_in_place(|| p.next()) {
                Ok(Some(b)) => {
                    tx.send(&b).await?;
                    let total = p.o.manifest.memory() + p.o.manifest.disk();
                    if total > 4 << 20 && shown.elapsed() > Duration::from_millis(400) {
                        shown = Instant::now();
                        let at = (p.sent, total);
                        sh3.update(|s| s.moving = Some(at));
                    }
                }
                Ok(None) => {
                    pump = None;
                    sh3.update(|s| s.moving = None);
                }
                Err(e) => {
                    tracing::warn!("appunti condivisi: file non leggibile: {e}");
                    tx.send(&encode(&Msg::Cancel { id: p.o.manifest.id.clone() })).await?;
                    pump = None;
                    sh3.update(|s| s.moving = None);
                }
            }
        }
    };
    tokio::select! { r = receive => r, r = send => r }
}

/// La copia è arrivata tutta: va negli appunti, se nel frattempo non c'è
/// niente di più nuovo.
fn apply(sh: &Shared, os: &std::sync::mpsc::Sender<Cmd>, i: Incoming) {
    let before = sh.applied.fetch_max(i.order, std::sync::atomic::Ordering::SeqCst);
    if before > i.order {
        let _ = std::fs::remove_dir_all(&i.dir);
        return;
    }
    let mut last = i.m.last();
    last.from = i.m.from.clone();
    tracing::info!("appunti da {}: {} ({} byte)", last.from, last.what, last.size);
    if !i.m.files.is_empty() {
        tidy(&spool(), &i.m.id, Duration::from_secs(3600));
        if last.size > TELL_OVER {
            crate::notify::show(crate::notify::Note {
                title: lanusb_core::tr!("Pronto da incollare", "Ready to paste").into(),
                body: lanusb_core::tr!(format!("{} da {}", crate::format::size(last.size), last.from), format!("{} from {}", crate::format::size(last.size), last.from)),
                actions: vec![],
            });
        }
    }
    let c = i.content();
    sh.print.store(fingerprint(&c), std::sync::atomic::Ordering::SeqCst);
    let _ = os.send(Cmd::Set(c));
    sh.update(|s| s.last = Some(last));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_with_folders_arrives_identical() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("Foto è");
        std::fs::create_dir_all(src.join("sotto/vuota")).unwrap();
        std::fs::write(src.join("a.bin"), vec![7u8; BLOCK + 10]).unwrap();
        std::fs::write(src.join("sotto/b.txt"), b"ciao").unwrap();
        std::fs::write(src.join("zero"), b"").unwrap();
        let one = d.path().join("uno.txt");
        std::fs::write(&one, b"1").unwrap();
        let c = Content { formats: vec![(TEXT.into(), b"percorso".to_vec())], files: vec![src.clone(), one] };
        let o = Arc::new(Outgoing::new(c.clone(), &Settings::default()).unwrap().unwrap());
        assert!(o.manifest.formats.is_empty(), "con i file, solo i file");
        let base = d.path().join("arrivo");
        let mut i = Incoming::new(o.manifest.clone(), &base, 1, 1 << 30).unwrap();
        let mut p = Pump::new(o.clone());
        let mut done = false;
        while let Some(b) = p.next().unwrap() {
            assert!(!done);
            let Some(Packet::Data(id, x)) = decode(&b) else { panic!() };
            assert_eq!(id, o.id);
            done = i.push(x).unwrap();
        }
        assert!(done);
        let got = i.content();
        assert_eq!(got.files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>(), ["Foto è", "uno.txt"]);
        assert_eq!(std::fs::read(got.files[0].join("a.bin")).unwrap(), vec![7u8; BLOCK + 10]);
        assert_eq!(std::fs::read(got.files[0].join("sotto/b.txt")).unwrap(), b"ciao");
        assert!(got.files[0].join("sotto/vuota").is_dir() && got.files[0].join("zero").is_file());
        // Troppo grande o file spenti: non parte.
        assert_eq!(Outgoing::new(c.clone(), &Settings { max_mb: 0, ..Default::default() }).err(), Some(BLOCK as u64 + 10 + 4 + 1));
        assert!(Outgoing::new(Content { formats: vec![], ..c }, &Settings { files: false, ..Default::default() }).unwrap().is_none());
    }

    #[test]
    fn formats_text_first_and_no_escape() {
        let c = Content { formats: vec![(HTML.into(), b"<b>x</b>".to_vec()), (PNG.into(), vec![1]), (TEXT.into(), b"x".to_vec())], files: vec![] };
        let o = Outgoing::new(c, &Settings { images: false, ..Default::default() }).unwrap().unwrap();
        assert_eq!(o.manifest.formats.iter().map(|f| f.m.as_str()).collect::<Vec<_>>(), [TEXT, HTML]);
        let d = tempfile::tempdir().unwrap();
        for p in ["../x", "/etc/passwd", "a/../../b", "C:\\x", "a\\b", "", "a//b", "CON"] {
            let m = Manifest { id: "00".repeat(16), files: vec![Entry { p: p.into(), n: 1, d: false }], ..Default::default() };
            assert!(Incoming::new(m, d.path(), 1, 100).is_none(), "{p}");
        }
        let m = |n| Manifest { id: "00".repeat(16), formats: vec![Format { m: TEXT.into(), n }], ..Default::default() };
        assert!(Incoming::new(m(MAX_MEMORY + 1), d.path(), 1, 0).is_none());
        let mut i = Incoming::new(m(3), d.path(), 1, 0).unwrap();
        assert!(i.push(b"abcd").is_err(), "dati in più");
        let msg = Msg::Clip(m(3));
        assert!(matches!(decode(&encode(&msg)), Some(Packet::Msg(x)) if x == msg));
        assert!(matches!(decode(b"\x01{\"t\":\"del_futuro\"}"), Some(Packet::Msg(Msg::Other))));
    }

    #[test]
    fn html_and_images_for_windows() {
        let cf = to_cf_html("<p>è <b>qui</b></p>".as_bytes());
        let t = String::from_utf8(cf.clone()).unwrap();
        let n = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)).unwrap().parse::<usize>().unwrap();
        assert_eq!(&cf[n("StartFragment:")..n("EndFragment:")], "<p>è <b>qui</b></p>".as_bytes());
        assert_eq!(n("EndHTML:"), cf.len());
        let back = from_cf_html(&cf).unwrap();
        assert_eq!(to_cf_html(&back), cf, "andata e ritorno");
        assert!(String::from_utf8(to_cf_html(b"<html><body class=\"a\">ciao</body></html>")).unwrap().contains("<body class=\"a\"><!--StartFragment-->ciao<!--EndFragment--></body>"));
        assert!(from_cf_html(b"niente").is_none());

        // 3×2, righe dal basso, 24 bit con riempimento.
        let mut d = Vec::new();
        for v in [40u32, 3, 2] {
            d.extend(v.to_le_bytes());
        }
        d.extend([1, 0, 24, 0]);
        d.extend([0u8; 24]);
        let row = |a: u8| [a, 1, 2, a, 3, 4, a, 5, 6, 0, 0, 0];
        d.extend(row(10));
        d.extend(row(20));
        let p = dib_to_png(&d).unwrap();
        let q = png_to_dib(&p).unwrap();
        assert_eq!(&q[40..44], &[10, 1, 2, 255]);
        assert_eq!(&q[40 + 12..40 + 16], &[20, 1, 2, 255]);
        assert_eq!(dib_to_png(&q).map(|x| png_to_dib(&x).unwrap()), Some(q));
        assert!(dib_to_png(&d[..50]).is_none());
    }
}
