//! **Video in rete**: webcam in AutoShare (e, con lo stesso meccanismo, le
//! finestre delle App remote).
//!
//! * La webcam produce già un flusso **MJPEG**: il principale lo inoltra
//!   così com'è (nessuna ricodifica, costo solo di rete; vedi
//!   `lanusb_core::media`). Se la webcam non lo offre, ffmpeg lo codifica.
//! * **Un solo flusso** per dispositivo, condiviso da tutte le postazioni
//!   che guardano; si ferma da solo 10 s dopo che l'ultima ha smesso.
//! * La cattura usa ffmpeg (DirectShow su Windows, V4L2 su Debian,
//!   AVFoundation su macOS), lanciato come programma separato.

use bytes::Bytes;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast;

/// Separatore delle immagini nella risposta HTTP multipart.
pub const BOUNDARY: &str = "lanusbframe";
const IDLE_STOP: Duration = Duration::from_secs(10);
/// Tempo massimo per la prima immagine dopo l'avvio di ffmpeg.
const FIRST_FRAME: Duration = Duration::from_secs(15);

/// Divide un flusso MJPEG nelle singole immagini JPEG (da FFD8 a FFD9).
/// I byte 0xFF dentro i dati compressi sono sempre seguiti da 0x00, quindi
/// FFD9 indica davvero la fine dell'immagine.
#[derive(Default)]
pub struct MjpegSplitter {
    buf: Vec<u8>,
}

impl MjpegSplitter {
    pub fn push(&mut self, data: &[u8]) -> Vec<Bytes> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(start) = find(&self.buf, &[0xFF, 0xD8], 0) else {
                // Tieni l'ultimo byte: potrebbe essere l'inizio di FFD8.
                let keep = self.buf.last().copied().filter(|b| *b == 0xFF);
                self.buf.clear();
                self.buf.extend(keep);
                break;
            };
            let Some(end) = find(&self.buf, &[0xFF, 0xD9], start + 2) else {
                if start > 0 {
                    self.buf.drain(..start);
                }
                // Protezione: un'immagine non può superare 32 MB.
                if self.buf.len() > 32 * 1024 * 1024 {
                    self.buf.clear();
                }
                break;
            };
            out.push(Bytes::copy_from_slice(&self.buf[start..end + 2]));
            self.buf.drain(..end + 2);
        }
        out
    }
}

fn find(hay: &[u8], needle: &[u8; 2], from: usize) -> Option<usize> {
    if hay.len() < 2 || from >= hay.len() - 1 {
        return None;
    }
    hay[from..].windows(2).position(|w| w == needle).map(|p| p + from)
}

/// Parte multipart di un'immagine.
pub fn multipart_part(jpeg: &[u8]) -> Bytes {
    let mut v = Vec::with_capacity(jpeg.len() + 96);
    v.extend_from_slice(format!("--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", jpeg.len()).as_bytes());
    v.extend_from_slice(jpeg);
    v.extend_from_slice(b"\r\n");
    Bytes::from(v)
}

// ------------------------------------------------------------ sorgenti

/// Da dove arrivano le immagini.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// ffmpeg con questi argomenti (uscita MJPEG su stdout).
    Ffmpeg { exe: PathBuf, args: Vec<String> },
    /// Immagini di prova generate qui (prove e principale finto senza ffmpeg).
    Synthetic { fps: u32 },
}

/// Trova ffmpeg: nel PATH, poi dove lo mette winget per tutto il PC.
pub fn find_ffmpeg() -> Option<PathBuf> {
    let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    // Quello incluso nel pacchetto di LanUSB, accanto al programma.
    if let Some(p) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name))).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for d in std::env::split_paths(&paths) {
            let p = d.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let mut extra: Vec<PathBuf> = Vec::new();
    if cfg!(windows) {
        let pf = std::env::var_os("ProgramFiles").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
        extra.push(pf.join(r"WinGet\Links\ffmpeg.exe"));
        if let Ok(rd) = std::fs::read_dir(pf.join(r"WinGet\Packages")) {
            for e in rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with("Gyan.FFmpeg")) {
                if let Ok(inner) = std::fs::read_dir(e.path()) {
                    extra.extend(inner.flatten().map(|i| i.path().join(r"bin\ffmpeg.exe")));
                }
            }
        }
    } else {
        extra.extend(["/usr/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/opt/homebrew/bin/ffmpeg"].map(PathBuf::from));
    }
    extra.into_iter().find(|p| p.is_file())
}

/// Debian: nodo /dev/videoN di cattura della webcam collegata alla porta `busid`.
pub fn v4l2_node(sys_class: &Path, busid: &str) -> Option<PathBuf> {
    let mut found: Vec<(u32, PathBuf)> = Vec::new();
    for e in std::fs::read_dir(sys_class).ok()?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(n) = name.strip_prefix("video").and_then(|n| n.parse::<u32>().ok()) else { continue };
        let dev = std::fs::canonicalize(e.path().join("device")).unwrap_or_default();
        let dev = dev.to_string_lossy();
        // …/usb1/1-4/1-4:1.0 → interfaccia della porta 1-4.
        if !dev.contains(&format!("/{busid}:")) {
            continue;
        }
        // Un dispositivo crea più nodi: quello di cattura ha indice 0.
        let index = std::fs::read_to_string(e.path().join("index")).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0);
        if index == 0 {
            found.push((n, PathBuf::from(format!("/dev/{name}"))));
        }
    }
    found.sort();
    found.into_iter().next().map(|(_, p)| p)
}

/// Nomi delle videocamere nell'elenco di ffmpeg (DirectShow o AVFoundation).
pub fn parse_camera_list(stderr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_video_section = false;
    for line in stderr.lines() {
        // DirectShow: [dshow @ 0x..] "HD Webcam" (video)
        if line.contains("(video)") {
            if let Some(name) = line.split('"').nth(1) {
                out.push(name.to_string());
            }
            continue;
        }
        // AVFoundation: sezioni "video devices:" / "audio devices:" con "[0] Nome".
        if line.contains("AVFoundation video devices") {
            in_video_section = true;
            continue;
        }
        if line.contains("AVFoundation audio devices") {
            in_video_section = false;
            continue;
        }
        if in_video_section {
            if let Some(rest) = line.rsplit("] [").next().filter(|_| line.contains("] [")) {
                if let Some((_, name)) = rest.split_once("] ") {
                    out.push(name.trim().to_string());
                }
            }
        }
    }
    out
}

/// La videocamera che corrisponde meglio al nome del dispositivo USB.
pub fn pick_camera(cameras: &[String], description: &str) -> Option<String> {
    // La webcam virtuale di LanUSB non è mai quella da catturare (darebbe
    // un'immagine vuota): conta solo se il nome è proprio il suo.
    let own = description.to_lowercase().starts_with(&crate::vcam::NAME.to_lowercase());
    let real: Vec<String> = cameras.iter().filter(|c| own || !c.to_lowercase().starts_with(&crate::vcam::NAME.to_lowercase())).cloned().collect();
    let cameras = &real[..];
    if cameras.len() == 1 {
        return cameras.first().cloned();
    }
    let words: Vec<String> = description.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).map(String::from).collect();
    cameras
        .iter()
        .map(|c| {
            let lc = c.to_lowercase();
            (words.iter().filter(|w| lc.contains(w.as_str())).count(), c)
        })
        .filter(|(n, _)| *n > 0)
        .max_by_key(|(n, _)| *n)
        .map(|(_, c)| c.clone())
}

/// Come catturare la webcam `description` sulla porta `busid`.
pub fn camera_source(description: &str, busid: &str, camera_id: Option<&str>, mock: bool) -> Result<Source, String> {
    let ffmpeg = find_ffmpeg();
    if mock {
        return Ok(match ffmpeg {
            Some(exe) => Source::Ffmpeg { exe, args: ffmpeg_args("lavfi", "testsrc2=size=640x360:rate=15", false) },
            None => Source::Synthetic { fps: 10 },
        });
    }
    let exe = ffmpeg.ok_or(lanusb_core::tr!("ffmpeg non trovato sul server (si installa con LanUSB; su Debian: apt install ffmpeg)", "ffmpeg not found on the server (installed with LanUSB; on Debian: apt install ffmpeg)"))?;
    let list = |format: &str, input: &str| -> Vec<String> {
        // Con un tempo massimo: un driver bloccato non deve fermare tutto.
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(["-hide_banner", "-list_devices", "true", "-f", format, "-i", input]).stdin(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(cmd.output());
        });
        let cams = match rx.recv_timeout(Duration::from_secs(15)) {
            Ok(Ok(o)) => parse_camera_list(&lanusb_core::text::decode(&o.stderr)),
            Ok(Err(e)) => {
                tracing::warn!("elenco videocamere: ffmpeg non parte: {e}");
                Vec::new()
            }
            Err(_) => {
                tracing::warn!("elenco videocamere: ffmpeg non risponde");
                Vec::new()
            }
        };
        tracing::info!("videocamere viste da ffmpeg ({format}): {cams:?}");
        cams
    };
    let no_match = |cams: &[String]| {
        if cams.iter().all(|c| c.to_lowercase().starts_with(&crate::vcam::NAME.to_lowercase())) {
            lanusb_core::tr!(
                "ffmpeg non vede nessuna videocamera su questo PC: controlla che la webcam sia collegata e che la privacy di Windows consenta l'accesso alla fotocamera alle app desktop",
                "ffmpeg sees no camera on this PC: check the webcam is plugged in and Windows privacy lets desktop apps use the camera"
            )
            .to_string()
        } else {
            lanusb_core::tr!(
                format!("nessuna videocamera corrisponde a «{description}» (trovate: {}): scegline una nelle impostazioni del dispositivo", cams.join(", ")),
                format!("no camera matches «{description}» (found: {}): pick one in the device settings", cams.join(", "))
            )
        }
    };
    if cfg!(windows) {
        let name = match camera_id {
            Some(c) => c.to_string(),
            None => {
                let cams = list("dshow", "dummy");
                pick_camera(&cams, description).ok_or_else(|| no_match(&cams))?
            }
        };
        tracing::info!("webcam «{description}»: videocamera DirectShow «{name}»");
        Ok(Source::Ffmpeg { exe, args: ffmpeg_args("dshow", &format!("video={name}"), true) })
    } else if cfg!(target_os = "macos") {
        let cams = list("avfoundation", "");
        let name = match camera_id {
            Some(c) => c.to_string(),
            None => pick_camera(&cams, description).ok_or_else(|| no_match(&cams))?,
        };
        let idx = cams.iter().position(|c| *c == name).map(|i| i.to_string()).unwrap_or(name);
        Ok(Source::Ffmpeg { exe, args: ffmpeg_args("avfoundation", &idx, false) })
    } else {
        let node = match camera_id {
            Some(c) => PathBuf::from(c),
            None => v4l2_node(Path::new("/sys/class/video4linux"), busid).ok_or_else(|| lanusb_core::tr!(format!("nessun /dev/video per la porta {busid}: la webcam è collegata a questo PC?"), format!("no /dev/video for port {busid}: is the webcam plugged into this PC?")))?,
        };
        Ok(Source::Ffmpeg { exe, args: ffmpeg_args("v4l2", &node.to_string_lossy(), true) })
    }
}

/// Argomenti di ffmpeg: si chiede MJPEG alla webcam e lo si copia senza
/// ricodificare; per le sorgenti che non lo danno si codifica.
pub fn ffmpeg_args(format: &str, input: &str, passthrough: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"].map(String::from).to_vec();
    a.extend(["-f".into(), format.into()]);
    if passthrough {
        match format {
            "dshow" => a.extend(["-vcodec".into(), "mjpeg".into(), "-rtbufsize".into(), "64M".into()]),
            "v4l2" => a.extend(["-input_format".into(), "mjpeg".into()]),
            _ => {}
        }
    }
    a.extend(["-i".into(), input.into()]);
    if passthrough {
        a.extend(["-c:v".into(), "copy".into()]);
    } else {
        a.extend(["-c:v".into(), "mjpeg".into(), "-q:v".into(), "5".into()]);
    }
    a.extend(["-f".into(), "mjpeg".into(), "pipe:1".into()]);
    a
}

/// Senza MJPEG dalla webcam: stessi argomenti ma con codifica.
fn encode_fallback(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for (i, a) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if (a == "-input_format" || a == "-vcodec") && args.get(i + 1).map(String::as_str) == Some("mjpeg") {
            skip = true;
            continue;
        }
        if a == "copy" && i > 0 && args[i - 1] == "-c:v" {
            out.extend(["mjpeg".to_string(), "-q:v".into(), "5".into()]);
            continue;
        }
        out.push(a.clone());
    }
    out
}

// --------------------------------------------------------------- flussi

struct Hub {
    /// Tolto quando la cattura si arrende: chi guarda riceve la fine.
    tx: Mutex<Option<broadcast::Sender<Bytes>>>,
    last: Mutex<Option<Bytes>>,
    viewers: AtomicUsize,
    error: Mutex<Option<String>>,
    /// Da fermare subito, senza aspettare [`IDLE_STOP`] (il dispositivo
    /// serve ad altro).
    stop_now: std::sync::atomic::AtomicBool,
}

/// Chi guarda un flusso. Lasciandolo andare si smette di guardare.
pub struct Viewer {
    pub rx: broadcast::Receiver<Bytes>,
    /// Ultima immagine, per mostrare subito qualcosa.
    pub first: Option<Bytes>,
    hub: Arc<Hub>,
}

impl Viewer {
    pub async fn next(&mut self) -> Option<Bytes> {
        if let Some(f) = self.first.take() {
            return Some(f);
        }
        loop {
            match self.rx.recv().await {
                Ok(f) => return Some(f),
                // Rete lenta: si saltano le immagini perse e si va avanti.
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    pub fn error(&self) -> Option<String> {
        self.hub.error.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.hub.viewers.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Flussi attivi del principale, uno per dispositivo (o finestra).
#[derive(Default)]
pub struct VideoHubs {
    hubs: Mutex<HashMap<String, Arc<Hub>>>,
}

impl VideoHubs {
    /// Si aggancia al flusso `key`, avviandolo se serve.
    pub fn watch(self: &Arc<Self>, key: &str, source: impl FnOnce() -> Result<Source, String>) -> Result<Viewer, String> {
        let mut g = self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(h) = g.get(key) {
            if let Some(rx) = h.tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|t| t.subscribe()) {
                h.viewers.fetch_add(1, Ordering::SeqCst);
                return Ok(Viewer { rx, first: h.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(), hub: h.clone() });
            }
        }
        let src = source()?;
        let (tx, rx) = broadcast::channel(8);
        let hub = Arc::new(Hub { tx: Mutex::new(Some(tx)), last: Mutex::new(None), viewers: AtomicUsize::new(1), error: Mutex::new(None), stop_now: Default::default() });
        g.insert(key.to_string(), hub.clone());
        let me = self.clone();
        let k = key.to_string();
        let h2 = hub.clone();
        tokio::spawn(async move {
            produce(&h2, src).await;
            // Fine del flusso per chi guarda ancora (cattura non riuscita).
            h2.tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            let mut hubs = me.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if hubs.get(&k).is_some_and(|h| Arc::ptr_eq(h, &h2)) {
                hubs.remove(&k);
            }
            drop(hubs);
            tracing::info!("flusso video {k} fermato");
        });
        tracing::info!("flusso video {key} avviato");
        Ok(Viewer { rx, first: None, hub })
    }

    /// Il flusso `key` lascia libero il dispositivo: se nessuno guarda più lo
    /// ferma subito e aspetta (fino a 4 s) che sia chiuso; se qualcuno guarda,
    /// Err con quante postazioni.
    pub async fn free(&self, key: &str) -> Result<(), usize> {
        let hub = self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(key).cloned();
        let Some(h) = hub else { return Ok(()) };
        let n = h.viewers.load(Ordering::SeqCst);
        if n > 0 {
            return Err(n);
        }
        h.stop_now.store(true, Ordering::SeqCst);
        for _ in 0..40 {
            if !self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(key).is_some_and(|x| Arc::ptr_eq(x, &h)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }

    /// Postazioni che guardano ora ogni flusso.
    pub fn viewers(&self) -> Vec<(String, usize)> {
        self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().map(|(k, h)| (k.clone(), h.viewers.load(Ordering::SeqCst))).collect()
    }
}

/// Produce immagini finché qualcuno guarda.
async fn produce(hub: &Hub, src: Source) {
    let mut idle_since: Option<std::time::Instant> = None;
    let mut failures = 0u32;
    let mut current = src;
    let mut tried_fallback = false;
    loop {
        let started = std::time::Instant::now();
        let r = match &current {
            Source::Synthetic { fps } => synthetic(hub, *fps, &mut idle_since).await,
            Source::Ffmpeg { exe, args } => run_ffmpeg(hub, exe, args, &mut idle_since).await,
        };
        match r {
            Ok(()) => return, // nessuno guarda più
            Err(e) => {
                tracing::warn!("cattura video: {e}");
                *hub.error.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(e);
                // La webcam non dà MJPEG: si riprova codificando.
                if let Source::Ffmpeg { exe, args } = &current {
                    if !tried_fallback && started.elapsed() < Duration::from_secs(5) && args.iter().any(|a| a == "copy") {
                        tried_fallback = true;
                        current = Source::Ffmpeg { exe: exe.clone(), args: encode_fallback(args) };
                        continue;
                    }
                }
                failures += 1;
                if failures >= 5 || hub.viewers.load(Ordering::SeqCst) == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

/// Nessuno guarda da più di 10 s?
fn should_stop(hub: &Hub, idle_since: &mut Option<std::time::Instant>) -> bool {
    if hub.stop_now.load(Ordering::SeqCst) {
        return true;
    }
    if hub.viewers.load(Ordering::SeqCst) > 0 {
        *idle_since = None;
        return false;
    }
    let t = idle_since.get_or_insert_with(std::time::Instant::now);
    t.elapsed() >= IDLE_STOP
}

fn publish(hub: &Hub, frame: Bytes) {
    *hub.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(frame.clone());
    *hub.error.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    if let Some(tx) = hub.tx.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
        let _ = tx.send(frame);
    }
}

async fn run_ffmpeg(hub: &Hub, exe: &Path, args: &[String], idle_since: &mut Option<std::time::Instant>) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        // Niente finestra nera per ffmpeg.
        cmd.creation_flags(0x0800_0000);
    }
    tracing::info!("cattura video: {} {}", exe.display(), args.join(" "));
    crate::supervise::die_with_me(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| lanusb_core::tr!(format!("ffmpeg non parte: {e}"), format!("ffmpeg does not start: {e}")))?;
    crate::supervise::tie_child(&child);
    let started = std::time::Instant::now();
    let mut out = child.stdout.take().expect("stdout");
    let mut err = child.stderr.take().expect("stderr");
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s).await;
        s
    });
    let mut split = MjpegSplitter::default();
    let mut buf = vec![0u8; 256 * 1024];
    let mut frames = 0u64;
    loop {
        if should_stop(hub, idle_since) {
            let _ = child.kill().await;
            return Ok(());
        }
        match tokio::time::timeout(Duration::from_secs(1), out.read(&mut buf)).await {
            Err(_) if frames == 0 && started.elapsed() > FIRST_FRAME => {
                let _ = child.kill().await;
                let msg = err_task.await.unwrap_or_default();
                tracing::warn!("cattura video: nessuna immagine in {} s; ffmpeg dice: {}", FIRST_FRAME.as_secs(), msg.trim());
                let msg = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                return Err(lanusb_core::tr!(format!("il dispositivo non manda immagini (forse è usato da un altro programma) {msg}"), format!("the device sends no images (maybe another program uses it) {msg}")));
            }
            Err(_) => continue, // nessun dato per ora: si ricontrolla chi guarda
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                for f in split.push(&buf[..n]) {
                    frames += 1;
                    publish(hub, f);
                }
            }
            Ok(Err(e)) => return Err(lanusb_core::tr!(format!("lettura dal video: {e}"), format!("reading from the video: {e}"))),
        }
    }
    let _ = child.wait().await;
    let msg = err_task.await.unwrap_or_default();
    if !msg.trim().is_empty() {
        tracing::warn!("cattura video terminata dopo {frames} immagini; ffmpeg dice: {}", msg.trim());
    }
    let msg = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    Err(if frames == 0 { lanusb_core::tr!(format!("il dispositivo non dà immagini: {msg}"), format!("the device gives no images: {msg}")) } else { lanusb_core::tr!(format!("cattura interrotta: {msg}"), format!("capture interrupted: {msg}")) })
}

/// Immagini di prova (JPEG minimo valido con un contatore nei commenti): servono a provare il trasporto senza webcam né ffmpeg.
async fn synthetic(hub: &Hub, fps: u32, idle_since: &mut Option<std::time::Instant>) -> Result<(), String> {
    let mut n = 0u64;
    let period = Duration::from_millis(1000 / fps.max(1) as u64);
    loop {
        if should_stop(hub, idle_since) {
            return Ok(());
        }
        n += 1;
        publish(hub, test_jpeg(n));
        tokio::time::sleep(period).await;
    }
}

/// JPEG valido 16×16 (blu LanUSB) con il numero `n` in un commento.
pub fn test_jpeg(n: u64) -> Bytes {
    // Immagine 16×16 a tinta unita, codificata una volta.
    const BODY: &[u8] = &[
        0xFF, 0xDB, 0x00, 0x43, 0x00, 0x08, 0x10, 0x10, 0x13, 0x10, 0x13, 0x16, 0x16, 0x16, 0x16, 0x16, 0x16, 0x1A, 0x18, 0x1A, 0x1B, 0x1B, 0x1B, 0x1A,
        0x1A, 0x1A, 0x1A, 0x1B, 0x1B, 0x1B, 0x1D, 0x1D, 0x1D, 0x22, 0x22, 0x22, 0x1D, 0x1D, 0x1D, 0x1B, 0x1B, 0x1D, 0x1D, 0x20, 0x20, 0x22, 0x22, 0x25,
        0x26, 0x25, 0x23, 0x23, 0x22, 0x23, 0x26, 0x26, 0x28, 0x28, 0x28, 0x30, 0x30, 0x2E, 0x2E, 0x38, 0x38, 0x3A, 0x45, 0x45, 0x53, 0xFF, 0xC4, 0x00,
        0x4C, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x01, 0x01, 0x01, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x06, 0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x10, 0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x00, 0x03, 0x11, 0x00, 0xFF, 0xDA,
        0x00, 0x0C, 0x03, 0x01, 0x00, 0x02, 0x11, 0x03, 0x11, 0x00, 0x3F, 0x00, 0x88, 0x02, 0x90, 0x0B, 0xFF, 0xD9,
    ];
    let comment = format!("lanusb-test-frame {n}");
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xFE];
    v.extend_from_slice(&((comment.len() + 2) as u16).to_be_bytes());
    v.extend_from_slice(comment.as_bytes());
    v.extend_from_slice(BODY);
    Bytes::from(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_mjpeg() {
        let a = test_jpeg(1);
        let b = test_jpeg(2);
        let mut stream = b"--x\r\n\r\n".to_vec();
        stream.extend_from_slice(&a);
        stream.extend_from_slice(b"\r\n--x\r\n\r\n");
        stream.extend_from_slice(&b);
        let mut s = MjpegSplitter::default();
        let mut got = Vec::new();
        // A pezzi piccoli, come arriva dalla rete.
        for chunk in stream.chunks(7) {
            got.extend(s.push(chunk));
        }
        assert_eq!(got, vec![a, b]);
    }

    #[test]
    fn test_frame_is_a_real_jpeg() {
        // Lo decodifica ffmpeg, se c'è.
        let Some(ff) = find_ffmpeg() else { return };
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("f.jpg");
        std::fs::write(&p, test_jpeg(7)).unwrap();
        let out = std::process::Command::new(ff).args(["-v", "error", "-i"]).arg(&p).args(["-f", "null", "-"]).output().unwrap();
        assert!(out.status.success() && out.stderr.is_empty(), "{}", lanusb_core::text::decode(&out.stderr));
    }

    #[test]
    fn camera_lists() {
        let dshow = "[dshow @ 000001] \"Integrated Camera\" (video)\n[dshow @ 000001]   Alternative name \"@device_pnp\"\n[dshow @ 000001] \"Microfono\" (audio)\n[in#0 @ 01] \"Futudent FDC\" (video)\n";
        let l = parse_camera_list(dshow);
        assert_eq!(l, vec!["Integrated Camera".to_string(), "Futudent FDC".to_string()]);
        assert_eq!(pick_camera(&l, "Futudent Camera").as_deref(), Some("Futudent FDC"));
        assert_eq!(pick_camera(&l, "Altro").as_deref(), None);
        let avf = "[AVFoundation indev @ 0x1] AVFoundation video devices:\n[AVFoundation indev @ 0x1] [0] FaceTime HD Camera\n[AVFoundation indev @ 0x1] [1] Capture screen 0\n[AVFoundation indev @ 0x1] AVFoundation audio devices:\n[AVFoundation indev @ 0x1] [0] Microfono\n";
        assert_eq!(parse_camera_list(avf), vec!["FaceTime HD Camera".to_string(), "Capture screen 0".to_string()]);
    }

    #[test]
    fn ffmpeg_arguments() {
        let a = ffmpeg_args("v4l2", "/dev/video0", true).join(" ");
        assert!(a.contains("-f v4l2 -input_format mjpeg -i /dev/video0 -c:v copy -f mjpeg pipe:1"));
        let f = encode_fallback(&ffmpeg_args("v4l2", "/dev/video0", true)).join(" ");
        assert!(f.contains("-f v4l2 -i /dev/video0 -c:v mjpeg -q:v 5"));
        let d = ffmpeg_args("dshow", "video=HD Webcam", true).join(" ");
        assert!(d.contains("-vcodec mjpeg"));
    }

    #[test]
    fn finds_v4l2_node() {
        let d = tempfile::tempdir().unwrap();
        let class = d.path().join("class");
        let devs = d.path().join("devices/usb1/1-4/1-4:1.0");
        std::fs::create_dir_all(&devs).unwrap();
        for (n, idx) in [("video2", "0"), ("video3", "1")] {
            let v = class.join(n);
            std::fs::create_dir_all(&v).unwrap();
            std::fs::write(v.join("index"), idx).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(&devs, v.join("device")).unwrap();
        }
        if cfg!(unix) {
            assert_eq!(v4l2_node(&class, "1-4"), Some(PathBuf::from("/dev/video2")));
            assert_eq!(v4l2_node(&class, "1-5"), None);
        }
    }

    #[tokio::test]
    async fn hub_shares_one_stream() {
        let hubs = Arc::new(VideoHubs::default());
        let mut started = 0;
        let mut a = hubs.watch("cam", || {
            started += 1;
            Ok(Source::Synthetic { fps: 50 })
        })
        .unwrap();
        let mut b = hubs.watch("cam", || panic!("già avviato")).unwrap();
        assert_eq!(started, 1);
        let fa = a.next().await.unwrap();
        let fb = b.next().await.unwrap();
        assert!(fa.starts_with(&[0xFF, 0xD8]) && fb.starts_with(&[0xFF, 0xD8]));
        assert_eq!(hubs.viewers(), vec![("cam".to_string(), 2)]);
        drop(a);
        assert_eq!(hubs.viewers(), vec![("cam".to_string(), 1)]);
    }
}
