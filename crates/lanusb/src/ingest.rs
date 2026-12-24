//! **Importa foto** (dalla 0.4.4): le foto e i video di una scheda, di una
//! chiavetta o di un disco condiviso dal server si copiano su questo PC in
//! cartelle per giorno di scatto, senza doppioni, con un clic oppure da sole
//! appena la scheda viene inserita.
//!
//! * Quello già importato si riconosce (nome, misura e data) e si salta,
//!   anche se nel frattempo è stato spostato o rinominato qui.
//! * Un file compare con il suo nome solo quando c'è tutto e la misura è
//!   quella giusta; se la rete cade riprende da dov'era.
//! * Sulla scheda non si scrive e non si cancella mai niente.

use crate::client::ApiClient;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Ogni quanto si guarda se c'è una scheda nuova.
const TICK: Duration = Duration::from_secs(6);
const MAX_FILES: usize = 100_000;
const MAX_DEPTH: usize = 12;
/// Importati ricordati per ogni PC.
const MAX_KNOWN: usize = 400_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Import {
    pub server: String,
    /// Chiave del dispositivo sul server.
    pub key: String,
    pub name: String,
    pub folder: PathBuf,
    /// Cartelle `2026-12-24`.
    pub by_day: bool,
    /// Tutti i file, non solo foto e video.
    pub all: bool,
    /// Alla fine la scheda si può togliere subito.
    pub eject: bool,
    /// Parte da sola quando si inserisce la scheda.
    pub auto: bool,
}

impl Default for Import {
    fn default() -> Self {
        Self { server: String::new(), key: String::new(), name: String::new(), folder: default_folder(), by_day: true, all: false, eject: false, auto: false }
    }
}

/// `Immagini/LanUSB`.
pub fn default_folder() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(crate::gui::user_dir);
    let named = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("XDG_PICTURES_DIR=\"$HOME/").map(|v| v.trim_end_matches('"').to_string())));
    let there = ["Pictures", "Immagini"].iter().map(|n| home.join(n)).find(|p| p.is_dir());
    named.map(|n| home.join(n)).or(there).unwrap_or_else(|| home.join("Pictures")).join("LanUSB")
}

fn file(name: &str) -> PathBuf {
    crate::gui::user_dir().join(name)
}

pub fn load() -> Vec<Import> {
    std::fs::read(file("importa.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(i: Import) -> Result<(), String> {
    if !i.folder.is_absolute() || i.folder.parent().is_none() {
        return Err(tr!("scrivi il percorso completo di una cartella", "enter the full path of a folder").into());
    }
    let mut v = load();
    v.retain(|x| !(x.key == i.key && x.server == i.server));
    v.push(i);
    let p = file("importa.json");
    let _ = p.parent().map(std::fs::create_dir_all);
    lanusb_core::fsutil::write_atomic(&p, &serde_json::to_vec_pretty(&v).unwrap_or_default()).map_err(|e| e.to_string())
}

/// Com'è messa l'importazione in corso, o com'è finita l'ultima.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub key: String,
    pub name: String,
    pub running: bool,
    /// Si stanno leggendo le cartelle della scheda.
    pub looking: bool,
    pub files: usize,
    pub done: usize,
    /// Già importati in passato.
    pub skipped: usize,
    pub failed: usize,
    pub bytes: u64,
    pub total: u64,
    /// Byte al secondo.
    pub speed: u64,
    pub current: String,
    pub folder: PathBuf,
    pub error: String,
    pub ejected: bool,
    pub at: u64,
}

pub fn status() -> Status {
    let mut s: Status = std::fs::read(file("importa-stato.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Chi importava è stato chiuso a metà.
    if s.running && !crate::single::running("importa") {
        s.running = false;
        s.error = tr!("interrotta: ripeti l'importazione, riprende da dove era", "interrupted: import again, it goes on from where it was").into();
    }
    s
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Estensione che si importa.
pub fn wanted(name: &str) -> bool {
    let e = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    const EXT: &[&str] = &[
        "jpg", "jpeg", "jpe", "heic", "heif", "hif", "avif", "png", "tif", "tiff", "webp", "gif", "bmp", "psd", // foto
        "cr2", "cr3", "crw", "nef", "nrw", "arw", "srf", "sr2", "raf", "orf", "rw2", "pef", "dng", "srw", "3fr", "iiq", "x3f", "gpr", "raw", "rwl", // negativi digitali
        "mp4", "mov", "m4v", "avi", "mts", "m2ts", "mxf", "mpg", "mpeg", "mkv", "insv", "insp", "lrv", // video
        "wav", "xmp", // note vocali e sviluppi
    ];
    EXT.contains(&e.as_str())
}

/// Cartelle di servizio di sistemi e fotocamere.
fn service_dir(name: &str) -> bool {
    name.starts_with('.') || ["system volume information", "$recycle.bin", "thmbnl", "found.000", "lost+found"].contains(&name.to_ascii_lowercase().as_str())
}

use crate::logfile::local_day as day;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub vol: usize,
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

impl Found {
    fn id(&self) -> String {
        format!("{}|{}|{}", self.name.to_lowercase(), self.size, self.modified)
    }
}

/// Da dove si copia: il server vero, o uno finto nelle prove.
pub trait Source: Send + Sync {
    fn volumes(&self) -> impl std::future::Future<Output = anyhow::Result<Vec<crate::storage::Volume>>> + Send;
    fn list(&self, vol: usize, path: &str) -> impl std::future::Future<Output = anyhow::Result<Vec<crate::storage::Entry>>> + Send;
    fn get(&self, f: &Found, dest: &Path, progress: &(dyn Fn(u64) + Send + Sync)) -> impl std::future::Future<Output = anyhow::Result<u64>> + Send;
    fn eject(&self) -> impl std::future::Future<Output = anyhow::Result<()>> + Send;
}

pub struct Remote {
    pub api: ApiClient,
    pub key: String,
    pub client: String,
}

impl Source for Remote {
    async fn volumes(&self) -> anyhow::Result<Vec<crate::storage::Volume>> {
        Ok(self.api.storage(&self.key, &self.client).await?.volumes)
    }
    async fn list(&self, vol: usize, path: &str) -> anyhow::Result<Vec<crate::storage::Entry>> {
        Ok(self.api.files(&self.key, &self.client, vol, path).await?.entries)
    }
    async fn get(&self, f: &Found, dest: &Path, progress: &(dyn Fn(u64) + Send + Sync)) -> anyhow::Result<u64> {
        self.api.file_get_with(&self.key, &self.client, f.vol, &f.path, dest, &|have, _, _| progress(have)).await
    }
    async fn eject(&self) -> anyhow::Result<()> {
        self.api.eject(&self.key, &self.client).await
    }
}

/// Tutti i file da importare, dal più vecchio.
async fn look(src: &impl Source, all: bool, stop: &AtomicBool) -> anyhow::Result<Vec<Found>> {
    let mut out = Vec::new();
    let vols = src.volumes().await?;
    anyhow::ensure!(!vols.is_empty(), tr!("nessuna scheda inserita, o formato non leggibile dal server", "no card inserted, or format not readable by the server"));
    for vol in 0..vols.len() {
        let mut dirs = vec![(String::new(), 0)];
        while let Some((dir, depth)) = dirs.pop() {
            anyhow::ensure!(!stop.load(Ordering::Relaxed), tr!("fermata", "stopped"));
            let entries = match src.list(vol, &dir).await {
                Ok(e) => e,
                // Una cartella rovinata non ferma le altre.
                Err(e) if !dir.is_empty() => {
                    tracing::warn!("importazione: cartella «{dir}» non leggibile: {e:#}");
                    continue;
                }
                Err(e) => return Err(e),
            };
            for e in entries {
                let path = if dir.is_empty() { e.name.clone() } else { format!("{dir}/{}", e.name) };
                if e.dir {
                    if depth < MAX_DEPTH && !service_dir(&e.name) {
                        dirs.push((path, depth + 1));
                    }
                } else if e.size > 0 && !e.name.starts_with('.') && (all || wanted(&e.name)) && out.len() < MAX_FILES {
                    out.push(Found { vol, path, name: e.name, size: e.size, modified: e.modified });
                }
            }
        }
    }
    out.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    Ok(out)
}

/// Importati in passato, un nome per riga.
struct Known {
    path: PathBuf,
    set: HashSet<String>,
}

impl Known {
    fn open(path: PathBuf) -> Self {
        let set: HashSet<String> = std::fs::read_to_string(&path).unwrap_or_default().lines().map(str::to_string).collect();
        if set.len() > MAX_KNOWN {
            // Troppi: si riparte (i doppioni li ferma anche la cartella).
            let _ = std::fs::remove_file(&path);
            return Self { path, set: HashSet::new() };
        }
        Self { path, set }
    }

    fn add(&mut self, id: String) {
        use std::io::Write;
        let _ = self.path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(&self.path).and_then(|mut f| writeln!(f, "{id}"));
        self.set.insert(id);
    }
}

/// Dove mettere `name`: `Err` se c'è già lo stesso file.
fn place(dir: &Path, f: &Found) -> Result<PathBuf, ()> {
    let name = crate::exchange::fix_file_name(&f.name);
    let p = Path::new(&name);
    let stem = p.file_stem().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    for n in 1.. {
        let to = if n == 1 { dir.join(&name) } else { dir.join(format!("{stem} ({n}){ext}")) };
        match std::fs::metadata(&to) {
            Err(_) => return Ok(to),
            Ok(m) => {
                // Le schede FAT arrotondano a due secondi e non sanno il fuso.
                let t = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                if m.len() == f.size && t.abs_diff(f.modified) <= 2 {
                    return Err(());
                }
            }
        }
    }
    unreachable!()
}

/// Copia tutto quello che manca. `tell` riceve l'avanzamento.
async fn import(src: &impl Source, o: &Import, known: &mut Known, stop: &AtomicBool, tell: &(impl Fn(&Status) + Sync)) -> Status {
    let mut st = Status { key: o.key.clone(), name: o.name.clone(), running: true, looking: true, folder: o.folder.clone(), at: now(), ..Default::default() };
    tell(&st);
    let end = |mut st: Status, e: String| {
        st.running = false;
        st.looking = false;
        st.current.clear();
        st.error = e;
        st.at = now();
        tell(&st);
        st
    };
    let mut list = match look(src, o.all, stop).await {
        Ok(l) => l,
        Err(e) => return end(st, format!("{e:#}")),
    };
    let found = list.len();
    list.retain(|f| !known.set.contains(&f.id()));
    st.looking = false;
    st.skipped = found - list.len();
    st.files = list.len();
    st.total = list.iter().map(|f| f.size).sum();
    if let Err(e) = std::fs::create_dir_all(&o.folder) {
        return end(st, format!("{}: {e}", o.folder.display()));
    }
    if crate::storage::space(&o.folder).is_some_and(|(_, free)| free < st.total + (500 << 20)) {
        let need = crate::format::size(st.total);
        return end(st, tr!(format!("spazio insufficiente su questo PC: servono {need}"), format!("not enough space on this PC: {need} needed")));
    }
    let begun = Instant::now();
    let last = Mutex::new(Instant::now());
    let mut row = 0;
    for f in &list {
        if stop.load(Ordering::Relaxed) {
            return end(st, tr!("fermata", "stopped").into());
        }
        let dir = if o.by_day { o.folder.join(day(f.modified)) } else { o.folder.clone() };
        st.current = f.name.clone();
        let Ok(to) = place(&dir, f) else {
            // C'è già (importata a mano, o elenco azzerato).
            known.add(f.id());
            st.skipped += 1;
            st.files -= 1;
            st.total -= f.size;
            continue;
        };
        let base = st.bytes;
        let shown = st.clone();
        let progress = |have: u64| {
            let mut l = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if l.elapsed() > Duration::from_millis(400) {
                *l = Instant::now();
                let bytes = base + have.min(f.size);
                tell(&Status { bytes, speed: (bytes as f64 / begun.elapsed().as_secs_f64().max(0.2)) as u64, ..shown.clone() });
            }
        };
        let r = async {
            std::fs::create_dir_all(&dir)?;
            let n = src.get(f, &to, &progress).await?;
            if n != f.size {
                let _ = std::fs::remove_file(&to);
                anyhow::bail!("{}", tr!(format!("arrivati {n} byte su {}", f.size), format!("{n} bytes arrived out of {}", f.size)));
            }
            // La data dello scatto, come sulla scheda.
            let _ = std::fs::File::options().write(true).open(&to).and_then(|h| h.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(f.modified)));
            anyhow::Ok(())
        };
        match r.await {
            Ok(()) => {
                known.add(f.id());
                st.done += 1;
                st.bytes = base + f.size;
                row = 0;
            }
            Err(e) => {
                tracing::warn!("importazione da {}: {} non copiato: {e:#}", o.name, f.name);
                st.failed += 1;
                row += 1;
                // Scheda tolta o server spento: inutile provarle tutte.
                if row >= 3 {
                    return end(st, format!("{e:#}"));
                }
            }
        }
        st.speed = (st.bytes as f64 / begun.elapsed().as_secs_f64().max(0.2)) as u64;
        if last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).elapsed() > Duration::from_millis(400) {
            *last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Instant::now();
            tell(&st);
        }
    }
    if o.eject && st.failed == 0 {
        match src.eject().await {
            Ok(()) => st.ejected = true,
            Err(e) => tracing::warn!("importazione da {}: rimozione sicura non riuscita: {e:#}", o.name),
        }
    }
    end(st, String::new())
}

/// Ferma l'importazione in corso (in qualunque processo sia).
pub fn stop() {
    let _ = std::fs::write(file("importa-ferma"), b"");
}

/// Importa adesso. `None`: ce n'è già una in corso su questo PC.
pub async fn run_now(api: ApiClient, client: &str, o: &Import, tell: impl Fn(&Status) + Sync) -> Option<Status> {
    let _one = crate::single::acquire("importa")?;
    let _ = std::fs::remove_file(file("importa-ferma"));
    let stop = Arc::new(AtomicBool::new(false));
    let s2 = stop.clone();
    let watch = tokio::spawn(async move {
        while !file("importa-ferma").exists() {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        let _ = std::fs::remove_file(file("importa-ferma"));
        s2.store(true, Ordering::Relaxed);
    });
    let src = Remote { api, key: o.key.clone(), client: client.into() };
    let mut known = Known::open(file("importati.txt"));
    let st = import(&src, o, &mut known, &stop, &|s| {
        let _ = std::fs::write(file("importa-stato.json"), serde_json::to_vec(s).unwrap_or_default());
        tell(s);
    })
    .await;
    watch.abort();
    if st.error.is_empty() {
        tracing::info!("importazione da {}: {} file ({}), {} già importati, {} non riusciti", o.name, st.done, crate::format::size(st.bytes), st.skipped, st.failed);
    } else {
        tracing::warn!("importazione da {}: {}", o.name, st.error);
    }
    Some(st)
}

/// Frase per la notifica e la riga di comando.
pub fn summary(s: &Status) -> String {
    let mut v = vec![if s.done == 1 { tr!("1 file importato", "1 file imported").to_string() } else { tr!(format!("{} file importati", s.done), format!("{} files imported", s.done)) } + &if s.bytes > 0 { format!(" ({})", crate::format::size(s.bytes)) } else { String::new() }];
    if s.skipped > 0 {
        v.push(tr!(format!("{} già importati prima", s.skipped), format!("{} already imported before", s.skipped)));
    }
    if s.failed > 0 {
        v.push(tr!(format!("{} non riusciti", s.failed), format!("{} failed", s.failed)));
    }
    if s.ejected {
        v.push(tr!("puoi togliere la scheda", "you can remove the card").into());
    }
    v.join(" · ")
}

fn notify(s: &Status) {
    use crate::notify::{show, url, Note, NoteAction};
    let id = format!("imp-{}", s.at);
    crate::post::remember(crate::post::Received { id: id.clone(), from: s.name.clone(), at: s.at, text: String::new(), path: Some(s.folder.clone()), size: s.bytes });
    let title = if s.error.is_empty() { tr!(format!("Foto importate da {}", s.name), format!("Photos imported from {}", s.name)) } else { tr!(format!("Importazione da {} non finita", s.name), format!("Import from {} not finished", s.name)) };
    let body = if s.error.is_empty() { summary(s) } else { format!("{} · {}", s.error, summary(s)) };
    show(Note { title, body, actions: vec![NoteAction { label: tr!("Apri la cartella", "Open the folder").into(), url: url("received", &[("id", &id), ("do", "folder")]) }] });
}

/// Agente: importa da solo quando compare una scheda nuova.
pub async fn run(client: String) {
    // Schede già viste: cosa c'è dentro, in due parole.
    let mut seen: HashMap<(String, String), String> = HashMap::new();
    let mut tries: HashMap<(String, String), u8> = HashMap::new();
    loop {
        let list: Vec<Import> = load().into_iter().filter(|i| i.auto).collect();
        seen.retain(|k, _| list.iter().any(|i| (&i.server, &i.key) == (&k.0, &k.1)));
        for i in &list {
            let id = (i.server.clone(), i.key.clone());
            let Ok(api) = crate::net::Connector::system().connect(Some(&i.server)).await else { continue };
            let vols = api.storage(&i.key, &client).await.map(|s| s.volumes).unwrap_or_default();
            let vols: Vec<_> = vols.into_iter().filter(|v| v.total > 0).collect();
            if vols.is_empty() {
                seen.remove(&id);
                continue;
            }
            let what = vols.iter().map(|v| format!("{}|{}|{}|{}", v.label, v.fs, v.total, v.free)).collect::<Vec<_>>().join("\n");
            if seen.get(&id) == Some(&what) {
                continue;
            }
            // Appena inserita: si aspetta il giro dopo se c'è altro in corso.
            let Some(st) = run_now(api, &client, i, |_| {}).await else { continue };
            // Rete o server caduti a metà: si riprende, ma non all'infinito.
            let n = tries.entry(id.clone()).or_default();
            *n += 1;
            if !st.error.is_empty() && *n < 4 {
                continue;
            }
            *n = 0;
            seen.insert(id, what);
            if st.done > 0 || st.failed > 0 || !st.error.is_empty() {
                notify(&st);
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Entry, Volume};

    struct Card {
        root: PathBuf,
        broken: Vec<&'static str>,
        ejected: AtomicBool,
    }

    impl Source for Card {
        async fn volumes(&self) -> anyhow::Result<Vec<Volume>> {
            Ok(vec![Volume { mount: self.root.clone(), label: "EOS".into(), fs: "exFAT".into(), total: 1, free: 0 }])
        }
        async fn list(&self, _: usize, path: &str) -> anyhow::Result<Vec<Entry>> {
            Ok(crate::storage::list(&self.root.join(path))?)
        }
        async fn get(&self, f: &Found, dest: &Path, progress: &(dyn Fn(u64) + Send + Sync)) -> anyhow::Result<u64> {
            let b = std::fs::read(self.root.join(&f.path))?;
            let n = if self.broken.contains(&f.name.as_str()) { b.len() / 2 } else { b.len() };
            progress(n as u64);
            std::fs::write(dest, &b[..n])?;
            Ok(n as u64)
        }
        async fn eject(&self) -> anyhow::Result<()> {
            self.ejected.store(true, Ordering::Relaxed);
            Ok(())
        }
    }

    fn put(root: &Path, rel: &str, data: &[u8], at: u64) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, data).unwrap();
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    }

    #[tokio::test]
    async fn copies_once_by_day_and_never_a_half_file() {
        let d = tempfile::tempdir().unwrap();
        let (root, out) = (d.path().join("scheda"), d.path().join("foto"));
        // Mezzogiorno: lo stesso giorno in ogni fuso ragionevole.
        let (a, b) = (1_766_577_600, 1_766_664_000);
        put(&root, "DCIM/100EOS/IMG_1.JPG", b"uno", a);
        put(&root, "DCIM/101EOS/IMG_1.JPG", b"altro", a);
        put(&root, "DCIM/100EOS/IMG_2.CR3", b"grezzo", b);
        put(&root, "DCIM/100EOS/ROTTA.JPG", b"si interrompe", b);
        put(&root, "MISC/nota.txt", b"no", a);
        put(&root, ".Trashes/x.jpg", b"no", a);
        let mut card = Card { root: root.clone(), broken: vec!["ROTTA.JPG"], ejected: AtomicBool::new(false) };
        let o = Import { folder: out.clone(), eject: true, name: "SD".into(), ..Default::default() };
        let mut known = Known::open(d.path().join("importati.txt"));
        let go = AtomicBool::new(false);
        let s = import(&card, &o, &mut known, &go, &|_| {}).await;
        assert_eq!((s.done, s.failed, s.skipped, s.running, s.error.as_str()), (3, 1, 0, false, ""));
        assert!(!s.ejected && !card.ejected.load(Ordering::Relaxed), "con un file mancante la scheda resta");
        let days: Vec<String> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(days.len(), 2, "{days:?}");
        let first = out.join(day(a));
        assert_eq!(std::fs::read(first.join("IMG_1.JPG")).unwrap(), b"uno");
        assert_eq!(std::fs::read(first.join("IMG_1 (2).JPG")).unwrap(), b"altro");
        assert!(!out.join(day(b)).join("ROTTA.JPG").exists(), "mai un file a metà");

        // La seconda volta solo quella che mancava, anche se le altre sono state spostate.
        std::fs::remove_dir_all(&first).unwrap();
        card.broken.clear();
        let mut known = Known::open(d.path().join("importati.txt"));
        let s = import(&card, &o, &mut known, &go, &|_| {}).await;
        assert_eq!((s.done, s.skipped, s.failed, s.ejected), (1, 3, 0, true));
        // Elenco perso: i file che ci sono già non si duplicano.
        let mut known = Known::open(d.path().join("altro.txt"));
        let s = import(&card, &o, &mut known, &go, &|_| {}).await;
        assert_eq!((s.done, s.skipped), (2, 2), "tornano solo quelle tolte");
        // Fermata.
        go.store(true, Ordering::Relaxed);
        assert!(!import(&card, &o, &mut known, &go, &|_| {}).await.error.is_empty());
    }

    #[test]
    fn what_is_wanted() {
        assert!(wanted("A.CR3") && wanted("clip.MP4") && wanted("x.JPG"));
        assert!(!wanted("nota.txt") && !wanted("jpg") && !wanted("INDEX.BDM"));
        assert!(service_dir("System Volume Information") && !service_dir("DCIM"));
        assert_eq!(day(1_766_577_600), "2025-12-24");
        assert!(summary(&Status { done: 1, bytes: 5, ejected: true, ..Default::default() }).contains(" · "));
    }
}
