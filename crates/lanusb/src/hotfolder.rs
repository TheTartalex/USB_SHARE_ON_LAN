//! **Stampa automatica da una cartella** (hot folder): le foto lasciate in
//! una cartella di questo PC vanno da sole in coda sulla stampante AutoShare
//! scelta, con le copie e il preset impostati. Serve ai programmi che sanno
//! solo esportare in una cartella e alle stampanti da evento.
//!
//! La guarda l'agente del client. Regole:
//! * si accende solo su una cartella senza foto, così non parte mai un
//!   archivio intero per sbaglio;
//! * una foto parte quando il programma che la scrive ha finito (dimensione e
//!   data ferme per due giri);
//! * prima si sposta in «Stampate», poi si manda: se qualcosa va storto a
//!   metà non viene stampata due volte. Se il server la rifiuta o la stampa
//!   fallisce finisce in «Non stampate», con il motivo nel registro;
//! * con il server spento le foto restano dove sono e aspettano.

use crate::client::ApiClient;
use lanusb_core::autoshare::jobs::{JobId, JobState};
use lanusb_core::autoshare::print::{FitMode, PrintSettings};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotFolder {
    pub server: String,
    /// Chiave della stampante sul server.
    pub key: String,
    #[serde(default)]
    pub name: String,
    pub folder: PathBuf,
    #[serde(default = "one")]
    pub copies: u32,
    #[serde(default)]
    pub preset: Option<String>,
    /// Riempi il foglio (ritaglia) o adatta senza ritagliare.
    #[serde(default)]
    pub fit: Option<FitMode>,
}

fn one() -> u32 {
    1
}

/// Ogni quanto si guarda la cartella.
const TICK: Duration = Duration::from_secs(2);
/// Attesa quando il server non risponde.
const SERVER_DOWN: Duration = Duration::from_secs(20);

fn done_name() -> &'static str {
    lanusb_core::tr!("Stampate", "Printed")
}

fn failed_name() -> &'static str {
    lanusb_core::tr!("Non stampate", "Not printed")
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("hot-folders.json")
}

pub fn load() -> Vec<HotFolder> {
    load_from(&file())
}

fn load_from(p: &Path) -> Vec<HotFolder> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_to(p: &Path, v: &[HotFolder]) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    lanusb_core::fsutil::write_atomic(p, &serde_json::to_vec_pretty(v).unwrap_or_default())
}

/// Cartella proposta per una stampante.
pub fn default_folder(printer: &str) -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(crate::gui::user_dir);
    let clean: String = printer.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    home.join("LanUSB").join(format!("{} {clean}", lanusb_core::tr!("Stampa", "Print")).trim())
}

fn is_photo(p: &Path) -> bool {
    let hidden = p.file_name().is_none_or(|n| n.to_string_lossy().starts_with('.'));
    let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
    !hidden && matches!(ext.as_deref(), Some("jpg" | "jpeg" | "png" | "tif" | "tiff"))
}

/// Foto direttamente nella cartella (non nelle sottocartelle), dalla più
/// vecchia, con ciò che dice se qualcuno le sta ancora scrivendo.
fn photos(dir: &Path) -> std::io::Result<Vec<(PathBuf, (u64, SystemTime))>> {
    let mut v: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()) && is_photo(&e.path()))
        .filter_map(|e| e.metadata().ok().map(|m| (e.path(), (m.len(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH)))))
        .collect();
    v.sort_by(|a, b| (a.1 .1, &a.0).cmp(&(b.1 .1, &b.0)));
    Ok(v)
}

/// Accende la stampa automatica (o ne cambia le impostazioni).
pub fn enable(h: HotFolder) -> Result<(), String> {
    enable_in(&file(), h)
}

fn enable_in(store: &Path, h: HotFolder) -> Result<(), String> {
    let mut v = load_from(store);
    let same = |x: &HotFolder| x.key == h.key && x.server == h.server;
    PrintSettings { copies: h.copies, ..Default::default() }.validate()?;
    if !h.folder.is_absolute() || h.folder.parent().is_none() {
        return Err(lanusb_core::tr!("scrivi il percorso completo di una cartella", "enter the full path of a folder").into());
    }
    let reserved = |n: &str| h.folder.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(n));
    if [done_name(), failed_name()].into_iter().any(reserved) || v.iter().any(|x| !same(x) && x.folder == h.folder) {
        return Err(lanusb_core::tr!("questa cartella è già usata dalla stampa automatica: scegline un'altra", "this folder is already used by automatic printing: choose another one").into());
    }
    std::fs::create_dir_all(&h.folder).map_err(|e| e.to_string())?;
    // Cambiare le copie di una cartella già accesa non richiede che sia vuota.
    if !v.iter().any(|x| same(x) && x.folder == h.folder) {
        let n = photos(&h.folder).map_err(|e| e.to_string())?.len();
        if n > 0 {
            return Err(lanusb_core::tr!(
                format!("nella cartella ci sono già {n} foto e verrebbero stampate tutte: scegli una cartella vuota"),
                format!("the folder already holds {n} photos and all of them would be printed: choose an empty folder")
            ));
        }
    }
    v.retain(|x| !same(x));
    v.push(h);
    save_to(store, &v).map_err(|e| e.to_string())
}

pub fn disable(server: &str, key: &str) -> std::io::Result<()> {
    let mut v = load();
    v.retain(|x| !(x.key == key && x.server == server));
    save_to(&file(), &v)
}

/// Sposta in una sottocartella senza mai sovrascrivere.
fn move_into(file: &Path, dir: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let part = |p: Option<&std::ffi::OsStr>| p.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let (stem, ext) = (part(file.file_stem()), part(file.extension()));
    let mut to = dir.join(file.file_name().unwrap_or_default());
    let mut n = 2;
    while to.exists() {
        to = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    std::fs::rename(file, &to)?;
    Ok(to)
}

/// Dove finiscono le foto: il server vero, o uno finto nelle prove.
trait Printer {
    async fn ready(&self) -> bool;
    async fn print(&self, name: &str, data: Vec<u8>) -> Result<JobId, String>;
    /// `None`: non si sa ancora. `Some(Err)`: stampa fallita.
    async fn outcome(&self, id: JobId) -> Option<Result<(), String>>;
}

struct Remote<'a> {
    client: &'a str,
    h: &'a HotFolder,
}

impl Remote<'_> {
    /// Collegamento solo quando serve: con la cartella vuota nessun traffico.
    async fn api(&self) -> anyhow::Result<ApiClient> {
        crate::net::Connector::system().connect(Some(&self.h.server)).await
    }

    async fn jobs(&self) -> anyhow::Result<Vec<crate::jobs::JobView>> {
        self.api().await?.jobs(&self.h.key).await
    }
}

impl Printer for Remote<'_> {
    async fn ready(&self) -> bool {
        self.jobs().await.is_ok()
    }

    async fn print(&self, name: &str, data: Vec<u8>) -> Result<JobId, String> {
        let s = PrintSettings { copies: self.h.copies, preset: self.h.preset.clone(), fit: self.h.fit, ..Default::default() };
        let sent = async { self.api().await?.print(&self.h.key, self.client, name, &s, data).await };
        sent.await.map(|j| j.id).map_err(|e| format!("{e:#}"))
    }

    async fn outcome(&self, id: JobId) -> Option<Result<(), String>> {
        match self.jobs().await.ok()?.into_iter().find(|j| j.id == id).map(|j| j.state) {
            Some(JobState::Failed { error }) => Some(Err(error)),
            // Annullata da qualcuno, conclusa, o server riavviato.
            Some(JobState::Done | JobState::Cancelled) | None => Some(Ok(())),
            Some(_) => None,
        }
    }
}

/// Memoria di una cartella tra un giro e l'altro.
#[derive(Default)]
struct Watch {
    seen: HashMap<PathBuf, (u64, SystemTime)>,
    /// Mandate, in attesa di sapere com'è andata.
    sent: Vec<(JobId, PathBuf)>,
    not_before: Option<Instant>,
    down: bool,
    unreadable: bool,
}

impl Watch {
    async fn tick(&mut self, h: &HotFolder, printer: &impl Printer) {
        let failed = h.folder.join(failed_name());
        let mut waiting = Vec::new();
        for (id, path) in std::mem::take(&mut self.sent) {
            match printer.outcome(id).await {
                None => waiting.push((id, path)),
                Some(Ok(())) => {}
                Some(Err(e)) => {
                    tracing::warn!("stampa automatica su {}: {} non stampata: {e}", h.name, short(&path));
                    let _ = move_into(&path, &failed);
                }
            }
        }
        self.sent = waiting;

        let now = match photos(&h.folder) {
            Ok(v) => v,
            Err(e) => {
                if !std::mem::replace(&mut self.unreadable, true) {
                    tracing::warn!("stampa automatica su {}: cartella non leggibile: {e}", h.name);
                }
                return;
            }
        };
        self.unreadable = false;
        let still: Vec<PathBuf> = now.iter().filter(|(p, m)| m.0 > 0 && self.seen.get(p) == Some(m)).map(|(p, _)| p.clone()).collect();
        self.seen = now.into_iter().collect();
        if still.is_empty() {
            return;
        }
        if !printer.ready().await {
            if !std::mem::replace(&mut self.down, true) {
                tracing::warn!("stampa automatica su {}: il server non risponde, {} foto in attesa", h.name, still.len());
            }
            self.not_before = Some(Instant::now() + SERVER_DOWN);
            return;
        }
        self.down = false;
        for p in still {
            // Ancora aperta dal programma che l'ha scritta (Windows): al
            // prossimo giro.
            let Ok(moved) = move_into(&p, &h.folder.join(done_name())) else { continue };
            self.seen.remove(&p);
            let r = match tokio::fs::read(&moved).await {
                Ok(data) => printer.print(&short(&p), data).await,
                Err(e) => Err(e.to_string()),
            };
            match r {
                Ok(id) => {
                    tracing::info!("stampa automatica su {}: {} in coda", h.name, short(&p));
                    self.sent.push((id, moved));
                }
                Err(e) => {
                    tracing::warn!("stampa automatica su {}: {} non stampata: {e}", h.name, short(&p));
                    let _ = move_into(&moved, &failed);
                }
            }
        }
    }
}

fn short(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Agente: guarda le cartelle finché il processo vive.
pub async fn run(client_name: String) {
    let mut watches: HashMap<(String, String, PathBuf), Watch> = HashMap::new();
    loop {
        let all = load();
        watches.retain(|k, _| all.iter().any(|h| (&h.server, &h.key, &h.folder) == (&k.0, &k.1, &k.2)));
        for h in &all {
            let w = watches.entry((h.server.clone(), h.key.clone(), h.folder.clone())).or_default();
            if w.not_before.is_some_and(|t| t > Instant::now()) {
                continue;
            }
            w.tick(h, &Remote { client: &client_name, h }).await;
        }
        tokio::time::sleep(if all.is_empty() { TICK * 3 } else { TICK }).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        up: Mutex<bool>,
        refuse: Mutex<bool>,
        printed: Mutex<Vec<String>>,
        /// Lavori che la stampante non riesce a stampare.
        broken: Mutex<Vec<u128>>,
    }

    impl Printer for Fake {
        async fn ready(&self) -> bool {
            *self.up.lock().unwrap()
        }
        async fn print(&self, name: &str, _: Vec<u8>) -> Result<JobId, String> {
            if *self.refuse.lock().unwrap() {
                return Err("rifiutata".into());
            }
            let mut p = self.printed.lock().unwrap();
            p.push(name.into());
            Ok(JobId(uuid::Uuid::from_u128(p.len() as u128)))
        }
        async fn outcome(&self, id: JobId) -> Option<Result<(), String>> {
            Some(if self.broken.lock().unwrap().contains(&id.0.as_u128()) { Err("carta finita".into()) } else { Ok(()) })
        }
    }

    fn hot(folder: &Path) -> HotFolder {
        HotFolder { server: "s".into(), key: "k".into(), name: "DNP".into(), folder: folder.into(), copies: 1, preset: None, fit: None }
    }

    #[tokio::test]
    async fn prints_each_photo_once() {
        let t = tempfile::tempdir().unwrap();
        let (h, f, mut w) = (hot(t.path()), Fake::default(), Watch::default());
        let a = t.path().join("a.jpg");
        std::fs::write(&a, b"foto").unwrap();
        std::fs::write(t.path().join("note.txt"), b"x").unwrap();
        w.tick(&h, &f).await;
        // Ferma, ma il server è spento: resta dov'è.
        w.tick(&h, &f).await;
        assert!(a.exists() && w.not_before.is_some());
        *f.up.lock().unwrap() = true;
        // Cresciuta: il programma la sta ancora scrivendo.
        std::fs::write(&a, b"foto piu grande").unwrap();
        w.tick(&h, &f).await;
        assert!(f.printed.lock().unwrap().is_empty());
        w.tick(&h, &f).await;
        w.tick(&h, &f).await;
        w.tick(&h, &f).await;
        assert_eq!(*f.printed.lock().unwrap(), ["a.jpg"]);
        assert!(!a.exists() && t.path().join(done_name()).join("a.jpg").exists() && t.path().join("note.txt").exists());

        // Stesso nome di nuovo: si stampa e non copre quella di prima; la
        // stampante fallisce e la foto va tra le non stampate.
        f.broken.lock().unwrap().push(2);
        std::fs::write(&a, b"altra").unwrap();
        for _ in 0..3 {
            w.tick(&h, &f).await;
        }
        assert_eq!(f.printed.lock().unwrap().len(), 2);
        assert!(t.path().join(failed_name()).join("a (2).jpg").exists());
        assert_eq!(std::fs::read(t.path().join(done_name()).join("a.jpg")).unwrap(), b"foto piu grande");

        // Rifiutata dal server: non si riprova all'infinito.
        *f.refuse.lock().unwrap() = true;
        std::fs::write(t.path().join("b.png"), b"x").unwrap();
        for _ in 0..4 {
            w.tick(&h, &f).await;
        }
        assert!(t.path().join(failed_name()).join("b.png").exists());
    }

    #[test]
    fn only_empty_folders() {
        let t = tempfile::tempdir().unwrap();
        let store = t.path().join("hot.json");
        let dir = t.path().join("foto");
        enable_in(&store, hot(&dir)).unwrap();
        assert!(dir.is_dir());
        std::fs::write(dir.join("x.JPG"), b"x").unwrap();
        // Già accesa: si cambiano le copie anche con foto in attesa.
        enable_in(&store, HotFolder { copies: 3, ..hot(&dir) }).unwrap();
        assert_eq!(load_from(&store), [HotFolder { copies: 3, ..hot(&dir) }]);
        let other = |d: &Path| HotFolder { key: "altra".into(), ..hot(d) };
        assert!(enable_in(&store, other(&dir)).is_err());
        assert!(enable_in(&store, other(&dir.join(done_name()))).is_err());
        assert!(enable_in(&store, other(Path::new("relativa"))).is_err());
        assert!(enable_in(&store, HotFolder { copies: 0, ..other(&t.path().join("b")) }).is_err());
        let full = t.path().join("archivio");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("vecchia.jpg"), b"x").unwrap();
        assert!(enable_in(&store, other(&full)).unwrap_err().contains('1'));
        assert_eq!(load_from(&store).len(), 1);
    }
}
