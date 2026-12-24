//! **Scatto in studio** (0.4.4): la fotocamera resta collegata al server e
//! ogni foto scattata, dal pulsante della macchina o da un PC, arriva
//! subito grande sugli schermi di chi guarda.
//!
//! `gphoto2 --capture-tethered` tiene la fotocamera e scarica le foto. Gli
//! altri comandi (scatto dal PC, impostazioni) hanno la precedenza: lo si
//! ferma con garbo, passa il comando, e riparte. Le foto restano anche
//! sulla scheda, se la fotocamera le salva lì.

use crate::camera::{self, CameraFile, CameraInfo, Target};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

/// Nessuno guarda da tanto: si lascia la fotocamera.
const IDLE: Duration = Duration::from_secs(60);
/// Le foto di una sessione si tengono sul server per questo tempo.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Una sessione ferma da meno si riprende con le sue foto.
const SAME: Duration = Duration::from_secs(12 * 3600);
/// Sotto questo spazio libero ci si ferma.
const MIN_FREE: u64 = 1 << 30;
/// Percorso «sulla fotocamera» delle foto che sono già qui.
const HERE: &str = "/lanusb-studio/";

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shot {
    /// Cresce di uno a ogni foto.
    pub n: u64,
    pub name: String,
    pub size: u64,
    /// ms dal 1970.
    pub at: u64,
    /// Scelta, da un PC o dal cliente sul tablet.
    pub star: bool,
}

/// Le scelte, nella cartella della sessione: restano anche dopo una pausa.
const PICKS: &str = ".scelte.json";

/// Negativo e JPEG dello stesso scatto hanno lo stesso nome.
fn stem(name: &str) -> String {
    name.rsplit_once('.').map_or(name, |x| x.0).to_lowercase()
}

#[derive(Default)]
struct State {
    on: bool,
    stop: bool,
    /// La fotocamera è pronta a scattare.
    ready: bool,
    error: Option<String>,
    shots: Vec<Shot>,
    /// Cresce a ogni cambiamento.
    rev: u64,
    seen: Option<Instant>,
}

struct Session {
    key: String,
    busid: String,
    dir: PathBuf,
    st: Mutex<State>,
    changed: tokio::sync::Notify,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Page {
    pub on: bool,
    pub ready: bool,
    pub error: Option<String>,
    pub rev: u64,
    pub shots: Vec<Shot>,
}

/// Una sessione alla volta: gphoto2 non regge due comandi insieme.
pub struct Tether {
    dir: PathBuf,
    cur: Mutex<Option<Arc<Session>>>,
}

fn ms(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Nome libero nella cartella: le fotocamere che scattano in memoria
/// ricominciano sempre da «capt0000».
fn free_name(dir: &Path, name: &str) -> String {
    let safe = crate::format::safe_file_name(name);
    if !dir.join(&safe).exists() {
        return safe;
    }
    let (stem, ext) = safe.rsplit_once('.').map_or((safe.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
    (2..).map(|i| format!("{stem}-{i}{ext}")).find(|n| !dir.join(n).exists()).expect("infiniti")
}

impl Session {
    fn st(&self) -> std::sync::MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn touch(&self, f: impl FnOnce(&mut State)) {
        let mut s = self.st();
        f(&mut s);
        s.rev += 1;
        drop(s);
        self.changed.notify_waiters();
    }

    /// Aggiunge una foto già pronta su disco.
    fn add(&self, file: &Path, name: &str) -> std::io::Result<String> {
        let name = free_name(&self.dir, name);
        std::fs::rename(file, self.dir.join(&name))?;
        let size = std::fs::metadata(self.dir.join(&name))?.len();
        self.touch(|s| {
            let n = s.shots.last().map_or(1, |x| x.n + 1);
            let star = s.shots.iter().any(|x| x.star && stem(&x.name) == stem(&name));
            s.shots.push(Shot { n, name: name.clone(), size, at: ms(SystemTime::now()), star });
            s.error = None;
        });
        Ok(name)
    }

    /// Le foto appena scaricate: gphoto2 dà il nome vero solo a file finito.
    fn collect(&self, inbox: &Path) {
        let mut new: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(inbox)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| !e.file_name().to_string_lossy().starts_with("tmpfile"))
            .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file() && m.len() > 0)?.modified().ok()?, e.path())))
            .collect();
        new.sort();
        for (_, p) in new {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Err(e) = self.add(&p, &name) {
                tracing::warn!("scatto in studio: {name} non salvata ({e})");
            }
        }
    }

    fn over(&self) -> bool {
        let s = self.st();
        s.stop || s.seen.is_some_and(|t| t.elapsed() > IDLE)
    }

    async fn run(self: Arc<Self>, t: Target) {
        let inbox = self.dir.join("in-arrivo");
        let mut fails = 0;
        while !self.over() {
            // Prima chi ha un comando da dare.
            if camera::wanted() {
                tokio::time::sleep(Duration::from_millis(60)).await;
                continue;
            }
            if crate::storage::space(&self.dir).is_some_and(|(_, free)| free < MIN_FREE) {
                self.touch(|s| s.error = Some(lanusb_core::tr!("il disco del server è quasi pieno", "the server disk is almost full").into()));
                break;
            }
            let _ = std::fs::remove_dir_all(&inbox);
            let began = Instant::now();
            let end = match std::fs::create_dir_all(&inbox) {
                Ok(()) => self.one_run(&t, &inbox).await,
                Err(e) => Err(e.to_string()),
            };
            self.collect(&inbox);
            self.touch(|s| s.ready = false);
            if let Err(e) = end {
                fails = if began.elapsed() > Duration::from_secs(20) { 1 } else { fails + 1 };
                tracing::warn!("scatto in studio: {e}");
                self.touch(|s| s.error = Some(e));
                if fails >= 4 {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(fails)).await;
            }
        }
        let _ = std::fs::remove_dir_all(&inbox);
        self.touch(|s| (s.on, s.ready) = (false, false));
        tracing::info!("scatto in studio finito: {} foto", self.st().shots.len());
    }

    /// Finché non serve la fotocamera ad altri, o si smette.
    async fn one_run(&self, t: &Target, inbox: &Path) -> Result<(), String> {
        let _turn = camera::background_turn().await;
        let mut child = camera::tethered(t, inbox).map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { camera::missing() } else { e.to_string() })?;
        let err = child.stderr.take();
        let err = tokio::spawn(async move {
            let mut s = Vec::new();
            if let Some(e) = err {
                let _ = tokio::io::AsyncReadExt::read_to_end(&mut tokio::io::AsyncReadExt::take(e, 64 << 10), &mut s).await;
            }
            String::from_utf8_lossy(&s).into_owned()
        });
        let began = Instant::now();
        loop {
            tokio::select! {
                r = child.wait() => {
                    let ok = r.map(|s| s.success()).unwrap_or(false);
                    let text = err.await.unwrap_or_default();
                    return if ok { Ok(()) } else { Err(camera::explain(&text)) };
                }
                () = tokio::time::sleep(Duration::from_millis(80)) => {}
            }
            self.collect(inbox);
            if began.elapsed() > Duration::from_millis(900) && !self.st().ready {
                self.touch(|s| (s.ready, s.error) = (true, None));
            }
            if camera::wanted() || self.over() {
                camera::stop_gently(&mut child).await;
                return Ok(());
            }
        }
    }
}

impl Tether {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("studio"), cur: Mutex::new(None) }
    }

    fn cur(&self) -> std::sync::MutexGuard<'_, Option<Arc<Session>>> {
        self.cur.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn session(&self, key: &str) -> Option<Arc<Session>> {
        self.cur().clone().filter(|s| s.key == key)
    }

    fn active(&self, key: &str) -> Option<Arc<Session>> {
        self.session(key).filter(|s| s.st().on)
    }

    pub fn is_on(&self, key: &str) -> bool {
        self.active(key).is_some()
    }

    /// Comincia (o continua) con questa fotocamera. `fresh`: sessione nuova.
    pub fn start(&self, key: &str, busid: &str, t: Target, fresh: bool) -> Result<(), String> {
        let mut cur = self.cur();
        if let Some(s) = cur.as_ref().filter(|s| s.st().on) {
            if s.key != key {
                return Err(lanusb_core::tr!("lo scatto in studio è aperto con un'altra fotocamera: prima va chiuso", "studio shooting is open with another camera: close it first").into());
            }
            if fresh {
                return Err(lanusb_core::tr!("chiudi prima lo scatto in studio", "close studio shooting first").into());
            }
            s.touch(|x| x.seen = Some(Instant::now()));
            return Ok(());
        }
        let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
        let dir = self.dir.join(safe);
        let last = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
        if fresh || last.is_some_and(|m| m.elapsed().is_ok_and(|e| e > SAME)) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Le foto della stessa sessione, dopo una pausa o un riavvio.
        let mut old: Vec<(u64, String, u64)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let m = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
                Some((ms(m.modified().ok()?), e.file_name().to_string_lossy().into_owned(), m.len()))
            })
            .collect();
        old.retain(|x| !x.1.starts_with('.'));
        old.sort();
        let picks: Vec<String> = std::fs::read(dir.join(PICKS)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let shots = old.into_iter().zip(1..).map(|((at, name, size), n)| Shot { n, star: picks.contains(&stem(&name)), name, size, at }).collect();
        let s = Arc::new(Session { key: key.into(), busid: busid.into(), dir, st: Mutex::new(State { on: true, shots, rev: 1, seen: Some(Instant::now()), ..State::default() }), changed: tokio::sync::Notify::new() });
        tokio::spawn(s.clone().run(t));
        *cur = Some(s);
        Ok(())
    }

    pub fn stop(&self, key: &str) {
        if let Some(s) = self.session(key) {
            s.touch(|x| x.stop = true);
        }
    }

    /// Il dispositivo passa intero a un PC: gphoto2 deve averlo lasciato.
    pub fn free(&self, busid: &str) {
        let Some(s) = self.cur().clone().filter(|s| s.busid == busid && s.st().on) else { return };
        s.touch(|x| x.stop = true);
        for _ in 0..100 {
            if !s.st().on {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Lo stato, aspettando fino a `wait` che cambi rispetto a `rev`.
    pub async fn page(&self, key: &str, rev: u64, wait: Duration) -> Page {
        let Some(s) = self.session(key) else { return Page::default() };
        let end = tokio::time::Instant::now() + wait;
        loop {
            let changed = s.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut x = s.st();
                x.seen = Some(Instant::now());
                if x.rev != rev || !x.on || tokio::time::Instant::now() >= end {
                    return Page { on: x.on, ready: x.ready, error: x.error.clone(), rev: x.rev, shots: x.shots.clone() };
                }
            }
            let _ = tokio::time::timeout_at(end, changed).await;
        }
    }

    /// La foto di uno scatto fatto dal PC entra nella sessione.
    pub fn push(&self, key: &str, name: &str, bytes: &[u8]) -> Option<String> {
        let s = self.active(key)?;
        let tmp = s.dir.join(format!(".{}", uuid::Uuid::new_v4().simple()));
        std::fs::write(&tmp, bytes).and_then(|()| s.add(&tmp, name)).map_err(|e| tracing::warn!("scatto in studio: {name} non salvata ({e})")).ok()
    }

    /// Il file di una foto della sessione.
    pub fn file(&self, key: &str, name: &str) -> Option<PathBuf> {
        let s = self.session(key)?;
        let ok = s.st().shots.iter().any(|x| x.name == name);
        ok.then(|| s.dir.join(name))
    }

    /// Sceglie (o no) una foto, con il suo negativo.
    pub fn pick(&self, key: &str, name: &str, on: bool) -> bool {
        let Some(s) = self.session(key).filter(|_| self.file(key, name).is_some()) else { return false };
        let k = stem(name);
        s.touch(|x| x.shots.iter_mut().filter(|y| stem(&y.name) == k).for_each(|y| y.star = on));
        let mut all: Vec<String> = s.st().shots.iter().filter(|y| y.star).map(|y| stem(&y.name)).collect();
        all.dedup();
        if let Err(e) = lanusb_core::fsutil::write_atomic(&s.dir.join(PICKS), &serde_json::to_vec(&all).unwrap_or_default()) {
            tracing::warn!("scatto in studio: scelte non salvate ({e})");
        }
        true
    }

    /// La sessione aperta adesso: chiave del dispositivo.
    pub fn open_key(&self) -> Option<String> {
        self.cur().as_ref().filter(|s| s.st().on).map(|s| s.key.clone())
    }

    pub fn remove(&self, key: &str, name: &str) -> bool {
        let Some(p) = self.file(key, name) else { return false };
        let _ = std::fs::remove_file(p);
        if let Some(s) = self.session(key) {
            s.touch(|x| x.shots.retain(|y| y.name != name));
        }
        true
    }

    /// Mentre si scatta in studio l'elenco della scheda non si può leggere
    /// senza fermare tutto: si danno le foto che sono già qui (così la copia
    /// automatica sui PC continua).
    pub fn as_camera(&self, key: &str) -> Option<CameraInfo> {
        let s = self.active(key)?;
        let x = s.st();
        let files = x.shots.iter().rev().map(|f| CameraFile { path: format!("{HERE}{}", f.name), name: f.name.clone(), size: f.size, mime: camera::mime_for(&f.name).into(), mtime: (f.at / 1000) as i64 }).collect();
        Some(CameraInfo { available: true, model: None, files, error: None })
    }

    /// Percorso dato da [`Self::as_camera`].
    pub fn here(&self, key: &str, path: &str) -> Option<PathBuf> {
        self.file(key, path.strip_prefix(HERE)?)
    }

    /// Sessioni vecchie (le foto sono anche sulla scheda o sui PC).
    pub fn sweep(&self) {
        let open = self.cur().as_ref().filter(|s| s.st().on).map(|s| s.dir.clone());
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|m| m.elapsed().is_ok_and(|x| x > KEEP));
            if old && Some(e.path()) != open {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_names_do_not_overwrite() {
        let d = tempfile::tempdir().unwrap();
        let t = Tether::new(d.path());
        let dir = d.path().join("studio/k");
        std::fs::create_dir_all(&dir).unwrap();
        let s = Arc::new(Session { key: "k".into(), busid: "1-8".into(), dir: dir.clone(), st: Mutex::new(State { on: true, ..State::default() }), changed: tokio::sync::Notify::new() });
        *t.cur() = Some(s.clone());
        assert_eq!(t.push("k", "capt0000.jpg", b"uno").as_deref(), Some("capt0000.jpg"));
        assert_eq!(t.push("k", "capt0000.jpg", b"due").as_deref(), Some("capt0000-2.jpg"));
        assert_eq!(t.push("altra", "x.jpg", b"x"), None);
        // Solo i file veri e finiti.
        let inbox = dir.join("in-arrivo");
        std::fs::create_dir_all(&inbox).unwrap();
        std::fs::write(inbox.join("tmpfileAb12"), b"a meta").unwrap();
        std::fs::write(inbox.join("DSC_0001.JPG"), b"tre").unwrap();
        s.collect(&inbox);
        let i = t.as_camera("k").unwrap();
        assert_eq!(i.files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["DSC_0001.JPG", "capt0000-2.jpg", "capt0000.jpg"]);
        assert_eq!(std::fs::read(t.here("k", &i.files[0].path).unwrap()).unwrap(), b"tre");
        assert!(t.file("k", "../../fuori").is_none());
        // Il negativo segue la scelta del suo JPEG.
        std::fs::write(inbox.join("DSC_0001.NEF"), b"grezzo").unwrap();
        assert!(t.pick("k", "DSC_0001.JPG", true) && !t.pick("k", "altro.jpg", true));
        s.collect(&inbox);
        assert_eq!(s.st().shots.iter().filter(|x| x.star).count(), 2);
        assert_eq!(std::fs::read(dir.join(PICKS)).unwrap(), br#"["dsc_0001"]"#);
        assert!(t.remove("k", "DSC_0001.NEF"));
        assert!(t.remove("k", "DSC_0001.JPG") && !t.remove("k", "DSC_0001.JPG"));
        assert_eq!(s.st().shots.len(), 2);
    }
}
