//! **Copia di sicurezza** (dalla 0.4.4): una cartella di questo PC sempre
//! copiata su un disco USB condiviso dal server. La tiene aggiornata
//! l'agente, un file alla volta, solo quando qualcosa cambia.
//!
//! * Quando un file cambia, quello di prima si sposta in `_Versioni` con la
//!   data e resta lì per i giorni scelti: un documento rovinato si recupera.
//! * Un file cancellato dal PC resta nella copia: la copia non cancella mai
//!   niente, a parte le versioni scadute.
//! * Se al posto del disco giusto ce n'è un altro non si scrive nulla.

use crate::client::ApiClient;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

const TICK: Duration = Duration::from_secs(20);
/// Un file toccato adesso si copia al giro dopo: chi lo scrive ha finito.
const SETTLE: u64 = 5;
const MAX_FILES: usize = 300_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Backup {
    pub id: String,
    pub server: String,
    pub key: String,
    /// Nome del disco, per la notifica.
    pub name: String,
    pub vol: usize,
    /// Etichetta e misura del volume: si riconosce se è un altro disco.
    pub disk: String,
    pub folder: PathBuf,
    /// Cartella sul disco.
    pub dest: String,
    /// Minuti tra un controllo e l'altro.
    pub every: u32,
    /// Giorni in cui restano le versioni di prima (0 = non si tengono).
    pub keep: u32,
}

impl Default for Backup {
    fn default() -> Self {
        Self { id: String::new(), server: String::new(), key: String::new(), name: String::new(), vol: 0, disk: String::new(), folder: PathBuf::new(), dest: String::new(), every: 5, keep: 30 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Status {
    pub running: bool,
    /// Ultima copia completa, secondi dal 1970.
    pub ok_at: u64,
    pub at: u64,
    pub files: usize,
    pub done: usize,
    pub bytes: u64,
    pub total: u64,
    /// File che un programma teneva aperti: si riprova al prossimo giro.
    pub busy: usize,
    pub current: String,
    pub error: String,
}

fn dir() -> PathBuf {
    crate::gui::user_dir().join("copie")
}

pub fn load() -> Vec<Backup> {
    std::fs::read(dir().join("copie.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn store(v: &[Backup]) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir());
    lanusb_core::fsutil::write_atomic(&dir().join("copie.json"), &serde_json::to_vec_pretty(v).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn status(id: &str) -> Status {
    let mut s: Status = std::fs::read(dir().join(format!("{id}.stato"))).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if s.running && !crate::single::running("copia") {
        s.running = false;
    }
    s
}

fn clean(name: &str) -> String {
    let c: String = name.chars().map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' }).collect();
    c.trim().trim_matches('.').to_string()
}

/// Aggiunge una copia, o ne cambia le impostazioni se `id` c'è già.
pub fn save(mut b: Backup, pc: &str) -> Result<Backup, String> {
    let mut v = load();
    if let Some(old) = v.iter_mut().find(|x| x.id == b.id && !b.id.is_empty()) {
        (old.every, old.keep) = (b.every.clamp(1, 7 * 24 * 60), b.keep.min(3650));
        let b = old.clone();
        store(&v)?;
        return Ok(b);
    }
    if !b.folder.is_absolute() || b.folder.parent().is_none() {
        return Err(tr!("scrivi il percorso completo di una cartella", "enter the full path of a folder").into());
    }
    if !b.folder.is_dir() {
        return Err(tr!(format!("la cartella {} non esiste su questo PC", b.folder.display()), format!("the folder {} does not exist on this PC", b.folder.display())));
    }
    if v.iter().any(|x| x.key == b.key && x.server == b.server && x.folder == b.folder) {
        return Err(tr!("questa cartella si copia già su questo disco", "this folder is already backed up to this disk").into());
    }
    let last = b.folder.file_name().map(|n| clean(&n.to_string_lossy())).unwrap_or_default();
    let base = format!("{}/{}/{last}", tr!("Copie di sicurezza", "Backups"), clean(pc));
    b.dest = (1..).map(|n| if n == 1 { base.clone() } else { format!("{base} ({n})") }).find(|d| !v.iter().any(|x| x.dest == *d && x.key == b.key)).unwrap_or(base);
    b.id = uuid::Uuid::new_v4().simple().to_string();
    (b.every, b.keep) = (b.every.clamp(1, 7 * 24 * 60), b.keep.min(3650));
    v.push(b.clone());
    store(&v)?;
    Ok(b)
}

/// Smette di copiare. Quello che è sul disco resta lì.
pub fn remove(id: &str) -> Result<(), String> {
    let mut v = load();
    v.retain(|x| x.id != id);
    if !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit()) {
        for e in ["stato", "txt", "meta"] {
            let _ = std::fs::remove_file(dir().join(format!("{id}.{e}")));
        }
    }
    store(&v)
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Roba di sistema e file temporanei: non si copiano.
fn skip(name: &str) -> bool {
    let l = name.to_lowercase();
    l.starts_with("~$") || l.starts_with(".~lock") || l.ends_with(".lanusb-part") || l.ends_with(".tmp") || l.ends_with(".crdownload") || l.ends_with(".part") || ["thumbs.db", "desktop.ini", ".ds_store", "$recycle.bin", "system volume information"].contains(&l.as_str())
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Mark {
    size: u64,
    modified: u64,
}

/// File della cartella, con percorso relativo (`/`). I collegamenti non si
/// seguono. `false`: qualche cartella non si è potuta leggere.
fn scan(root: &Path) -> std::io::Result<(Vec<(String, Mark)>, bool)> {
    let (mut out, mut whole) = (Vec::new(), true);
    let mut todo = vec![String::new()];
    while let Some(rel) = todo.pop() {
        let entries = match std::fs::read_dir(root.join(&rel)) {
            Ok(e) => e,
            Err(e) if rel.is_empty() => return Err(e),
            Err(_) => {
                whole = false;
                continue;
            }
        };
        for e in entries.flatten() {
            // Nomi che non si possono scrivere altrove (raro): si saltano.
            let Ok(name) = e.file_name().into_string() else { continue };
            let Ok(t) = e.file_type() else { continue };
            if skip(&name) || t.is_symlink() || name.contains([':', '\\']) {
                continue;
            }
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            if t.is_dir() {
                todo.push(path);
            } else if let Ok(m) = e.metadata() {
                if out.len() < MAX_FILES {
                    let modified = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                    out.push((path, Mark { size: m.len(), modified }));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok((out, whole))
}

/// Il disco dall'altra parte: il server vero, o una cartella nelle prove.
pub trait Disk: Send + Sync {
    fn list(&self, path: &str) -> impl std::future::Future<Output = anyhow::Result<Vec<crate::storage::Entry>>> + Send;
    fn put(&self, path: &str, src: &Path, progress: &(dyn Fn(u64) + Send + Sync)) -> impl std::future::Future<Output = anyhow::Result<u64>> + Send;
    fn mkdir(&self, path: &str) -> impl std::future::Future<Output = anyhow::Result<()>> + Send;
    fn rename(&self, from: &str, to: &str) -> impl std::future::Future<Output = anyhow::Result<()>> + Send;
    fn delete(&self, path: &str) -> impl std::future::Future<Output = anyhow::Result<()>> + Send;
}

pub struct Remote {
    api: ApiClient,
    key: String,
    client: String,
    vol: usize,
    /// Cosa si stava mandando: si riprende a metà solo lo stesso file.
    pending: PathBuf,
}

impl Disk for Remote {
    async fn list(&self, path: &str) -> anyhow::Result<Vec<crate::storage::Entry>> {
        Ok(self.api.files(&self.key, &self.client, self.vol, path).await?.entries)
    }
    async fn put(&self, path: &str, src: &Path, progress: &(dyn Fn(u64) + Send + Sync)) -> anyhow::Result<u64> {
        let m = std::fs::metadata(src)?;
        let what = format!("{path}|{}|{:?}", m.len(), m.modified().ok());
        if std::fs::read_to_string(&self.pending).ok().as_deref() != Some(&what) {
            let _ = self.delete(&format!("{path}.lanusb-part")).await;
            let _ = std::fs::write(&self.pending, &what);
        }
        let n = self.api.file_put_with(&self.key, &self.client, self.vol, path, src, &|have, _, _| progress(have)).await?.size;
        let _ = std::fs::remove_file(&self.pending);
        Ok(n)
    }
    async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
        self.api.mkdir(&self.key, &self.client, self.vol, path).await
    }
    async fn rename(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.api.rename(&self.key, &self.client, self.vol, from, to).await
    }
    async fn delete(&self, path: &str) -> anyhow::Result<()> {
        self.api.file_delete(&self.key, &self.client, self.vol, path, true).await
    }
}

fn versions() -> &'static str {
    tr!("_Versioni", "_Versions")
}

/// Un giro: copia quello che manca o è cambiato.
struct Round<'a, D> {
    disk: &'a D,
    b: &'a Backup,
    /// Cartelle già viste sul disco, con dentro cosa c'è.
    seen: HashMap<String, HashMap<String, crate::storage::Entry>>,
    /// Cartella delle versioni di questo giro.
    stamp: String,
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl<D: Disk> Round<'_, D> {
    /// La cartella c'è (o si crea, un livello per volta). Restituisce cosa contiene.
    async fn folder(&mut self, path: &str) -> anyhow::Result<&mut HashMap<String, crate::storage::Entry>> {
        if !self.seen.contains_key(path) {
            let mut at = String::new();
            // Dal primo livello già visto in giù.
            for part in std::iter::once("").chain(path.split('/').filter(|p| !p.is_empty())) {
                let up = at.clone();
                if !part.is_empty() {
                    at = if at.is_empty() { part.into() } else { format!("{at}/{part}") };
                }
                if self.seen.contains_key(&at) {
                    continue;
                }
                let there = part.is_empty() || self.seen.get(&up).is_some_and(|m| m.get(&part.to_lowercase()).is_some_and(|e| e.dir));
                if !there {
                    self.disk.mkdir(&at).await?;
                    if let Some(m) = self.seen.get_mut(&up) {
                        m.insert(part.to_lowercase(), crate::storage::Entry { name: part.into(), dir: true, size: 0, modified: 0 });
                    }
                    self.seen.insert(at.clone(), HashMap::new());
                    continue;
                }
                let list = self.disk.list(&at).await?;
                self.seen.insert(at.clone(), list.into_iter().map(|e| (e.name.to_lowercase(), e)).collect());
            }
        }
        self.seen.get_mut(path).ok_or_else(|| anyhow::anyhow!("{path}"))
    }

    /// Copia `rel`; quello che c'era già finisce tra le versioni.
    async fn copy(&mut self, rel: &str, m: Mark, progress: &(dyn Fn(u64) + Send + Sync)) -> anyhow::Result<()> {
        let (up, name) = split(rel);
        let to = if up.is_empty() { self.b.dest.clone() } else { format!("{}/{up}", self.b.dest) };
        let old = self.folder(&to).await?.get(&name.to_lowercase()).cloned();
        if let Some(o) = &old {
            if !o.dir && o.size == m.size && o.modified.abs_diff(m.modified) <= 2 {
                return Ok(()); // c'è già uguale (elenco perso, o copia fatta a mano)
            }
        }
        let src = self.b.folder.join(rel);
        // Aperto da un programma che non lo cede: meglio saperlo prima di
        // spostare la copia buona.
        drop(std::fs::File::open(&src)?);
        let full = format!("{to}/{name}");
        // Il nuovo arriva tutto con un altro nome, poi si scambiano: sul
        // disco c'è sempre una copia intera, anche se la rete cade a metà.
        let versioned = old.is_some() && self.b.keep > 0;
        let landing = if versioned { format!("{full}.lanusb-nuovo") } else { full.clone() };
        let n = self.disk.put(&landing, &src, progress).await?;
        // Cambiato mentre si copiava: si rifà al prossimo giro.
        let same = std::fs::metadata(&src).ok().is_some_and(|x| x.len() == m.size && n == m.size && x.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs()) == m.modified);
        if !same {
            if versioned {
                self.disk.delete(&landing).await?;
            }
            return Err(std::io::Error::other(tr!("è cambiato durante la copia", "it changed while being copied")).into());
        }
        if versioned {
            let v = format!("{}/{}/{}{}{up}", self.b.dest, versions(), self.stamp, if up.is_empty() { "" } else { "/" });
            self.folder(&v).await?;
            self.disk.rename(&full, &format!("{v}/{name}")).await?;
            self.disk.rename(&landing, &full).await?;
        }
        self.folder(&to).await?.insert(name.to_lowercase(), crate::storage::Entry { name: name.into(), dir: false, size: n, modified: m.modified });
        Ok(())
    }

    /// Toglie le versioni più vecchie di `keep` giorni.
    async fn expire(&mut self, today: &str) -> anyhow::Result<()> {
        let at = format!("{}/{}", self.b.dest, versions());
        let Ok(list) = self.disk.list(&at).await else { return Ok(()) };
        for e in list {
            // Solo cartelle con il nome che diamo noi: «2026-12-24 0312».
            let ours = e.dir && e.name.len() == 15 && e.name.bytes().enumerate().all(|(i, c)| if matches!(i, 4 | 7) { c == b'-' } else if i == 10 { c == b' ' } else { c.is_ascii_digit() });
            if ours && &e.name[..10] < today {
                tracing::info!("copia di sicurezza di {}: versioni del {} scadute", self.b.folder.display(), &e.name[..10]);
                self.disk.delete(&format!("{at}/{}", e.name)).await?;
            }
        }
        Ok(())
    }
}

fn index_load(p: &Path) -> HashMap<String, Mark> {
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut i = l.splitn(3, '|');
            let (size, modified) = (i.next()?.parse().ok()?, i.next()?.parse().ok()?);
            Some((i.next()?.to_string(), Mark { size, modified }))
        })
        .collect()
}

fn index_add(p: &Path, rel: &str, m: Mark) {
    use std::io::Write;
    // In coda: l'ultima riga di un file è quella che vale.
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(p).and_then(|mut f| writeln!(f, "{}|{}|{rel}", m.size, m.modified));
}

async fn round(disk: &impl Disk, b: &Backup, index: &Path, stamp: &str, oldest: &str, tell: &(impl Fn(&Status) + Sync)) -> Status {
    let mut st = Status { running: true, at: now(), ..Default::default() };
    let end = |mut st: Status, e: String| {
        st.running = false;
        st.current.clear();
        st.at = now();
        if e.is_empty() {
            st.ok_at = st.at;
        }
        st.error = e;
        st
    };
    let folder = b.folder.clone();
    let (list, whole) = match tokio::task::spawn_blocking(move || scan(&folder)).await {
        Ok(Ok(l)) => l,
        Ok(Err(e)) => return end(st, format!("{}: {e}", b.folder.display())),
        Err(e) => return end(st, e.to_string()),
    };
    let mut known = index_load(index);
    st.files = list.len();
    let edge = now().saturating_sub(SETTLE);
    let todo: Vec<_> = list.iter().filter(|(p, m)| known.get(p) != Some(m)).collect();
    let (todo, fresh): (Vec<_>, Vec<_>) = todo.into_iter().partition(|(_, m)| m.modified <= edge || m.modified > now() + 60);
    st.busy = fresh.len();
    st.total = todo.iter().map(|(_, m)| m.size).sum();
    if !todo.is_empty() {
        tell(&st);
    }
    let mut r = Round { disk, b, seen: HashMap::new(), stamp: stamp.into() };
    let last = std::sync::Mutex::new(Instant::now());
    for (rel, m) in todo {
        st.current = rel.clone();
        let base = st.bytes;
        let shown = st.clone();
        let progress = |have: u64| {
            let mut l = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if l.elapsed() > Duration::from_millis(500) {
                *l = Instant::now();
                tell(&Status { bytes: base + have.min(m.size), ..shown.clone() });
            }
        };
        match r.copy(rel, *m, &progress).await {
            Ok(()) => {
                index_add(index, rel, *m);
                known.insert(rel.clone(), *m);
                st.done += 1;
            }
            // Un file occupato o sparito nel frattempo non ferma gli altri.
            Err(e) if e.downcast_ref::<std::io::Error>().is_some() => {
                st.busy += 1;
                tracing::warn!("copia di sicurezza: {rel} saltato per ora: {e}");
            }
            Err(e) => return end(st, format!("{rel}: {e:#}")),
        }
        st.bytes = base + m.size;
    }
    if st.done > 0 && whole {
        // Elenco riscritto senza doppioni né file che non ci sono più.
        let here: HashSet<&String> = list.iter().map(|(p, _)| p).collect();
        let text: String = known.iter().filter(|(p, _)| here.contains(p)).map(|(p, m)| format!("{}|{}|{p}\n", m.size, m.modified)).collect();
        let _ = lanusb_core::fsutil::write_atomic(index, text.as_bytes());
        if let Err(e) = r.expire(oldest).await {
            tracing::warn!("copia di sicurezza: versioni vecchie non tolte: {e:#}");
        }
    }
    end(st, String::new())
}

/// Volume come lo si riconosce la volta dopo.
pub fn disk_id(v: &crate::storage::Volume) -> String {
    format!("{}|{}|{}", v.label, v.fs, v.total)
}

/// Un giro adesso. `None`: ce n'è già una in corso su questo PC.
pub async fn run_now(b: &Backup, client: &str) -> Option<Status> {
    let _one = crate::single::acquire("copia")?;
    let before = status(&b.id);
    let file = dir().join(format!("{}.stato", b.id));
    let write = |s: &Status| {
        let _ = std::fs::write(&file, serde_json::to_vec(s).unwrap_or_default());
    };
    let work = async {
        let api = crate::net::Connector::system().connect(Some(&b.server)).await?;
        let info = api.storage(&b.key, client).await?;
        anyhow::ensure!(!info.read_only, tr!("il disco è in sola lettura", "the disk is read-only"));
        let v = info.volumes.get(b.vol);
        anyhow::ensure!(v.is_some_and(|v| b.disk.is_empty() || disk_id(v) == b.disk), tr!("sul server non c'è il disco di questa copia", "the disk of this backup is not on the server"));
        let disk = Remote { api, key: b.key.clone(), client: client.into(), vol: b.vol, pending: dir().join(format!("{}.meta", b.id)) };
        let stamp: String = crate::logfile::local_now().chars().filter(|c| *c != ':').take(15).collect();
        let oldest = crate::logfile::local_day(now().saturating_sub(u64::from(b.keep) * 86_400));
        anyhow::Ok(round(&disk, b, &dir().join(format!("{}.txt", b.id)), &stamp, &oldest, &|s| write(&Status { ok_at: before.ok_at, ..s.clone() })).await)
    };
    let mut st = work.await.unwrap_or_else(|e| Status { at: now(), error: format!("{e:#}"), ..Default::default() });
    if st.ok_at == 0 {
        st.ok_at = before.ok_at;
    }
    write(&st);
    if !st.error.is_empty() {
        if st.error != before.error {
            tracing::warn!("copia di sicurezza di {}: {}", b.folder.display(), st.error);
        }
    } else if st.done > 0 {
        tracing::info!("copia di sicurezza di {}: {} file ({})", b.folder.display(), st.done, crate::format::size(st.bytes));
    }
    Some(st)
}

/// Agente: tiene aggiornate le copie.
pub async fn run(client: String) {
    let mut next: HashMap<String, Instant> = HashMap::new();
    // Per chi non copia da giorni: un avviso solo.
    let mut told: HashSet<String> = HashSet::new();
    loop {
        let all = load();
        next.retain(|k, _| all.iter().any(|b| b.id == *k));
        for b in &all {
            if next.get(&b.id).is_some_and(|t| *t > Instant::now()) {
                continue;
            }
            let Some(st) = run_now(b, &client).await else { continue };
            // Disco o server assenti: si riprova presto, costa poco.
            let wait = if st.error.is_empty() { b.every.max(1) } else { b.every.clamp(1, 5) };
            next.insert(b.id.clone(), Instant::now() + Duration::from_secs(u64::from(wait) * 60));
            if st.error.is_empty() {
                told.remove(&b.id);
            } else if st.ok_at > 0 && now().saturating_sub(st.ok_at) > 3 * 86_400 && told.insert(b.id.clone()) {
                let days = now().saturating_sub(st.ok_at) / 86_400;
                crate::notify::show(crate::notify::Note {
                    title: tr!("Copia di sicurezza ferma", "Backup stopped").into(),
                    body: tr!(format!("{} non si copia da {days} giorni: {}", b.folder.display(), st.error), format!("{} has not been backed up for {days} days: {}", b.folder.display(), st.error)),
                    actions: Vec::new(),
                });
            }
        }
        tokio::time::sleep(TICK).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Dir(PathBuf);

    impl Disk for Dir {
        async fn list(&self, path: &str) -> anyhow::Result<Vec<crate::storage::Entry>> {
            Ok(crate::storage::list(&self.0.join(path))?)
        }
        async fn put(&self, path: &str, src: &Path, _: &(dyn Fn(u64) + Send + Sync)) -> anyhow::Result<u64> {
            anyhow::ensure!(!path.contains("RIFIUTATO"), "disco pieno");
            let to = self.0.join(path);
            anyhow::ensure!(!to.exists(), "non si sovrascrive mai");
            let n = std::fs::copy(src, &to)?;
            let m = std::fs::metadata(src)?.modified()?;
            std::fs::File::options().write(true).open(&to)?.set_modified(m)?;
            Ok(n)
        }
        async fn mkdir(&self, path: &str) -> anyhow::Result<()> {
            Ok(std::fs::create_dir(self.0.join(path))?)
        }
        async fn rename(&self, from: &str, to: &str) -> anyhow::Result<()> {
            Ok(std::fs::rename(self.0.join(from), self.0.join(to))?)
        }
        async fn delete(&self, path: &str) -> anyhow::Result<()> {
            assert!(path.contains(versions()), "si cancellano solo versioni: {path}");
            Ok(std::fs::remove_dir_all(self.0.join(path))?)
        }
    }

    fn put(p: &Path, data: &str, at: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
        std::fs::File::options().write(true).open(p).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(at)).unwrap();
    }

    #[tokio::test]
    async fn keeps_a_copy_with_old_versions() {
        let d = tempfile::tempdir().unwrap();
        let (pc, usb) = (d.path().join("Documenti"), d.path().join("usb"));
        std::fs::create_dir_all(&usb).unwrap();
        put(&pc.join("fatture/2026/uno.txt"), "prima", 1_700_000_000);
        put(&pc.join("nota.txt"), "ciao", 1_700_000_000);
        put(&pc.join("~$nota.docx"), "x", 1_700_000_000);
        let b = Backup { folder: pc.clone(), dest: "Copie/PC/Documenti".into(), ..Default::default() };
        let (disk, idx) = (Dir(usb.clone()), d.path().join("i.txt"));
        let go = |stamp: &'static str, oldest: &'static str| round(&disk, &b, &idx, stamp, oldest, &|_| {});
        let root = usb.join("Copie/PC/Documenti");
        let s = go("2026-01-01 1000", "2025-01-01").await;
        assert_eq!((s.files, s.done, s.busy, s.error.as_str()), (2, 2, 0, ""));
        assert_eq!(std::fs::read_to_string(root.join("fatture/2026/uno.txt")).unwrap(), "prima");
        assert_eq!(go("2026-01-01 1005", "2025-01-01").await.done, 0, "niente di nuovo");

        // Cambia un file: quello di prima resta tra le versioni.
        put(&pc.join("fatture/2026/uno.txt"), "seconda", 1_700_000_100);
        std::fs::remove_file(pc.join("nota.txt")).unwrap();
        assert_eq!(go("2026-01-02 0900", "2025-01-01").await.done, 1);
        assert_eq!(std::fs::read_to_string(root.join("fatture/2026/uno.txt")).unwrap(), "seconda");
        assert_eq!(std::fs::read_to_string(root.join("_Versioni/2026-01-02 0900/fatture/2026/uno.txt")).unwrap(), "prima");
        assert!(root.join("nota.txt").exists(), "un file cancellato dal PC resta nella copia");

        // Elenco perso: i file uguali non si ricopiano e non si duplicano.
        std::fs::remove_file(&idx).unwrap();
        go("2026-01-03 0900", "2025-01-01").await;
        assert!(!root.join("_Versioni/2026-01-03 0900").exists());

        // Versioni scadute: solo le nostre cartelle.
        std::fs::create_dir_all(root.join("_Versioni/tienimi")).unwrap();
        put(&pc.join("nuovo.txt"), "n", 1_700_000_200);
        go("2026-03-01 0900", "2026-02-01").await;
        assert!(!root.join("_Versioni/2026-01-02 0900").exists() && root.join("_Versioni/tienimi").exists());

        // Appena scritto: si aspetta. Errore del disco: si dice, e il resto è salvo.
        std::fs::write(pc.join("adesso.txt"), "x").unwrap();
        let s = go("2026-03-01 0910", "2026-02-01").await;
        assert_eq!((s.done, s.busy), (0, 1));
        put(&pc.join("RIFIUTATO.txt"), "x", 1_700_000_000);
        let s = go("2026-03-01 0920", "2026-02-01").await;
        assert!(s.error.contains("disco pieno") && s.ok_at == 0, "{s:?}");
    }

    #[test]
    fn what_is_skipped() {
        assert!(skip("~$bilancio.xlsx") && skip("Thumbs.db") && skip("film.mkv.part"));
        assert!(!skip("bilancio.xlsx") && !skip(".gitignore"));
    }
}
