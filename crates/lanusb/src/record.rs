//! **Registrazioni delle webcam sul server**: le immagini che la webcam
//! manda (MJPEG) si copiano così come sono in un file Matroska (`.mkv`),
//! senza ricodificare: il processore del server non lavora, anche se è
//! poco potente. I tempi sono quelli veri di arrivo delle immagini.
//!
//! Le registrazioni stanno nella cartella dei dati del server
//! (`registrazioni`), con un indice: chi le ha fatte le vede, le scarica e
//! le cancella; il PC server (operatore) le vede tutte.
//!
//! **Time-lapse**: la stessa cosa, ma si tiene un'immagine ogni tot secondi
//! e il video le mostra a 30 al secondo (stampe 3D, laser, cantieri): anche
//! qui nessuna ricodifica, e pochissimo disco.
//!
//! **Pulizia automatica**: si cancellano da sole le registrazioni finite
//! con più di 30 giorni e, quando il disco del server è pieno oltre la
//! metà, le più vecchie finché torna sotto la metà (mai quelle in corso).

use crate::video::Viewer;
use lanusb_core::abr::VideoCodec;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

/// Sotto questo spazio libero la registrazione si ferma da sola.
const MIN_FREE: u64 = 1 << 30;
/// Le registrazioni più vecchie di così si cancellano da sole.
pub const MAX_AGE_DAYS: i64 = 30;
/// Oltre questa parte di disco occupata si cancellano le più vecchie.
pub const MAX_USED_PERCENT: u64 = 50;

/// Per il disco pieno non si toccano quelle finite da meno di così: il
/// client deve fare in tempo a scaricarle.
const JUST_DONE_SECS: i64 = 3600;

/// Quali registrazioni cancellare (id), con il disco (`totale, libero`) e
/// l'ora `now` (secondi Unix): quelle troppo vecchie, poi le più vecchie
/// finché il disco torna pieno al massimo a metà. Mai quelle in corso.
fn to_clean(list: &[RecView], space: Option<(u64, u64)>, now: i64) -> Vec<String> {
    let mut done: Vec<&RecView> = list.iter().filter(|r| !r.recording).collect();
    done.sort_by_key(|r| r.started);
    let (old, rest): (Vec<_>, Vec<_>) = done.into_iter().partition(|r| now - r.started > MAX_AGE_DAYS * 86_400);
    let mut out: Vec<String> = old.iter().map(|r| r.id.clone()).collect();
    if let Some((total, free)) = space {
        let mut used = total.saturating_sub(free).saturating_sub(old.iter().map(|r| r.bytes).sum());
        for r in rest {
            if used <= total / 100 * MAX_USED_PERCENT {
                break;
            }
            if now - (r.started + r.seconds as i64) < JUST_DONE_SECS {
                continue;
            }
            used = used.saturating_sub(r.bytes);
            out.push(r.id.clone());
        }
    }
    out
}

/// Come registrare.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Plan {
    /// Time-lapse: un'immagine ogni tot secondi (1–3600).
    pub every: Option<f32>,
    /// Si ferma da sola dopo tanti minuti.
    pub minutes: Option<u32>,
    /// Solo quando qualcosa si muove: sensibilità da 1 a 3.
    pub motion: Option<u8>,
}

impl Plan {
    pub fn new(every: Option<f32>, minutes: Option<u32>) -> Self {
        Self { every: every.filter(|e| e.is_finite() && *e > 0.0).map(|e| e.clamp(0.5, 3600.0)), minutes: minutes.filter(|m| *m > 0).map(|m| m.min(7 * 24 * 60)), motion: None }
    }

    pub fn with_motion(self, level: Option<u8>) -> Self {
        Self { motion: level.filter(|l| *l > 0).map(|l| l.min(3)), every: if level.is_some_and(|l| l > 0) { None } else { self.every }, ..self }
    }
}

/// Immagini al secondo del video di un time-lapse.
const LAPSE_FPS: &str = "30";

/// Movimento: secondi tenuti prima e dopo.
const BEFORE: Duration = Duration::from_secs(2);
const AFTER: Duration = Duration::from_secs(5);
/// Byte al massimo in attesa prima di un movimento.
const BEFORE_BYTES: usize = 48 << 20;
/// Immagini lette all'inizio per sapere quante ne arrivano al secondo.
const PROBE: Duration = Duration::from_millis(2500);

/// Una registrazione (in corso o finita), come la vede la finestra.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecView {
    pub id: String,
    /// Dispositivo (chiave) e nome.
    pub key: String,
    pub device: String,
    /// Chi l'ha avviata («» = il PC server).
    pub client: String,
    /// Nome del file.
    pub name: String,
    /// Inizio (secondi Unix).
    pub started: i64,
    pub seconds: f64,
    pub bytes: u64,
    #[serde(default)]
    pub recording: bool,
    /// Time-lapse: un'immagine ogni tot secondi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<f32>,
    /// Immagini scritte (time-lapse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<u64>,
    /// Solo i movimenti: quanti ne ha visti, e i secondi di video che ne
    /// restano.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_secs: Option<f64>,
    /// Perché si è fermata da sola (video interrotto, disco pieno...).
    #[serde(default)]
    pub error: Option<String>,
}

struct Rec {
    view: Mutex<RecView>,
    path: PathBuf,
    begun: Instant,
    bytes: AtomicU64,
    frames: AtomicU64,
    moves: std::sync::atomic::AtomicU32,
    /// Immagini al secondo del file dei movimenti, per 1000.
    rate: AtomicU64,
    stop: tokio::sync::Notify,
    stopping: AtomicBool,
    done: tokio::sync::watch::Sender<bool>,
}

impl Rec {
    fn snapshot(&self) -> RecView {
        let mut v = self.view.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        if v.recording {
            v.seconds = self.begun.elapsed().as_secs_f64();
            v.bytes = self.bytes.load(Ordering::Relaxed);
            if v.every.is_some() {
                v.frames = Some(self.frames.load(Ordering::Relaxed));
            }
            self.moved(&mut v);
        }
        v
    }

    fn moved(&self, v: &mut RecView) {
        if v.moves.is_some() {
            v.moves = Some(self.moves.load(Ordering::Relaxed));
            v.video_secs = Some(self.frames.load(Ordering::Relaxed) as f64 * 1000.0 / self.rate.load(Ordering::Relaxed).max(1000) as f64);
        }
    }
}

pub struct Recordings {
    dir: PathBuf,
    list: Mutex<Vec<Arc<Rec>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Nome di file sicuro su ogni sistema.
fn file_safe(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_alphanumeric() || " -_.()".contains(c) { c } else { '_' }).collect();
    let t = t.trim().trim_matches('.').to_string();
    if t.is_empty() { "webcam".into() } else { t.chars().take(60).collect() }
}

fn new_id() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 6];
    let _ = ring::rand::SystemRandom::new().fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Argomenti di ffmpeg: le immagini dallo standard input, copiate senza
/// ricodificare, con l'ora di arrivo come tempo o a cadenza fissa (`rate`).
pub fn record_args(codec: VideoCodec, rate: Option<&str>, out: &Path) -> Vec<String> {
    let format = match codec {
        VideoCodec::Mjpeg => "mjpeg",
        c => c.ffmpeg_format(),
    };
    let clock = if let Some(r) = rate { ["-framerate", r] } else { ["-use_wallclock_as_timestamps", "1"] };
    ["-hide_banner", "-loglevel", "error", "-y", clock[0], clock[1], "-f", format, "-i", "pipe:0", "-c:v", "copy", "-f", "matroska"]
        .iter()
        .map(|s| s.to_string())
        .chain([out.to_string_lossy().into_owned()])
        .collect()
}

impl Recordings {
    /// Le registrazioni nella cartella `dir` (quelle dell'indice con il file
    /// ancora presente).
    pub fn new(dir: PathBuf) -> Self {
        let index: Vec<RecView> = std::fs::read(dir.join("indice.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let list = index
            .into_iter()
            .filter_map(|mut v| {
                let path = dir.join(&v.name);
                let size = std::fs::metadata(&path).ok()?.len();
                v.recording = false;
                v.bytes = size;
                let (done, _) = tokio::sync::watch::channel(true);
                Some(Arc::new(Rec { view: Mutex::new(v), path, begun: Instant::now(), bytes: AtomicU64::new(size), frames: AtomicU64::new(0), moves: Default::default(), rate: AtomicU64::new(25_000), stop: Default::default(), stopping: AtomicBool::new(true), done }))
            })
            .collect();
        Self { dir, list: Mutex::new(list) }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn save_index(&self) {
        let all: Vec<RecView> = lock(&self.list).iter().map(|r| r.snapshot()).collect();
        if std::fs::create_dir_all(&self.dir).is_ok() {
            if let Err(e) = lanusb_core::fsutil::write_atomic(&self.dir.join("indice.json"), &serde_json::to_vec_pretty(&all).unwrap_or_default()) {
                tracing::warn!("indice delle registrazioni non salvato: {e}");
            }
        }
    }

    /// Pulizia automatica (vedi l'inizio del file): cancella i file e
    /// restituisce i nomi di quelli cancellati.
    pub fn clean(&self) -> Vec<String> {
        let all: Vec<RecView> = lock(&self.list).iter().map(|r| r.snapshot()).collect();
        if all.is_empty() {
            return Vec::new();
        }
        let ids = to_clean(&all, crate::storage::space(&self.dir), unix_now());
        if ids.is_empty() {
            return Vec::new();
        }
        let mut names = Vec::new();
        lock(&self.list).retain(|r| {
            let v = lock(&r.view);
            if v.recording || !ids.contains(&v.id) {
                return true;
            }
            match std::fs::remove_file(&r.path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => {
                    tracing::warn!("registrazione {} non cancellata: {e}", v.name);
                    return true;
                }
            }
            tracing::info!("registrazione cancellata da sola ({}): {}", if unix_now() - v.started > MAX_AGE_DAYS * 86_400 { "più di 30 giorni" } else { "disco pieno oltre la metà" }, v.name);
            names.push(v.name.clone());
            false
        });
        self.save_index();
        names
    }

    /// Pulizia all'avvio e poi ogni ora, finché `stop` non diventa vero.
    pub fn spawn_cleaner(self: &Arc<Self>, stop: Arc<AtomicBool>) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        tokio::spawn(async move {
            while !stop.load(Ordering::Relaxed) {
                let m = me.clone();
                let _ = tokio::task::spawn_blocking(move || m.clean()).await;
                for _ in 0..360 {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
            }
        })
    }

    /// Registrazioni del dispositivo `key` (tutte se `client` è None).
    pub fn list(&self, key: &str, client: Option<&str>) -> Vec<RecView> {
        let mut v: Vec<RecView> = lock(&self.list).iter().map(|r| r.snapshot()).filter(|r| r.key == key && client.is_none_or(|c| r.client.eq_ignore_ascii_case(c))).collect();
        v.sort_by_key(|r| std::cmp::Reverse(r.started));
        v
    }

    fn find(&self, key: &str, id: &str, client: Option<&str>) -> Option<Arc<Rec>> {
        lock(&self.list).iter().find(|r| {
            let v = lock(&r.view);
            v.key == key && v.id == id && client.is_none_or(|c| v.client.eq_ignore_ascii_case(c))
        }).cloned()
    }

    /// Percorso e nome del file di una registrazione finita.
    pub fn file(&self, key: &str, id: &str, client: Option<&str>) -> Option<(PathBuf, String)> {
        let r = self.find(key, id, client)?;
        let v = r.snapshot();
        (!v.recording).then(|| (r.path.clone(), v.name))
    }

    /// Avvia una registrazione del flusso `viewer` di (chiave, nome, client) (resta accesa finché non
    /// la si ferma, anche se la finestra si chiude).
    pub fn start(self: &Arc<Self>, (key, device, client): (&str, &str, &str), mut viewer: Viewer, exe: &Path, plan: Plan, on_move: impl Fn() + Send + 'static) -> Result<RecView, String> {
        if lock(&self.list).iter().any(|r| r.snapshot().recording && lock(&r.view).key == key && lock(&r.view).client.eq_ignore_ascii_case(client)) {
            return Err(lanusb_core::tr!("stai già registrando questa webcam", "you are already recording this webcam").into());
        }
        // Un flusso compresso nel tempo non si può sfoltire senza ricodificarlo.
        if plan.every.is_some() && viewer.codec() != VideoCodec::Mjpeg {
            return Err(lanusb_core::tr!("time-lapse possibile solo con il video a immagini (MJPEG)", "time-lapse needs an image stream (MJPEG)").into());
        }
        if plan.motion.is_some() && viewer.codec() != VideoCodec::Mjpeg {
            return Err(lanusb_core::tr!("i movimenti si riconoscono solo nel video a immagini (MJPEG)", "movement is only recognised in an image stream (MJPEG)").into());
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| lanusb_core::tr!(format!("cartella delle registrazioni non creata: {e}"), format!("recordings folder not created: {e}")))?;
        self.clean();
        if let Some((_, free)) = crate::storage::space(&self.dir) {
            if free < MIN_FREE * 2 {
                return Err(lanusb_core::tr!("spazio quasi finito sul disco del server", "the server disk is almost full").into());
            }
        }
        let stamp: String = crate::logfile::local_now().chars().take(19).map(|c| if c == ':' { '.' } else { c }).collect();
        let device_file = format!("{}{}", file_safe(device), if plan.every.is_some() {
            " time-lapse"
        } else if plan.motion.is_some() {
            lanusb_core::tr!(" movimenti", " movement")
        } else {
            ""
        });
        let mut name = format!("{device_file} {stamp}.mkv");
        if self.dir.join(&name).exists() {
            name = format!("{device_file} {stamp} {}.mkv", &new_id()[..4]);
        }
        let path = self.dir.join(&name);
        let (exe, codec, out) = (exe.to_path_buf(), viewer.codec(), path.clone());
        let ffmpeg = move |rate: Option<&str>| -> Result<(tokio::process::Child, tokio::process::ChildStdin), String> {
            let mut cmd = tokio::process::Command::new(&exe);
            cmd.args(record_args(codec, rate, &out)).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000);
            crate::supervise::die_with_me(&mut cmd);
            let mut child = cmd.spawn().map_err(|e| lanusb_core::tr!(format!("ffmpeg non parte: {e}"), format!("ffmpeg does not start: {e}")))?;
            crate::supervise::tie_child(&child);
            let stdin = child.stdin.take().ok_or("ffmpeg: stdin")?;
            Ok((child, stdin))
        };
        // Con i movimenti la cadenza si misura prima.
        let ready = if plan.motion.is_none() { Some(ffmpeg(plan.every.map(|_| LAPSE_FPS))?) } else { None };
        let view = RecView { id: new_id(), key: key.into(), device: device.into(), client: client.into(), name, started: unix_now(), seconds: 0.0, bytes: 0, recording: true, every: plan.every, frames: plan.every.map(|_| 0), moves: plan.motion.map(|_| 0), video_secs: None, error: None };
        let (done, _) = tokio::sync::watch::channel(false);
        let rec = Arc::new(Rec { view: Mutex::new(view.clone()), path: path.clone(), begun: Instant::now(), bytes: AtomicU64::new(0), frames: AtomicU64::new(0), moves: Default::default(), rate: AtomicU64::new(25_000), stop: Default::default(), stopping: AtomicBool::new(false), done });
        lock(&self.list).push(rec.clone());
        self.save_index();
        tracing::info!("registrazione {} di {device} per {}: {}", view.id, if client.is_empty() { "il server" } else { client }, path.display());
        let me = self.clone();
        tokio::spawn(async move {
            let mut error: Option<String> = None;
            let mut eye = plan.motion.map(crate::motion::Motion::new);
            // Le immagini prima di un movimento, e fino a quando scrivere.
            let mut before: std::collections::VecDeque<(Instant, crate::video::Frame)> = Default::default();
            let mut held = 0usize;
            let mut until: Option<Instant> = None;
            let (mut child, mut stdin) = match ready {
                Some(r) => r,
                None => {
                    let t0 = Instant::now();
                    let mut seen = 0u32;
                    let mut last = t0;
                    while t0.elapsed() < PROBE && !rec.stopping.load(Ordering::SeqCst) {
                        match tokio::time::timeout(PROBE, viewer.next()).await {
                            Ok(Some(f)) => {
                                if let Some(e) = &mut eye {
                                    e.look(&f.data);
                                }
                                seen += 1;
                                last = Instant::now();
                            }
                            _ => break,
                        }
                    }
                    let fps = (f64::from(seen) / (last - t0).as_secs_f64().max(0.2)).clamp(1.0, 120.0);
                    rec.rate.store((fps * 1000.0) as u64, Ordering::Relaxed);
                    match ffmpeg(Some(&format!("{fps:.3}"))) {
                        Ok(r) => r,
                        Err(e) => {
                            {
                                let mut v = lock(&rec.view);
                                (v.recording, v.error) = (false, Some(e));
                            }
                            rec.stopping.store(true, Ordering::SeqCst);
                            me.save_index();
                            let _ = rec.done.send(true);
                            return;
                        }
                    }
                }
            };
            let mut stderr = child.stderr.take();
            let mut n = 0u64;
            let end = plan.minutes.map(|m| tokio::time::Instant::now() + Duration::from_secs(u64::from(m) * 60));
            let mut due = Instant::now();
            loop {
                tokio::select! {
                    f = viewer.next() => {
                        let Some(f) = f else {
                            error = Some(lanusb_core::tr!("il video della webcam si è interrotto", "the webcam video stopped").into());
                            break;
                        };
                        if let Some(e) = plan.every {
                            if Instant::now() < due {
                                continue;
                            }
                            // Cadenza fissa; dopo un vuoto si riparte da adesso.
                            due = (due + Duration::from_secs_f32(e)).max(Instant::now());
                        }
                        if let Some(eye) = &mut eye {
                            let now = Instant::now();
                            let moved = tokio::task::block_in_place(|| eye.look(&f.data));
                            if eye.bad >= 30 {
                                error = Some(lanusb_core::tr!("le immagini di questa webcam non si leggono: usa la registrazione normale", "the images of this webcam cannot be read: use normal recording").into());
                                break;
                            }
                            if moved {
                                if until.is_none() {
                                    rec.moves.fetch_add(1, Ordering::Relaxed);
                                    on_move();
                                }
                                until = Some(now + AFTER);
                            }
                            if until.is_some_and(|u| now > u) {
                                until = None;
                            }
                            if until.is_none() {
                                held += f.data.len();
                                before.push_back((now, f));
                                while before.front().is_some_and(|(t, _)| now - *t > BEFORE || held > BEFORE_BYTES) {
                                    held -= before.pop_front().map_or(0, |(_, f)| f.data.len());
                                }
                                continue;
                            }
                            // Prima quelle tenute da parte, poi questa.
                            held = 0;
                            let mut broken = None;
                            for (_, b) in before.drain(..) {
                                if let Err(e) = stdin.write_all(&b.data).await {
                                    broken = Some(e);
                                    break;
                                }
                                rec.bytes.fetch_add(b.data.len() as u64, Ordering::Relaxed);
                                rec.frames.fetch_add(1, Ordering::Relaxed);
                            }
                            if let Some(e) = broken {
                                error = Some(lanusb_core::tr!(format!("ffmpeg si è fermato: {e}"), format!("ffmpeg stopped: {e}")));
                                break;
                            }
                        }
                        if let Err(e) = stdin.write_all(&f.data).await {
                            error = Some(lanusb_core::tr!(format!("ffmpeg si è fermato: {e}"), format!("ffmpeg stopped: {e}")));
                            break;
                        }
                        rec.bytes.fetch_add(f.data.len() as u64, Ordering::Relaxed);
                        rec.frames.fetch_add(1, Ordering::Relaxed);
                        n += 1;
                        // Ogni 300 immagini (10-20 s): c'è ancora posto?
                        if n.is_multiple_of(300) {
                            let m = me.clone();
                            let _ = tokio::task::spawn_blocking(move || m.clean()).await;
                            if let Some((_, free)) = crate::storage::space(&me.dir) {
                                if free < MIN_FREE {
                                    error = Some(lanusb_core::tr!("fermata: spazio quasi finito sul disco del server", "stopped: the server disk is almost full").into());
                                    break;
                                }
                            }
                        }
                    }
                    _ = rec.stop.notified() => break,
                    _ = tokio::time::sleep_until(end.unwrap_or_else(tokio::time::Instant::now)), if end.is_some() => break,
                }
            }
            drop(viewer);
            // Fine dell'ingresso: ffmpeg chiude il file come si deve.
            let _ = stdin.shutdown().await;
            drop(stdin);
            let status = tokio::time::timeout(Duration::from_secs(20), child.wait()).await;
            let mut msg = String::new();
            if let Some(mut e) = stderr.take() {
                use tokio::io::AsyncReadExt;
                let mut b = Vec::new();
                let _ = tokio::time::timeout(Duration::from_secs(1), e.read_to_end(&mut b)).await;
                msg = lanusb_core::text::decode(&b).trim().lines().last().unwrap_or_default().to_string();
            }
            match status {
                Ok(Ok(s)) if s.success() => {}
                Ok(Ok(_)) if error.is_none() && !msg.is_empty() => error = Some(format!("ffmpeg: {msg}")),
                Err(_) => {
                    let _ = child.start_kill();
                    error.get_or_insert_with(|| lanusb_core::tr!("ffmpeg non ha chiuso il file", "ffmpeg did not close the file").into());
                }
                _ => {}
            }
            let size = std::fs::metadata(&rec.path).map(|m| m.len()).unwrap_or(0);
            {
                let mut v = lock(&rec.view);
                v.recording = false;
                v.seconds = rec.begun.elapsed().as_secs_f64();
                v.bytes = size;
                if v.every.is_some() {
                    v.frames = Some(rec.frames.load(Ordering::Relaxed));
                }
                rec.moved(&mut v);
                // Nessun movimento: il file è vuoto e ffmpeg si lamenta.
                if v.moves == Some(0) {
                    error = error.filter(|e| !e.starts_with("ffmpeg"));
                }
                v.error = error.clone();
                tracing::info!("registrazione {} finita: {:.0} s, {} byte{}", v.id, v.seconds, size, error.as_deref().map(|e| format!(" ({e})")).unwrap_or_default());
            }
            rec.stopping.store(true, Ordering::SeqCst);
            me.save_index();
            let _ = rec.done.send(true);
        });
        Ok(view)
    }

    /// Ferma la registrazione e aspetta che il file sia chiuso.
    pub async fn stop(&self, key: &str, id: &str, client: Option<&str>) -> Option<RecView> {
        let r = self.find(key, id, client)?;
        let mut done = r.done.subscribe();
        if !*done.borrow() {
            r.stop.notify_one();
            let _ = tokio::time::timeout(Duration::from_secs(25), done.wait_for(|d| *d)).await;
        }
        Some(r.snapshot())
    }

    /// Ferma tutte le registrazioni (spegnimento del server).
    pub async fn stop_all(&self) {
        let all: Vec<(String, String)> = lock(&self.list).iter().map(|r| r.snapshot()).filter(|v| v.recording).map(|v| (v.key, v.id)).collect();
        for (k, id) in all {
            self.stop(&k, &id, None).await;
        }
    }

    /// Cancella una registrazione (fermandola se è in corso).
    pub async fn delete(&self, key: &str, id: &str, client: Option<&str>) -> bool {
        let Some(r) = self.find(key, id, client) else { return false };
        self.stop(key, id, client).await;
        let _ = std::fs::remove_file(&r.path);
        lock(&self.list).retain(|x| !Arc::ptr_eq(x, &r));
        self.save_index();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una scena ferma con due passaggi: nel file restano solo quelli, con i
    /// secondi prima e dopo, alla velocità giusta.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_movement_is_written() {
        let Some(exe) = crate::video::find_ffmpeg() else { return };
        let d = tempfile::tempdir().unwrap();
        let recs = Arc::new(Recordings::new(d.path().join("r")));
        let (push, viewer) = Viewer::fake();
        let hits = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let h2 = hits.clone();
        let still: Vec<Vec<u8>> = (0..5).map(|i| crate::motion::tests::scene(0, None, i)).collect();
        let v = recs.start(("k", "Webcam", "BANCO-1"), viewer, &exe, Plan::default().with_motion(Some(2)), move || { h2.fetch_add(1, Ordering::SeqCst); }).unwrap();
        // 21 secondi a 20 immagini al secondo; si muove a 6 e a 15.
        let t0 = Instant::now();
        let mut n = 0u32;
        while t0.elapsed() < Duration::from_secs(21) {
            let t = t0.elapsed().as_secs_f32();
            let f = if (6.0..7.0).contains(&t) || (15.0..15.8).contains(&t) { crate::motion::tests::scene(0, Some(((t * 60.0) as usize % 500, 100)), n) } else { still[n as usize % 5].clone() };
            push(f);
            n += 1;
            tokio::time::sleep_until((t0 + Duration::from_millis(50) * n).into()).await;
        }
        let r = recs.stop("k", &v.id, Some("BANCO-1")).await.unwrap();
        assert_eq!((r.moves, r.error.clone(), hits.load(Ordering::SeqCst)), (Some(2), None, 2), "{r:?}");
        let secs = r.video_secs.unwrap();
        assert!((12.0..18.5).contains(&secs), "{secs} secondi di video");
        // Il file dura davvero quanto dichiarato.
        let out = std::process::Command::new(&exe).args(["-i"]).arg(d.path().join("r").join(&r.name)).args(["-c", "copy", "-f", "null", "-"]).output().unwrap();
        let text = lanusb_core::text::decode(&out.stderr);
        let long: f64 = text.split("Duration: 00:00:").nth(1).and_then(|x| x.split(',').next()).and_then(|x| x.parse().ok()).unwrap_or_else(|| panic!("{text}"));
        assert!((long - secs).abs() < 0.5, "{long} contro {secs}: {text}");
    }

    #[test]
    fn safe_names_and_args() {
        assert_eq!(file_safe("proCam / e-con: 4K"), "proCam _ e-con_ 4K");
        assert_eq!(file_safe("..."), "webcam");
        let a = record_args(VideoCodec::Mjpeg, None, Path::new("/tmp/x.mkv"));
        assert!(record_args(VideoCodec::Mjpeg, Some(LAPSE_FPS), Path::new("x")).windows(2).any(|w| w == ["-framerate", "30"]));
        assert_eq!(Plan::new(Some(0.0), Some(0)), Plan::default());
        assert_eq!(Plan::new(Some(9e9), Some(5)), Plan { every: Some(3600.0), minutes: Some(5), motion: None });
        assert_eq!(Plan::new(Some(5.0), None).with_motion(Some(9)), Plan { every: None, minutes: None, motion: Some(3) });
        assert!(a.windows(2).any(|w| w == ["-c:v", "copy"]));
        assert!(a.windows(2).any(|w| w == ["-f", "mjpeg"]));
        assert_eq!(a.last().map(String::as_str), Some("/tmp/x.mkv"));
    }

    #[test]
    fn old_recordings_and_half_full_disk() {
        const G: u64 = 1 << 30;
        let now = 100 * 86_400;
        let r = |id: &str, hours_ago: i64, gb: u64, recording: bool| RecView {
            id: id.into(), key: "k".into(), device: "d".into(), client: String::new(), name: format!("{id}.mkv"),
            started: now - hours_ago * 3600, seconds: 60.0, bytes: gb * G, recording, every: None, frames: None, moves: None, video_secs: None, error: None,
        };
        let list = [r("ieri", 24, 5, false), r("vecchia", 31 * 24, 1, false), r("media", 240, 20, false), r("incorso", 40 * 24, 30, true), r("appena", 1, 9, false)];
        let clean = |free: u64| to_clean(&list, Some((100 * G, free * G)), now);
        // 30% pieno: solo quella di 31 giorni (mai quella in corso).
        assert_eq!(clean(70), ["vecchia"]);
        // 60% pieno: tolte «vecchia» e «media» si è già sotto la metà.
        assert_eq!(clean(40), ["vecchia", "media"]);
        // 80% pieno: tutte, tranne quella in corso e quella appena finita.
        assert_eq!(clean(20), ["vecchia", "media", "ieri"]);
        // Disco sconosciuto: conta solo l'età.
        assert_eq!(to_clean(&list, None, now), ["vecchia"]);
        assert!(to_clean(&list[..1], Some((100 * G, 90 * G)), now).is_empty());
    }

    #[test]
    fn cleaning_removes_file_and_index() {
        let dir = std::env::temp_dir().join(format!("lanusb-rec-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = |id: &str, days: i64| RecView {
            id: id.into(), key: "k".into(), device: "d".into(), client: "pc".into(), name: format!("{id}.mkv"),
            started: unix_now() - days * 86_400, seconds: 1.0, bytes: 3, recording: false, every: None, frames: None, moves: None, video_secs: None, error: None,
        };
        // «nuova» è appena finita: resta anche se il disco di prova è pieno.
        let mut new = v("nuova", 0);
        new.started = unix_now();
        for n in ["vecchia", "nuova"] {
            std::fs::write(dir.join(format!("{n}.mkv")), b"abc").unwrap();
        }
        std::fs::write(dir.join("indice.json"), serde_json::to_vec(&[v("vecchia", 31), new]).unwrap()).unwrap();
        let r = Recordings::new(dir.clone());
        assert_eq!(r.clean(), ["vecchia.mkv"]);
        assert!(!dir.join("vecchia.mkv").exists() && dir.join("nuova.mkv").exists());
        let again = Recordings::new(dir.clone()).list("k", None);
        assert_eq!(again.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["nuova"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
