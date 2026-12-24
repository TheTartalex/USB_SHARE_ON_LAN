//! **Audio in rete** sul principale: un ffmpeg per ingresso cattura il
//! microfono (o la scheda audio, o la parte audio di una scheda di
//! acquisizione) e i blocchi PCM vanno a tutte le postazioni che ascoltano.
//! Vedi docs/AUDIO.md.

use bytes::Bytes;
use lanusb_core::audio::{self as core, AudioFormat};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast;

/// Senza nessuno che ascolta, la cattura si ferma dopo questo tempo.
const IDLE_STOP: Duration = Duration::from_secs(10);
/// Primo suono entro questo tempo, altrimenti l'ingresso non funziona.
const FIRST_AUDIO: Duration = Duration::from_secs(10);
/// Durata di un blocco inviato.
pub const CHUNK_MS: u32 = 20;

/// Da dove viene il suono.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// ffmpeg con questi argomenti (uscita PCM grezza su stdout).
    Ffmpeg { exe: PathBuf, args: Vec<String> },
    /// Tono di prova generato qui (principale finto senza ffmpeg).
    Sine { hz: f32 },
    /// Campioni da fuori (microfono di un telefono dalla pagina web):
    /// PCM 16 bit mono a `rate` Hz, convertiti nel formato chiesto.
    External { feed: crate::video::Feed, rate: u32 },
}

/// Argomenti di ffmpeg: cattura `input` con il formato `fmt` di ffmpeg e
/// restituisce PCM `out` su stdout, con il minimo ritardo.
pub fn capture_args(format: &str, input: &str, out: &AudioFormat) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-fflags", "nobuffer", "-flags", "low_delay"].iter().map(|s| s.to_string()).collect();
    match format {
        // Blocchi di DirectShow da 20 ms (il predefinito è 500 ms).
        "dshow" => a.extend(["-audio_buffer_size", "20"].map(String::from)),
        "lavfi" => a.push("-re".into()),
        _ => {}
    }
    a.extend(["-thread_queue_size", "64", "-f", format, "-i", input].map(String::from));
    a.extend(["-vn", "-ac", &out.channels.to_string(), "-ar", &out.rate.to_string(), "-f", out.ffmpeg_format(), "-flush_packets", "1", "pipe:1"].map(String::from));
    a
}

/// Come catturare l'ingresso del dispositivo `description` sulla porta
/// `busid` (`audio_id`: impostazione del dispositivo).
pub fn audio_source(description: &str, busid: &str, audio_id: Option<&str>, mock: bool, out: &AudioFormat) -> Result<Source, String> {
    let ffmpeg = crate::video::find_ffmpeg();
    if mock {
        return Ok(match ffmpeg {
            Some(exe) => Source::Ffmpeg { exe, args: capture_args("lavfi", &format!("sine=frequency=440:sample_rate={}", out.rate), out) },
            None => Source::Sine { hz: 440.0 },
        });
    }
    let exe = ffmpeg.ok_or(lanusb_core::tr!("ffmpeg non trovato sul server (si installa con LanUSB; su Debian: apt install ffmpeg)", "ffmpeg not found on the server (installed with LanUSB; on Debian: apt install ffmpeg)"))?;
    let no_match = |inputs: &[String]| {
        if inputs.iter().all(|n| core::is_own_virtual(n)) {
            lanusb_core::tr!(
                "ffmpeg non vede nessun microfono su questo PC: controlla che il dispositivo sia collegato e che la privacy di Windows consenta l'accesso al microfono alle app desktop",
                "ffmpeg sees no microphone on this PC: check the device is plugged in and Windows privacy lets desktop apps use the microphone"
            )
            .to_string()
        } else {
            lanusb_core::tr!(
                format!("nessun ingresso audio corrisponde a «{description}» (trovati: {}): scegline uno nelle impostazioni del dispositivo", inputs.join(", ")),
                format!("no audio input matches «{description}» (found: {}): pick one in the device settings", inputs.join(", "))
            )
        }
    };
    if cfg!(windows) {
        let me = |inputs: &[String]| match audio_id {
            Some(n) => inputs.iter().any(|x| x == n).then(|| n.to_string()),
            None => core::pick_input(inputs, description),
        };
        let inputs = list_inputs(&exe, "dshow", "dummy");
        let args = |name: &str| capture_args("dshow", &format!("audio={name}"), out);
        if let Some(name) = me(&inputs) {
            tracing::info!("audio «{description}»: ingresso DirectShow «{name}»");
            return Ok(Source::Ffmpeg { args: args(&name), exe });
        }
        // Il servizio non lo vede: dalla sessione dell'utente collegato.
        if let Some((name, (e, a))) = me(&user_inputs(&exe)).and_then(|n| crate::usersession::wrap(&exe, &args(&n)).map(|w| (n, w))) {
            tracing::info!("audio «{description}»: ingresso DirectShow «{name}», dalla sessione dell'utente");
            return Ok(Source::Ffmpeg { args: a, exe: e });
        }
        match audio_id {
            // Scelto a mano: si prova comunque.
            Some(n) => Ok(Source::Ffmpeg { args: args(n), exe }),
            None => Err(no_match(&inputs)),
        }
    } else if cfg!(target_os = "macos") {
        let inputs = list_inputs(&exe, "avfoundation", "");
        let name = match audio_id {
            Some(n) => n.to_string(),
            None => core::pick_input(&inputs, description).ok_or_else(|| no_match(&inputs))?,
        };
        let idx = inputs.iter().position(|n| *n == name).map(|i| i.to_string()).unwrap_or(name);
        Ok(Source::Ffmpeg { args: capture_args("avfoundation", &format!(":{idx}"), out), exe })
    } else {
        let device = match audio_id {
            Some(n) => n.to_string(),
            // «plughw» converte canali e frequenza se l'ingresso non li ha.
            None => core::alsa_card(Path::new("/sys/class/sound"), busid)
                .map(|n| format!("plughw:{n},0"))
                .ok_or_else(|| lanusb_core::tr!(format!("nessuna scheda audio ALSA per la porta {busid}: il dispositivo è collegato a questo PC?"), format!("no ALSA sound card for port {busid}: is the device plugged into this PC?")))?,
        };
        tracing::info!("audio «{description}»: ingresso ALSA «{device}»");
        Ok(Source::Ffmpeg { args: capture_args("alsa", &device, out), exe })
    }
}

/// Ingressi audio visti da ffmpeg con il formato `format`.
pub fn list_inputs(exe: &Path, format: &str, input: &str) -> Vec<String> {
    let inputs = core::parse_audio_list(&crate::video::ffmpeg_stderr(exe, &["-hide_banner", "-list_devices", "true", "-f", format, "-i", input]));
    tracing::info!("ingressi audio visti da ffmpeg ({format}): {inputs:?}");
    inputs
}

/// Come `list_inputs`, con l'accesso dell'utente collegato (Windows).
fn user_inputs(exe: &Path) -> Vec<String> {
    let args = ["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"].map(String::from);
    let Some((e, a)) = crate::usersession::wrap(exe, &args) else { return Vec::new() };
    let l = core::parse_audio_list(&crate::video::ffmpeg_stderr(&e, &a.iter().map(String::as_str).collect::<Vec<_>>()));
    tracing::info!("ingressi audio visti dalla sessione dell'utente: {l:?}");
    l
}

/// Ingressi audio del principale, per le impostazioni del dispositivo.
pub fn system_inputs() -> Vec<String> {
    let Some(exe) = crate::video::find_ffmpeg() else { return Vec::new() };
    if cfg!(windows) {
        let l = list_inputs(&exe, "dshow", "dummy");
        if l.is_empty() { user_inputs(&exe) } else { l }
    } else if cfg!(target_os = "macos") {
        list_inputs(&exe, "avfoundation", "")
    } else {
        // Debian: le schede ALSA (/proc/asound/cards: « 2 [USB  ]: USB-Audio - Scarlett 2i2 USB»).
        std::fs::read_to_string("/proc/asound/cards")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (n, rest) = l.trim_start().split_once(' ')?;
                let n: u32 = n.parse().ok()?;
                let name = rest.rsplit_once(" - ").map(|x| x.1).unwrap_or(rest).trim();
                Some(format!("plughw:{n},0 ({name})"))
            })
            .collect()
    }
}

struct Hub {
    format: AudioFormat,
    /// Tolto quando la cattura si arrende: chi ascolta riceve la fine.
    tx: Mutex<Option<broadcast::Sender<Bytes>>>,
    listeners: AtomicUsize,
    chunks: AtomicU64,
    error: Mutex<Option<String>>,
    stop_now: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Chi ascolta un ingresso. Lasciandolo andare si smette di ascoltare.
pub struct Listener {
    rx: broadcast::Receiver<Bytes>,
    hub: Arc<Hub>,
    /// Blocchi saltati perché la rete non ce la faceva.
    pub skipped: u64,
}

impl Listener {
    /// Il prossimo blocco (None: la cattura è finita). Se la postazione
    /// resta indietro si saltano i blocchi vecchi: meglio un salto che un
    /// ritardo che cresce.
    pub async fn next(&mut self) -> Option<Bytes> {
        loop {
            match self.rx.recv().await {
                Ok(b) => return Some(b),
                Err(broadcast::error::RecvError::Lagged(n)) => {
                    self.skipped += n;
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    pub fn format(&self) -> AudioFormat {
        self.hub.format
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.hub.error).clone()
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.hub.listeners.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Catture audio attive del principale (una per ingresso e formato).
#[derive(Default)]
pub struct AudioHubs {
    hubs: Mutex<HashMap<String, Arc<Hub>>>,
}

/// Nome del flusso: dispositivo e formato.
fn hub_key(key: &str, f: &AudioFormat) -> String {
    format!("{key}@{}x{}x{}", f.rate, f.channels, f.bits)
}

impl AudioHubs {
    /// Si aggancia all'ingresso `key` nel formato `format`, avviandolo se serve.
    pub fn listen(self: &Arc<Self>, key: &str, format: AudioFormat, source: impl FnOnce() -> Result<Source, String>) -> Result<Listener, String> {
        let hk = hub_key(key, &format);
        let mut g = lock(&self.hubs);
        if let Some(h) = g.get(&hk) {
            if let Some(rx) = lock(&h.tx).as_ref().map(|t| t.subscribe()) {
                h.listeners.fetch_add(1, Ordering::SeqCst);
                return Ok(Listener { rx, hub: h.clone(), skipped: 0 });
            }
        }
        let src = source()?;
        // 50 blocchi da 20 ms: un secondo di margine prima di saltare.
        let (tx, rx) = broadcast::channel(50);
        let hub = Arc::new(Hub { format, tx: Mutex::new(Some(tx)), listeners: AtomicUsize::new(1), chunks: AtomicU64::new(0), error: Mutex::new(None), stop_now: AtomicBool::new(false) });
        g.insert(hk.clone(), hub.clone());
        drop(g);
        let me = self.clone();
        let h2 = hub.clone();
        tokio::spawn(async move {
            produce(&h2, src).await;
            lock(&h2.tx).take();
            let mut hubs = lock(&me.hubs);
            if hubs.get(&hk).is_some_and(|h| Arc::ptr_eq(h, &h2)) {
                hubs.remove(&hk);
            }
            drop(hubs);
            tracing::info!("audio {hk} fermato");
        });
        tracing::info!("audio {key} avviato ({} Hz, {} canali, {} bit)", format.rate, format.channels, format.bits);
        Ok(Listener { rx, hub, skipped: 0 })
    }

    /// Il dispositivo `key` serve ad altro (USB fisico): ferma le sue catture
    /// se nessuno ascolta; altrimenti Err con quante postazioni ascoltano.
    pub async fn free(&self, key: &str) -> Result<(), usize> {
        let prefix = format!("{key}@");
        let hubs: Vec<(String, Arc<Hub>)> = lock(&self.hubs).iter().filter(|(k, _)| k.starts_with(&prefix)).map(|(k, h)| (k.clone(), h.clone())).collect();
        let n: usize = hubs.iter().map(|(_, h)| h.listeners.load(Ordering::SeqCst)).sum();
        if n > 0 {
            return Err(n);
        }
        for (k, h) in hubs {
            h.stop_now.store(true, Ordering::SeqCst);
            for _ in 0..40 {
                if !lock(&self.hubs).get(&k).is_some_and(|x| Arc::ptr_eq(x, &h)) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
        Ok(())
    }

    /// Postazioni che ascoltano ora ogni dispositivo.
    pub fn listeners(&self) -> Vec<(String, usize)> {
        let mut m: HashMap<String, usize> = HashMap::new();
        for (k, h) in lock(&self.hubs).iter() {
            let dev = k.rsplit_once('@').map(|x| x.0).unwrap_or(k).to_string();
            *m.entry(dev).or_default() += h.listeners.load(Ordering::SeqCst);
        }
        m.into_iter().collect()
    }

    /// Ultimo errore della cattura del dispositivo `key`, se c'è.
    pub fn error(&self, key: &str) -> Option<String> {
        let prefix = format!("{key}@");
        lock(&self.hubs).iter().filter(|(k, _)| k.starts_with(&prefix)).find_map(|(_, h)| lock(&h.error).clone())
    }
}

/// Cattura finché qualcuno ascolta (riprova se l'ingresso si interrompe).
async fn produce(hub: &Hub, src: Source) {
    let mut idle_since: Option<Instant> = None;
    let mut failures = 0u32;
    loop {
        let r = match &src {
            Source::Sine { hz } => sine(hub, *hz, &mut idle_since).await,
            Source::Ffmpeg { exe, args } => run_ffmpeg(hub, exe, args, &mut idle_since).await,
            Source::External { feed, rate } => {
                if let Some(rx) = feed.subscribe() {
                    external(hub, rx, *rate, &mut idle_since).await;
                }
                return;
            }
        };
        match r {
            Ok(()) => return,
            Err(e) => {
                tracing::warn!("cattura audio: {e}");
                *lock(&hub.error) = Some(e);
                failures += 1;
                if failures >= 5 || hub.listeners.load(Ordering::SeqCst) == 0 {
                    return;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    }
}

fn should_stop(hub: &Hub, idle_since: &mut Option<Instant>) -> bool {
    if hub.stop_now.load(Ordering::SeqCst) {
        return true;
    }
    if hub.listeners.load(Ordering::SeqCst) > 0 {
        *idle_since = None;
        return false;
    }
    idle_since.get_or_insert_with(Instant::now).elapsed() >= IDLE_STOP
}

fn publish(hub: &Hub, chunk: Bytes) {
    if hub.chunks.fetch_add(1, Ordering::Relaxed) == 0 {
        *lock(&hub.error) = None;
    }
    if let Some(tx) = lock(&hub.tx).as_ref() {
        let _ = tx.send(chunk);
    }
}

/// Divide un flusso PCM in blocchi interi di `size` byte.
#[derive(Default)]
pub struct Chunker {
    buf: Vec<u8>,
}

impl Chunker {
    pub fn push(&mut self, data: &[u8], size: usize) -> Vec<Bytes> {
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        while self.buf.len() >= size {
            let rest = self.buf.split_off(size);
            out.push(Bytes::from(std::mem::replace(&mut self.buf, rest)));
        }
        out
    }
}

async fn run_ffmpeg(hub: &Hub, exe: &Path, args: &[String], idle_since: &mut Option<Instant>) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    tracing::info!("audio: {} {}", exe.display(), args.join(" "));
    crate::supervise::die_with_me(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| lanusb_core::tr!(format!("ffmpeg non parte: {e}"), format!("ffmpeg does not start: {e}")))?;
    crate::supervise::tie_child(&child);
    let started = Instant::now();
    let mut out = child.stdout.take().expect("stdout");
    let mut err = child.stderr.take().expect("stderr");
    let err_task = tokio::spawn(async move {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s).await;
        s
    });
    let size = hub.format.bytes_for_ms(CHUNK_MS);
    let mut chunker = Chunker::default();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        if should_stop(hub, idle_since) {
            let _ = child.kill().await;
            return Ok(());
        }
        match tokio::time::timeout(Duration::from_secs(1), out.read(&mut buf)).await {
            Err(_) if got == 0 && started.elapsed() > FIRST_AUDIO => {
                let _ = child.kill().await;
                let msg = last_line(&err_task.await.unwrap_or_default());
                return Err(lanusb_core::tr!(format!("l'ingresso non manda suono (forse è usato da un altro programma) {msg}"), format!("the input sends no sound (maybe another program uses it) {msg}")));
            }
            Err(_) => continue,
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                got += n as u64;
                for c in chunker.push(&buf[..n], size) {
                    publish(hub, c);
                }
            }
            Ok(Err(e)) => return Err(lanusb_core::tr!(format!("lettura dall'audio: {e}"), format!("reading from the audio: {e}"))),
        }
    }
    let _ = child.wait().await;
    let msg = last_line(&err_task.await.unwrap_or_default());
    Err(if got == 0 { lanusb_core::tr!(format!("l'ingresso non dà suono: {msg}"), format!("the input gives no sound: {msg}")) } else { lanusb_core::tr!(format!("cattura audio interrotta: {msg}"), format!("audio capture interrupted: {msg}")) })
}

fn last_line(s: &str) -> String {
    s.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string()
}

/// Blocchi di un tono `hz`, al ritmo giusto.
pub fn sine_chunk(f: &AudioFormat, hz: f32, start: u64) -> Bytes {
    let frames = f.rate as usize * CHUNK_MS as usize / 1000;
    let mut v = Vec::with_capacity(frames * f.frame_bytes());
    for i in 0..frames {
        let t = (start + i as u64) as f32 / f.rate as f32;
        let s = (t * hz * std::f32::consts::TAU).sin() * 0.25;
        for _ in 0..f.channels {
            if f.bits == 24 {
                let x = (s * 8_388_607.0) as i32;
                v.extend_from_slice(&x.to_le_bytes()[..3]);
            } else {
                v.extend_from_slice(&((s * 32_767.0) as i16).to_le_bytes());
            }
        }
    }
    Bytes::from(v)
}

/// Converte PCM 16 bit mono a `rate` Hz nel formato `f` (frequenza con
/// interpolazione lineare, canali duplicati, 16 o 24 bit). `pos` tiene la
/// posizione frazionaria tra un blocco e l'altro.
pub struct Resampler {
    rate: u32,
    pos: f64,
    last: f32,
}

impl Resampler {
    pub fn new(rate: u32) -> Self {
        Self { rate: rate.max(1), pos: 0.0, last: 0.0 }
    }

    pub fn convert(&mut self, pcm: &[u8], f: &AudioFormat) -> Vec<u8> {
        let input: Vec<f32> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c) as f32 / 32768.0).collect();
        let step = self.rate as f64 / f.rate.max(1) as f64;
        let mut out = Vec::with_capacity((input.len() as f64 / step) as usize * f.frame_bytes() + 8);
        // Campione «-1» = l'ultimo del blocco prima.
        let at = |i: isize, last: f32| if i < 0 { last } else { input[i as usize] };
        while self.pos < input.len() as f64 - 1.0 + 1.0 {
            let i = self.pos.floor() as isize - 1;
            let frac = (self.pos - self.pos.floor()) as f32;
            let a = at(i, self.last);
            let b = at(i + 1, self.last);
            let x = a + (b - a) * frac;
            for _ in 0..f.channels {
                if f.bits == 24 {
                    let v = (x.clamp(-1.0, 1.0) * 8_388_607.0) as i32;
                    out.extend_from_slice(&v.to_le_bytes()[..3]);
                } else {
                    out.extend_from_slice(&((x.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes());
                }
            }
            self.pos += step;
        }
        self.pos -= input.len() as f64;
        if let Some(l) = input.last() {
            self.last = *l;
        }
        out
    }
}

/// Campioni da fuori finché arrivano e qualcuno ascolta.
async fn external(hub: &Hub, mut rx: broadcast::Receiver<Bytes>, rate: u32, idle_since: &mut Option<Instant>) {
    let f = hub.format;
    let mut rs = Resampler::new(rate);
    let mut chunker = Chunker::default();
    let size = f.bytes_for_ms(CHUNK_MS);
    loop {
        if should_stop(hub, idle_since) {
            return;
        }
        match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            Ok(Ok(pcm)) => {
                for c in chunker.push(&rs.convert(&pcm, &f), size) {
                    publish(hub, c);
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(broadcast::error::RecvError::Closed)) => return,
            Err(_) => {}
        }
    }
}

async fn sine(hub: &Hub, hz: f32, idle_since: &mut Option<Instant>) -> Result<(), String> {
    let f = hub.format;
    let frames = (f.rate * CHUNK_MS / 1000) as u64;
    let mut tick = tokio::time::interval(Duration::from_millis(CHUNK_MS as u64));
    let mut pos = 0u64;
    loop {
        tick.tick().await;
        if should_stop(hub, idle_since) {
            return Ok(());
        }
        publish(hub, sine_chunk(&f, hz, pos));
        pos += frames;
    }
}

#[cfg(test)]
mod resample_tests {
    use super::*;

    #[test]
    fn mono_16k_to_stereo_48k() {
        let mut r = Resampler::new(16_000);
        let f = AudioFormat { rate: 48_000, channels: 2, bits: 16 };
        // 20 ms a 16 kHz = 320 campioni → 960 campioni stereo a 48 kHz.
        let pcm: Vec<u8> = (0..320).flat_map(|i| ((i * 50) as i16).to_le_bytes()).collect();
        let mut total = 0;
        for _ in 0..10 {
            total += r.convert(&pcm, &f).len();
        }
        let frames = total / f.frame_bytes();
        assert!((9590..=9610).contains(&frames), "{frames}");
        // Stessa frequenza: un campione dentro, uno fuori.
        let mut same = Resampler::new(48_000);
        let g = AudioFormat { rate: 48_000, channels: 1, bits: 16 };
        assert_eq!(same.convert(&pcm, &g).len(), pcm.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunker_keeps_whole_blocks() {
        let mut c = Chunker::default();
        assert!(c.push(&[0; 100], 192).is_empty());
        let out = c.push(&[1; 400], 192);
        assert_eq!(out.len(), 2);
        assert!(out.iter().all(|b| b.len() == 192));
        assert_eq!(c.buf.len(), 500 - 384);
    }

    #[test]
    fn args_for_each_system() {
        let f = AudioFormat::default();
        let a = capture_args("dshow", "audio=Microfono (Shure MV7)", &f);
        assert!(a.windows(2).any(|w| w == ["-audio_buffer_size", "20"]));
        assert!(a.windows(2).any(|w| w == ["-i", "audio=Microfono (Shure MV7)"]));
        assert!(a.ends_with(&["-f".into(), "s16le".into(), "-flush_packets".into(), "1".into(), "pipe:1".into()]));
        let a = capture_args("alsa", "plughw:2,0", &AudioFormat { rate: 96_000, channels: 2, bits: 24 });
        assert!(a.windows(2).any(|w| w == ["-ar", "96000"]) && a.contains(&"s24le".to_string()));
    }

    #[test]
    fn sine_has_the_right_size() {
        let f = AudioFormat::default();
        assert_eq!(sine_chunk(&f, 440.0, 0).len(), f.bytes_for_ms(CHUNK_MS));
        let f24 = AudioFormat { rate: 44_100, channels: 1, bits: 24 };
        assert_eq!(sine_chunk(&f24, 440.0, 0).len(), 882 * 3);
    }

    #[tokio::test]
    async fn listeners_share_one_capture() {
        let hubs = Arc::new(AudioHubs::default());
        let f = AudioFormat::default();
        let mut a = hubs.listen("d1", f, || Ok(Source::Sine { hz: 440.0 })).unwrap();
        let mut b = hubs.listen("d1", f, || panic!("seconda cattura")).unwrap();
        assert_eq!(a.next().await.unwrap().len(), f.bytes_for_ms(CHUNK_MS));
        assert!(b.next().await.is_some());
        assert_eq!(hubs.listeners(), vec![("d1".to_string(), 2)]);
        assert_eq!(hubs.free("d1").await, Err(2));
        drop((a, b));
        assert_eq!(hubs.free("d1").await, Ok(()));
        assert!(hubs.listeners().is_empty());
    }
}
