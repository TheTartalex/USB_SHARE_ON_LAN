//! **Video in rete**: webcam in AutoShare (e, con lo stesso meccanismo, le
//! finestre delle App remote).
//!
//! * La webcam dà già **MJPEG**: il principale lo cattura così com'è, nella
//!   modalità migliore (fino a 6K e 120 fps, vedi `lanusb_core::abr`).
//! * **Un solo flusso** per dispositivo, condiviso da tutte le postazioni;
//!   si ferma da solo 10 s dopo che l'ultima ha smesso.
//! * **Trasmissione adattiva**: ogni postazione riceve il gradino (misura e
//!   codec) che tiene almeno 24 fps, scelto ogni secondo guardando la rete,
//!   la postazione e il server. I gradini ridotti o compressi si fanno una
//!   volta sola e si condividono tra le postazioni sullo stesso gradino.
//! * **Chip video**: se c'è un codificatore H.264/H.265/AV1 nel chip video
//!   (NVIDIA, Intel, AMD, Apple, VAAPI, Raspberry) e la postazione sa
//!   decodificarlo, il video viaggia compresso: 10–30 volte meno rete e CPU
//!   quasi a zero. I codificatori si provano davvero all'avvio.
//! * La cattura usa ffmpeg (DirectShow su Windows, V4L2 su Debian,
//!   AVFoundation su macOS), lanciato come programma separato.

use bytes::Bytes;
use lanusb_core::abr::{self, CaptureMode, ModePref, VideoCodec};
use lanusb_core::bitstream;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::sync::broadcast;

/// Separatore delle immagini nella risposta HTTP multipart.
pub const BOUNDARY: &str = "lanusbframe";
const IDLE_STOP: Duration = Duration::from_secs(10);
/// I gradini lasciati (la postazione è passata a un altro) si fermano presto.
const RENDITION_IDLE_STOP: Duration = Duration::from_secs(3);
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

/// Un'immagine ricevuta dalla postazione.
/// Flusso che arriva da fuori (telefono): chi lo guarda si iscrive al canale.
/// Tiene solo un riferimento debole: quando chi manda chiude, il flusso finisce.
#[derive(Clone)]
pub struct Feed(pub std::sync::Weak<broadcast::Sender<Bytes>>);

impl Feed {
    pub fn subscribe(&self) -> Option<broadcast::Receiver<Bytes>> {
        self.0.upgrade().map(|t| t.subscribe())
    }
}

impl std::fmt::Debug for Feed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Feed")
    }
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Weak::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub data: Bytes,
    pub codec: VideoCodec,
    pub key: bool,
    pub size: Option<(u32, u32)>,
    pub codec_string: Option<String>,
    /// Gradino e codificatore («3/7;h264_nvenc;rete»).
    pub info: Option<String>,
}

/// Legge le parti del flusso multipart (con `Content-Length`; i server più
/// vecchi le mettono già). Senza lunghezza si cerca la fine del JPEG.
#[derive(Default)]
pub struct PartReader {
    buf: Vec<u8>,
    jpeg: MjpegSplitter,
    plain: bool,
}

impl PartReader {
    pub fn push(&mut self, data: &[u8]) -> Vec<Part> {
        if self.plain {
            return self.jpeg.push(data).into_iter().map(|d| Part { data: d, codec: VideoCodec::Mjpeg, key: true, size: None, codec_string: None, info: None }).collect();
        }
        self.buf.extend_from_slice(data);
        let mut out = Vec::new();
        loop {
            let Some(start) = self.buf.windows(2).position(|w| w == b"--") else {
                if self.buf.len() > 1 {
                    self.buf.drain(..self.buf.len() - 1);
                }
                break;
            };
            let Some(hend) = self.buf[start..].windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + start) else {
                if self.buf.len() - start > 16 * 1024 {
                    self.buf.drain(..start + 2);
                    continue;
                }
                break;
            };
            let head = String::from_utf8_lossy(&self.buf[start..hend]).into_owned();
            let header = |name: &str| {
                head.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
                })
            };
            let Some(len) = header("content-length").and_then(|v| v.parse::<usize>().ok()) else {
                // Server senza lunghezze: si va a JPEG.
                self.plain = true;
                let rest = self.buf.split_off(start);
                self.buf.clear();
                return [out, self.push(&rest)].concat();
            };
            let body = hend + 4;
            if self.buf.len() < body + len {
                break;
            }
            let codec = header("content-type").and_then(|t| VideoCodec::from_mime(&t)).unwrap_or(VideoCodec::Mjpeg);
            let data = Bytes::copy_from_slice(&self.buf[body..body + len]);
            self.buf.drain(..body + len);
            let size = header("x-size").and_then(|v| {
                let (w, h) = v.split_once('x')?;
                Some((w.parse().ok()?, h.parse().ok()?))
            });
            let key = codec == VideoCodec::Mjpeg || header("x-key").as_deref() == Some("1");
            out.push(Part { data, codec, key, size, codec_string: header("x-codec"), info: header("x-info") });
        }
        out
    }
}

/// Formato d'ingresso per ffmpeg che decodifica le immagini ricevute.
pub fn decoder_format(codec: VideoCodec) -> &'static str {
    match codec {
        // Con la lunghezza di ogni immagine: niente attesa della successiva.
        VideoCodec::Mjpeg => "mpjpeg",
        c => c.ffmpeg_format(),
    }
}

/// Byte da scrivere nel decodificatore di ffmpeg per un'immagine. Nei
/// flussi compressi il delimitatore si sposta in fondo: così ffmpeg sa
/// subito che il fotogramma è finito e lo mostra senza aspettare il
/// successivo.
pub fn decoder_bytes(p: &Part) -> Vec<u8> {
    let d = &p.data[..];
    let (lead, tail): (usize, &[u8]) = match p.codec {
        VideoCodec::Mjpeg => return multipart_part(d).to_vec(),
        VideoCodec::H264 => (
            if d.starts_with(&[0, 0, 0, 1, 9]) && d.len() >= 6 {
                6
            } else if d.starts_with(&[0, 0, 1, 9]) && d.len() >= 5 {
                5
            } else {
                0
            },
            &[0, 0, 0, 1, 9, 0xF0],
        ),
        VideoCodec::Hevc => (if d.starts_with(&[0, 0, 0, 1, 0x46, 0x01]) && d.len() >= 7 { 7 } else { 0 }, &[0, 0, 0, 1, 0x46, 0x01, 0x50]),
        VideoCodec::Av1 => (if d.starts_with(&[0x12, 0x00]) { 2 } else { 0 }, &[0x12, 0x00]),
    };
    [&d[lead..], tail].concat()
}

/// Da scrivere nel decodificatore appena avviato, prima delle immagini (AV1
/// vuole cominciare con un delimitatore).
pub fn decoder_preamble(codec: VideoCodec) -> &'static [u8] {
    if codec == VideoCodec::Av1 { &[0x12, 0x00] } else { &[] }
}

/// ffmpeg che decodifica le immagini ricevute (nel chip video se c'è) e le
/// scrive come chiede `output` (es. RGBA grezzo o un dispositivo v4l2).
pub fn spawn_decoder(codec: VideoCodec, output: &[String]) -> std::io::Result<std::process::Child> {
    let exe = find_ffmpeg().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "ffmpeg"))?;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-probesize", "32", "-analyzeduration", "0", "-flags", "low_delay"]);
    if codec != VideoCodec::Mjpeg {
        cmd.args(["-hwaccel", "auto"]);
    }
    cmd.args(["-f", decoder_format(codec), "-i", "pipe:0"]).args(output);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn()
}

/// Misura d'uscita per la webcam virtuale: quella del video, entro 4K,
/// con lati pari.
pub fn fit_size(size: Option<(u32, u32)>, max_w: u32, max_h: u32) -> (u32, u32) {
    let (w, h) = size.filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((1280, 720));
    let k = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h)).min(1.0);
    let even = |x: f64| ((x.round() as u32) & !1).max(2);
    (even(f64::from(w) * k), even(f64::from(h) * k))
}

// ------------------------------------------------------------ sorgenti

/// Da dove arrivano le immagini.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// ffmpeg con questi argomenti (uscita MJPEG su stdout).
    Ffmpeg { exe: PathBuf, args: Vec<String> },
    /// Immagini di prova generate qui (prove e principale finto senza ffmpeg).
    Synthetic { fps: u32 },
    /// Gradino ridotto o compresso: ffmpeg riceve le immagini del flusso
    /// `base` e ne fa un altro.
    Transcode { base: String, exe: PathBuf, args: Vec<String>, codec: VideoCodec, max_fps: f64, encoder: Option<String> },
    /// Immagini JPEG che arrivano da fuori (fotocamera di un telefono dalla
    /// pagina web): il flusso finisce quando smette di mandarle.
    External(Feed),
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

/// Linux: nodo /dev/videoN della webcam (scelta nelle impostazioni o
/// trovata dalla porta); None sugli altri sistemi.
pub fn camera_node(busid: &str, camera_id: Option<&str>) -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    match camera_id {
        Some(c) => Some(PathBuf::from(c)),
        None => v4l2_node(Path::new("/sys/class/video4linux"), busid),
    }
}

/// Nomi delle videocamere nell'elenco di ffmpeg (DirectShow o AVFoundation).
pub fn parse_camera_list(stderr: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_video_section = false;
    for line in stderr.lines() {
        // DirectShow: [dshow @ 0x..] "HD Webcam" (video)
        if line.contains("(video)") || line.contains("(audio, video)") || line.contains("(video, audio)") {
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

/// Dispositivi DirectShow che ffmpeg nomina senza riuscire a dire cosa sono:
/// succede con le webcam a cui il programma non può accedere.
pub fn parse_unknown_list(stderr: &str) -> Vec<String> {
    stderr.lines().filter(|l| l.contains("(none)")).filter_map(|l| l.split('"').nth(1)).map(String::from).collect()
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

/// Come catturare una webcam: la sorgente e le modalità viste.
#[derive(Debug, Clone, PartialEq)]
pub struct Capture {
    pub source: Source,
    /// Modalità che la webcam offre (vuoto se non si sanno).
    pub modes: Vec<CaptureMode>,
    /// Quella scelta.
    pub chosen: Option<CaptureMode>,
}

/// ffmpeg con un tempo massimo: un driver bloccato non deve fermare tutto.
/// Restituisce quello che scrive su stderr (gli elenchi stanno lì).
pub(crate) fn ffmpeg_stderr(exe: &Path, args: &[&str]) -> String {
    match run_quiet(exe, args, None, Duration::from_secs(15)) {
        Some(o) => lanusb_core::text::decode(&o.stderr).into_owned(),
        None => {
            tracing::warn!("ffmpeg {}: nessuna risposta", args.join(" "));
            String::new()
        }
    }
}

/// Come catturare la webcam `description` sulla porta `busid`
/// (`video_mode`: impostazione del dispositivo, vedi [`ModePref`]).
pub fn camera_source(description: &str, busid: &str, camera_id: Option<&str>, mock: bool, video_mode: Option<&str>) -> Result<Capture, String> {
    let ffmpeg = find_ffmpeg();
    let pref = ModePref::parse(video_mode);
    if mock {
        return Ok(Capture {
            source: match ffmpeg {
                Some(exe) => Source::Ffmpeg { exe, args: ffmpeg_args("lavfi", "testsrc2=size=640x360:rate=15", false) },
                None => Source::Synthetic { fps: 10 },
            },
            modes: Vec::new(),
            chosen: None,
        });
    }
    let exe = ffmpeg.ok_or(lanusb_core::tr!("ffmpeg non trovato sul server (si installa con LanUSB; su Debian: apt install ffmpeg)", "ffmpeg not found on the server (installed with LanUSB; on Debian: apt install ffmpeg)"))?;
    let list = |format: &str, input: &str| -> Vec<String> {
        let cams = parse_camera_list(&ffmpeg_stderr(&exe, &["-hide_banner", "-list_devices", "true", "-f", format, "-i", input]));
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
                format!("no camera matches “{description}” (found: {}): pick one in the device settings", cams.join(", "))
            )
        }
    };
    let capture = |format: &str, input: &str, modes: Vec<CaptureMode>| {
        let chosen = abr::pick_mode(&modes, &pref);
        if let Some(m) = &chosen {
            tracing::info!("webcam «{description}»: modalità {} {:?} (su {} offerte)", m.label(), m.codec, modes.len());
        }
        let passthrough = chosen.as_ref().is_none_or(|m| m.codec == abr::CaptureCodec::Mjpeg);
        Capture { source: Source::Ffmpeg { exe: exe.clone(), args: capture_args(format, input, passthrough, chosen.as_ref()) }, modes, chosen }
    };
    if cfg!(windows) {
        let me = |cams: &[String]| match camera_id {
            Some(c) => (c.starts_with('@') || cams.iter().any(|x| x == c)).then(|| c.to_string()),
            None => pick_camera(cams, description),
        };
        let options = |name: &str, run: &dyn Fn(&[&str]) -> String| abr::parse_dshow_options(&run(&["-hide_banner", "-list_options", "true", "-f", "dshow", "-i", &format!("video={name}")]));
        let direct = |a: &[&str]| ffmpeg_stderr(&exe, a);
        const LIST: [&str; 6] = ["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i"];
        let args = [&LIST[..], &["dummy"]].concat();
        let said = direct(&args);
        let cams = parse_camera_list(&said);
        tracing::info!("videocamere viste da ffmpeg (dshow): {cams:?}");
        let found = me(&cams).map(|n| (options(&n, &direct), n));
        // Il servizio non la vede, o la vede ma non la può leggere: si passa
        // dalla sessione dell'utente collegato (vedi `usersession`).
        if found.as_ref().is_none_or(|(modes, _)| modes.is_empty()) {
            let user = |a: &[&str]| crate::usersession::wrap(&exe, &a.iter().map(|x| x.to_string()).collect::<Vec<_>>()).map(|(e, a)| ffmpeg_stderr(&e, &a.iter().map(String::as_str).collect::<Vec<_>>()));
            if let Some(theirs) = user(&args) {
                let cams = parse_camera_list(&theirs);
                tracing::info!("videocamere viste dalla sessione dell'utente: {cams:?}");
                if let Some(name) = me(&cams) {
                    let modes = options(&name, &|a| user(a).unwrap_or_default());
                    if found.is_none() || !modes.is_empty() {
                        tracing::info!("webcam «{description}»: videocamera DirectShow «{name}», dalla sessione dell'utente");
                        let mut c = capture("dshow", &format!("video={name}"), modes);
                        if let Source::Ffmpeg { exe: e, args: a } = &mut c.source {
                            if let Some((we, wa)) = crate::usersession::wrap(e, a) {
                                (*e, *a) = (we, wa);
                            }
                        }
                        return Ok(c);
                    }
                } else if found.is_none() {
                    tracing::warn!("nessuna webcam nemmeno dalla sessione dell'utente; ffmpeg dice: {}", theirs.trim());
                }
            } else if found.is_none() {
                tracing::warn!("webcam: nessun utente collegato a questo PC da cui provare");
            }
        }
        let (modes, name) = match found {
            Some(f) => f,
            None => {
                tracing::warn!("webcam «{description}» non trovata; ffmpeg dice: {}", said.trim());
                // Il nome c'è ma non si sa cos'è: tanto vale provarla.
                match pick_camera(&parse_unknown_list(&said), description).filter(|n| camera_id.is_none_or(|c| c == n)) {
                    Some(n) => (Vec::new(), n),
                    None if camera_id.is_some() && !cams.is_empty() => return Err(no_match(&cams)),
                    None => return Err(no_match(&cams) + &windows_cameras()),
                }
            }
        };
        tracing::info!("webcam «{description}»: videocamera DirectShow «{name}»");
        Ok(capture("dshow", &format!("video={name}"), modes))
    } else if cfg!(target_os = "macos") {
        let cams = list("avfoundation", "");
        let name = match camera_id {
            Some(c) => c.to_string(),
            None => pick_camera(&cams, description).ok_or_else(|| no_match(&cams))?,
        };
        let idx = cams.iter().position(|c| *c == name).map(|i| i.to_string()).unwrap_or(name);
        Ok(Capture { source: Source::Ffmpeg { exe: exe.clone(), args: ffmpeg_args("avfoundation", &idx, false) }, modes: Vec::new(), chosen: None })
    } else {
        let node = match camera_id {
            Some(c) => PathBuf::from(c),
            None => v4l2_node(Path::new("/sys/class/video4linux"), busid).ok_or_else(|| lanusb_core::tr!(format!("nessun /dev/video per la porta {busid}: la webcam è collegata a questo PC?"), format!("no /dev/video for port {busid}: is the webcam plugged into this PC?")))?,
        };
        let input = node.to_string_lossy().into_owned();
        let modes = abr::parse_v4l2_formats(&ffmpeg_stderr(&exe, &["-hide_banner", "-f", "v4l2", "-list_formats", "all", "-i", &input]));
        Ok(capture("v4l2", &input, modes))
    }
}

/// Cosa dice Windows delle sue videocamere, in coda all'errore: distingue la
/// privacy da una webcam spenta o ancora presa dal collegamento USB.
fn windows_cameras() -> String {
    const PS: &str = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-PnpDevice -PresentOnly -Class Camera,Image -ErrorAction SilentlyContinue | ForEach-Object { \"$($_.FriendlyName)|$($_.Status)|$($_.Problem)\" }";
    let Some(o) = run_quiet(Path::new("powershell.exe"), &["-NoProfile", "-NonInteractive", "-Command", PS], None, Duration::from_secs(12)) else { return String::new() };
    let l: Vec<Vec<String>> = lanusb_core::text::decode(&o.stdout).lines().map(|x| x.trim().split('|').map(String::from).collect::<Vec<_>>()).filter(|v| v.len() == 3 && !v[0].is_empty()).collect();
    tracing::warn!("videocamere per Windows: {l:?}");
    if l.is_empty() {
        return lanusb_core::tr!(
            ". Neanche Windows ha una videocamera attiva: se la webcam era in USB fisico staccala e riattaccala, o riavvia il PC se è incorporata; poi guarda in Gestione dispositivi",
            ". Windows has no active camera either: if the webcam was in physical USB unplug it and plug it back in, or restart the PC if it is built in; then check Device Manager"
        )
        .into();
    }
    let l: Vec<String> = l.iter().map(|v| if v[1] == "OK" { format!("{} (OK)", v[0]) } else { format!("{} ({} {})", v[0], v[1], v[2]) }).collect();
    lanusb_core::tr!(format!(". Windows però vede: {}", l.join(", ")), format!(". Windows does see: {}", l.join(", ")))
}

/// Argomenti di ffmpeg: si chiede MJPEG alla webcam e lo si copia senza
/// ricodificare; per le sorgenti che non lo danno si codifica.
pub fn ffmpeg_args(format: &str, input: &str, passthrough: bool) -> Vec<String> {
    capture_args(format, input, passthrough, None)
}

/// Come [`ffmpeg_args`], nella modalità `mode` (misura, fps, formato).
pub fn capture_args(format: &str, input: &str, passthrough: bool, mode: Option<&CaptureMode>) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin"].map(String::from).to_vec();
    a.extend(["-f".into(), format.into()]);
    let big = mode.is_some_and(|m| m.pixels() > 1920 * 1080);
    match format {
        "dshow" => {
            match mode {
                Some(m) if m.codec == abr::CaptureCodec::Raw => {
                    if let Some(p) = &m.pixel_format {
                        a.extend(["-pixel_format".into(), p.clone()]);
                    }
                }
                _ if passthrough => a.extend(["-vcodec".into(), "mjpeg".into()]),
                _ => {}
            }
            // Coda della cattura: immagini 4K e 6K pesano di più.
            a.extend(["-rtbufsize".into(), if big { "256M" } else { "64M" }.into()]);
        }
        "v4l2" => match mode {
            Some(m) if m.codec == abr::CaptureCodec::Raw => a.extend(["-input_format".into(), m.pixel_format.clone().unwrap_or_else(|| "yuyv422".into())]),
            _ if passthrough => a.extend(["-input_format".into(), "mjpeg".into()]),
            _ => {}
        },
        // Sorgenti di prova: al ritmo vero, come una webcam.
        "lavfi" => a.push("-re".into()),
        _ => {}
    }
    if let Some(m) = mode.filter(|_| format == "dshow" || format == "v4l2") {
        a.extend(["-video_size".into(), format!("{}x{}", m.width, m.height)]);
        if m.fps > 0.0 {
            a.extend(["-framerate".into(), format!("{}", m.fps)]);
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

/// Senza MJPEG dalla webcam: stessi argomenti ma con codifica, nella
/// modalità che la webcam sceglie da sé.
fn encode_fallback(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut skip = false;
    for (i, a) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if ((a == "-input_format" || a == "-vcodec") && args.get(i + 1).map(String::as_str) == Some("mjpeg")) || a == "-video_size" || a == "-framerate" {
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

/// Un'immagine del flusso: JPEG oppure fotogramma compresso.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub data: Bytes,
    /// Si decodifica da sola (sempre vero per i JPEG).
    pub key: bool,
}

impl Frame {
    pub fn jpeg(data: Bytes) -> Self {
        Self { data, key: true }
    }
}

/// Com'è fatto un flusso (per le intestazioni delle parti).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub width: u32,
    pub height: u32,
    /// Stringa del codec per il decodificatore del browser («avc1.640028»).
    pub codec_string: Option<String>,
    pub fps: f64,
}

struct Hub {
    codec: VideoCodec,
    /// Tolto quando la cattura si arrende: chi guarda riceve la fine.
    tx: Mutex<Option<broadcast::Sender<Frame>>>,
    /// MJPEG: l'ultima immagine. Compressi: le immagini dall'ultimo
    /// fotogramma chiave (chi arriva parte subito da lì).
    recent: Mutex<VecDeque<Frame>>,
    recent_bytes: AtomicUsize,
    frames: AtomicU64,
    meta: Mutex<Meta>,
    viewers: AtomicUsize,
    error: Mutex<Option<String>>,
    /// Da fermare subito, senza aspettare [`IDLE_STOP`] (il dispositivo
    /// serve ad altro).
    stop_now: std::sync::atomic::AtomicBool,
    idle_stop: Duration,
}

/// Chi guarda un flusso. Lasciandolo andare si smette di guardare.
pub struct Viewer {
    rx: broadcast::Receiver<Frame>,
    /// Immagini da dare subito (l'ultima, o il gruppo dall'ultimo chiave).
    first: VecDeque<Frame>,
    /// Compressi: si sono perse immagini, si aspetta il prossimo chiave.
    resync: bool,
    /// Conta tra chi guarda (le copie interne del mittente no).
    counted: bool,
    hub: Arc<Hub>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Viewer {
    pub async fn next(&mut self) -> Option<Frame> {
        if let Some(f) = self.first.pop_front() {
            return Some(f);
        }
        loop {
            match self.rx.recv().await {
                Ok(f) => {
                    if self.resync {
                        if !f.key {
                            continue;
                        }
                        self.resync = false;
                    }
                    return Some(f);
                }
                // Rete lenta: si saltano le immagini perse e si va avanti
                // (nei flussi compressi dal prossimo fotogramma chiave).
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    self.resync = self.hub.codec != VideoCodec::Mjpeg;
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    /// Solo MJPEG: la più recente (si saltano quelle già superate).
    pub async fn latest(&mut self) -> Option<Frame> {
        let mut f = self.next().await?;
        while let Some(n) = self.first.pop_front() {
            f = n;
        }
        loop {
            match self.rx.try_recv() {
                Ok(n) => f = n,
                Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
                Err(_) => return Some(f),
            }
        }
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.hub.error).clone()
    }

    /// Immagini prodotte finora dal flusso (per misurare gli fps).
    pub fn produced(&self) -> u64 {
        self.hub.frames.load(Ordering::Relaxed)
    }

    pub fn codec(&self) -> VideoCodec {
        self.hub.codec
    }

    pub fn meta(&self) -> Meta {
        lock(&self.hub.meta).clone()
    }

    /// Un altro lettore dello stesso flusso, che non conta come una
    /// postazione in più (lo tiene acceso chi ha creato questo).
    fn resubscribe(&self) -> Option<Viewer> {
        let rx = lock(&self.hub.tx).as_ref()?.subscribe();
        Some(Viewer { rx, first: lock(&self.hub.recent).clone(), resync: false, counted: false, hub: self.hub.clone() })
    }
}

#[cfg(test)]
impl Viewer {
    /// Un flusso finto: le immagini le dà la prova.
    pub fn fake() -> (impl Fn(Vec<u8>), Self) {
        let (tx, rx) = broadcast::channel(8);
        let hub = Arc::new(Hub {
            codec: VideoCodec::Mjpeg,
            tx: Mutex::new(Some(tx)),
            recent: Mutex::new(VecDeque::new()),
            recent_bytes: AtomicUsize::new(0),
            frames: AtomicU64::new(0),
            meta: Mutex::new(Meta::default()),
            viewers: AtomicUsize::new(1),
            error: Mutex::new(None),
            stop_now: Default::default(),
            idle_stop: IDLE_STOP,
        });
        let h = hub.clone();
        (move |b: Vec<u8>| publish(&h, Frame::jpeg(b.into())), Self { rx, first: VecDeque::new(), resync: false, counted: true, hub })
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        if self.counted {
            self.hub.viewers.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Riscontro di una postazione su quello che riesce a mostrare.
#[derive(Debug, Clone, Copy, Default, serde::Deserialize, serde::Serialize, PartialEq)]
pub struct Feedback {
    /// Immagini al secondo mostrate.
    pub fps: f64,
    /// Millisecondi medi per decodificare e mostrare un'immagine.
    #[serde(default)]
    pub decode_ms: f64,
    /// Qualità scelta a mano nella finestra: None = automatica, 0 = immagini
    /// originali, altrimenti l'altezza (es. 720), anche a scapito degli fps.
    #[serde(default)]
    pub quality: Option<u32>,
}

/// Modalità di cattura di una webcam e quella scelta.
pub type ModeList = (Vec<CaptureMode>, Option<CaptureMode>);

/// Flussi attivi del principale, uno per dispositivo (o finestra) più i
/// gradini ridotti o compressi che servono alle postazioni.
#[derive(Default)]
pub struct VideoHubs {
    hubs: Mutex<HashMap<String, Arc<Hub>>>,
    /// Codificatori che funzionano davvero su questo PC (None = da provare).
    encoders: Mutex<Option<Vec<Encoder>>>,
    probing: std::sync::atomic::AtomicBool,
    /// Modalità della webcam, per dispositivo.
    modes: Mutex<HashMap<String, ModeList>>,
    feedback: Mutex<HashMap<String, (Instant, Feedback)>>,
}

impl VideoHubs {
    /// Si aggancia al flusso `key`, avviandolo se serve.
    pub fn watch(self: &Arc<Self>, key: &str, source: impl FnOnce() -> Result<Source, String>) -> Result<Viewer, String> {
        let mut g = lock(&self.hubs);
        if let Some(h) = g.get(key) {
            if let Some(rx) = lock(&h.tx).as_ref().map(|t| t.subscribe()) {
                h.viewers.fetch_add(1, Ordering::SeqCst);
                let first = lock(&h.recent).clone();
                return Ok(Viewer { rx, first, resync: false, counted: true, hub: h.clone() });
            }
        }
        let src = source()?;
        let codec = match &src {
            Source::Transcode { codec, .. } => *codec,
            _ => VideoCodec::Mjpeg,
        };
        let idle_stop = if matches!(src, Source::Transcode { .. }) { RENDITION_IDLE_STOP } else { IDLE_STOP };
        // I fotogrammi compressi sono piccoli e non vanno persi: coda più lunga.
        let (tx, rx) = broadcast::channel(if codec == VideoCodec::Mjpeg { 8 } else { 64 });
        let hub = Arc::new(Hub {
            codec,
            tx: Mutex::new(Some(tx)),
            recent: Mutex::new(VecDeque::new()),
            recent_bytes: AtomicUsize::new(0),
            frames: AtomicU64::new(0),
            meta: Mutex::new(Meta::default()),
            viewers: AtomicUsize::new(1),
            error: Mutex::new(None),
            stop_now: Default::default(),
            idle_stop,
        });
        g.insert(key.to_string(), hub.clone());
        drop(g);
        let me = self.clone();
        let k = key.to_string();
        let h2 = hub.clone();
        tokio::spawn(async move {
            produce(&me, &h2, src).await;
            // Fine del flusso per chi guarda ancora (cattura non riuscita).
            lock(&h2.tx).take();
            let mut hubs = lock(&me.hubs);
            if hubs.get(&k).is_some_and(|h| Arc::ptr_eq(h, &h2)) {
                hubs.remove(&k);
            }
            drop(hubs);
            tracing::info!("flusso video {k} fermato");
        });
        tracing::info!("flusso video {key} avviato");
        Ok(Viewer { rx, first: VecDeque::new(), resync: false, counted: true, hub })
    }

    /// Il flusso `key` lascia libero il dispositivo: se nessuno guarda più lo
    /// ferma subito e aspetta (fino a 4 s) che sia chiuso; se qualcuno guarda,
    /// Err con quante postazioni.
    pub async fn free(&self, key: &str) -> Result<(), usize> {
        let hub = lock(&self.hubs).get(key).cloned();
        let Some(h) = hub else { return Ok(()) };
        let n = h.viewers.load(Ordering::SeqCst);
        if n > 0 {
            return Err(n);
        }
        h.stop_now.store(true, Ordering::SeqCst);
        for _ in 0..40 {
            if !lock(&self.hubs).get(key).is_some_and(|x| Arc::ptr_eq(x, &h)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }

    /// Ferma subito il flusso `key` anche se qualcuno guarda (cambio di
    /// modalità): chi guarda riceve la fine e si ricollega.
    pub fn restart(&self, key: &str) {
        if let Some(h) = lock(&self.hubs).get(key) {
            h.stop_now.store(true, Ordering::SeqCst);
        }
    }

    /// Postazioni che guardano ora ogni flusso (i gradini ridotti, con
    /// «#» nel nome, non si contano a parte).
    pub fn viewers(&self) -> Vec<(String, usize)> {
        lock(&self.hubs).iter().filter(|(k, _)| !k.contains('#')).map(|(k, h)| (k.clone(), h.viewers.load(Ordering::SeqCst))).collect()
    }

    /// Codificatori provati (vuoto finché la prova non è finita).
    pub fn encoders(&self) -> Vec<Encoder> {
        lock(&self.encoders).clone().unwrap_or_default()
    }

    pub fn set_encoders(&self, e: Vec<Encoder>) {
        *lock(&self.encoders) = Some(e);
    }

    /// Prova i codificatori in sottofondo (una volta sola).
    pub fn start_probe(self: &Arc<Self>) {
        if self.probing.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(exe) = find_ffmpeg() else {
            self.set_encoders(Vec::new());
            return;
        };
        let me = self.clone();
        let _ = std::thread::Builder::new().name("lanusb-video-probe".into()).spawn(move || {
            let found = probe_encoders(&exe);
            if found.is_empty() {
                tracing::info!("video: nessun codificatore H.264/H.265/AV1 nel chip video: webcam in MJPEG");
            } else {
                let list: Vec<String> = found.iter().map(|e| format!("{} ({})", e.codec.label(), e.name)).collect();
                tracing::info!("video: codificatori disponibili: {}", list.join(", "));
            }
            me.set_encoders(found);
        });
    }

    /// Un codificatore si è rotto mentre lavorava: non lo si usa più.
    fn drop_encoder(&self, name: &str) {
        if let Some(v) = lock(&self.encoders).as_mut() {
            v.retain(|e| e.name != name);
        }
        tracing::warn!("video: codificatore {name} non funziona: tolto");
    }

    pub fn set_modes(&self, key: &str, modes: Vec<CaptureMode>, chosen: Option<CaptureMode>) {
        lock(&self.modes).insert(key.to_string(), (modes, chosen));
    }

    pub fn modes(&self, key: &str) -> Option<ModeList> {
        lock(&self.modes).get(key).cloned()
    }

    pub fn feedback(&self, sid: &str, f: Feedback) {
        let mut g = lock(&self.feedback);
        let now = Instant::now();
        g.retain(|_, (t, _)| now.duration_since(*t) < Duration::from_secs(60));
        g.insert(sid.to_string(), (now, f));
    }

    fn recent_feedback(&self, sid: &str) -> Option<Feedback> {
        lock(&self.feedback).get(sid).filter(|(t, _)| t.elapsed() < Duration::from_secs(3)).map(|(_, f)| *f)
    }

    /// Flusso ridotto o compresso ricavato dal flusso `base` (condiviso da
    /// tutte le postazioni sullo stesso gradino).
    fn rendition(self: &Arc<Self>, base: &str, r: &Rendition) -> Result<Viewer, String> {
        let key = format!("{base}#{}", r.id());
        let exe = find_ffmpeg().ok_or_else(|| "ffmpeg".to_string())?;
        let args = transcode_args(r.encoder.as_ref(), &r.out, "pipe:0");
        let v = self.watch(&key, || Ok(Source::Transcode { base: base.to_string(), exe, args, codec: r.codec(), max_fps: r.out.fps, encoder: r.encoder.as_ref().map(|e| e.name.clone()) }))?;
        {
            let mut m = lock(&v.hub.meta);
            if m.width == 0 {
                (m.width, m.height, m.fps) = (r.out.width, r.out.height, r.out.fps);
            }
        }
        Ok(v)
    }
}

/// Produce immagini finché qualcuno guarda.
async fn produce(me: &Arc<VideoHubs>, hub: &Hub, src: Source) {
    let mut idle_since: Option<Instant> = None;
    let mut failures = 0u32;
    let mut current = src;
    let mut tried_fallback = false;
    loop {
        let started = Instant::now();
        let r = match &current {
            Source::Synthetic { fps } => synthetic(hub, *fps, &mut idle_since).await,
            Source::External(feed) => {
                if let Some(rx) = feed.subscribe() {
                    external(hub, rx, &mut idle_since).await;
                }
                return;
            }
            Source::Ffmpeg { exe, args } => run_ffmpeg(hub, exe, args, &mut idle_since, None).await,
            Source::Transcode { base, exe, args, max_fps, encoder, .. } => {
                // Il flusso di partenza deve esserci già (lo tiene chi guarda).
                let input = match me.watch(base, || Err(lanusb_core::tr!("flusso di partenza fermo", "source stream stopped").to_string())) {
                    Ok(v) => v,
                    Err(_) => return,
                };
                let r = run_ffmpeg(hub, exe, args, &mut idle_since, Some((input, *max_fps))).await;
                if r.is_err() && hub.frames.load(Ordering::Relaxed) == 0 {
                    if let Some(name) = encoder {
                        me.drop_encoder(name);
                    }
                    return;
                }
                r
            }
        };
        match r {
            Ok(()) => return, // nessuno guarda più
            Err(e) => {
                tracing::warn!("cattura video: {e}");
                *lock(&hub.error) = Some(e);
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

/// Nessuno guarda da un po'?
fn should_stop(hub: &Hub, idle_since: &mut Option<Instant>) -> bool {
    if hub.stop_now.load(Ordering::SeqCst) {
        return true;
    }
    if hub.viewers.load(Ordering::SeqCst) > 0 {
        *idle_since = None;
        return false;
    }
    let t = idle_since.get_or_insert_with(Instant::now);
    t.elapsed() >= hub.idle_stop
}

/// Oltre questa misura il gruppo dall'ultimo fotogramma chiave non si tiene.
const RECENT_MAX: usize = 16 << 20;

fn publish(hub: &Hub, frame: Frame) {
    hub.frames.fetch_add(1, Ordering::Relaxed);
    {
        let mut r = lock(&hub.recent);
        if hub.codec == VideoCodec::Mjpeg || frame.key {
            r.clear();
            hub.recent_bytes.store(0, Ordering::Relaxed);
        }
        let total = hub.recent_bytes.fetch_add(frame.data.len(), Ordering::Relaxed) + frame.data.len();
        if total <= RECENT_MAX && (frame.key || !r.is_empty()) {
            r.push_back(frame.clone());
        } else {
            r.clear();
        }
    }
    *lock(&hub.error) = None;
    if let Some(tx) = lock(&hub.tx).as_ref() {
        let _ = tx.send(frame);
    }
}

/// Divide l'uscita di ffmpeg in immagini.
enum Split {
    Jpeg(MjpegSplitter),
    Coded(bitstream::Splitter),
}

impl Split {
    fn push(&mut self, data: &[u8]) -> Vec<Frame> {
        match self {
            Split::Jpeg(s) => s.push(data).into_iter().map(Frame::jpeg).collect(),
            Split::Coded(s) => s.push(data).into_iter().map(|u| Frame { data: Bytes::from(u.data), key: u.key }).collect(),
        }
    }

    fn flush(&mut self) -> Option<Frame> {
        match self {
            Split::Jpeg(_) => None,
            Split::Coded(s) => s.flush().map(|u| Frame { data: Bytes::from(u.data), key: u.key }),
        }
    }
}

/// Lancia ffmpeg (o gphoto2) e pubblica le immagini che produce. Con
/// `input` (gradini ridotti o compressi) gli si passano le immagini del
/// flusso di partenza, al massimo `fps` al secondo e sempre le più recenti:
/// se il codificatore resta indietro si saltano, non si accumula ritardo.
async fn run_ffmpeg(hub: &Hub, exe: &Path, args: &[String], idle_since: &mut Option<Instant>, input: Option<(Viewer, f64)>) -> Result<(), String> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        // Niente finestra nera per ffmpeg.
        cmd.creation_flags(0x0800_0000);
    }
    tracing::info!("video: {} {}", exe.display(), args.join(" "));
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
    let feeder = match (input, child.stdin.take()) {
        (Some((mut v, fps)), Some(mut stdin)) => Some(AbortOnDrop(tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let gap = Duration::from_secs_f64(0.9 / fps.clamp(1.0, abr::MAX_FPS));
            let mut last: Option<Instant> = None;
            while let Some(f) = v.latest().await {
                if last.is_some_and(|t| t.elapsed() < gap) {
                    continue;
                }
                last = Some(Instant::now());
                // Ogni immagine con la sua lunghezza (formato «mpjpeg» di
                // ffmpeg): la codifica parte subito, senza aspettare
                // l'inizio dell'immagine dopo.
                if stdin.write_all(&multipart_part(&f.data)).await.is_err() {
                    break;
                }
            }
        }))),
        _ => None,
    };
    let mut split = if hub.codec == VideoCodec::Mjpeg { Split::Jpeg(MjpegSplitter::default()) } else { Split::Coded(bitstream::Splitter::new(hub.codec)) };
    let mut buf = vec![0u8; 256 * 1024];
    let mut frames = 0u64;
    let mut pending = false;
    loop {
        if should_stop(hub, idle_since) {
            let _ = child.kill().await;
            return Ok(());
        }
        // Con un fotogramma compresso a metà si aspetta pochissimo: se ffmpeg
        // tace, il fotogramma è finito.
        let wait = if pending { Duration::from_millis(4) } else { Duration::from_secs(1) };
        match tokio::time::timeout(wait, out.read(&mut buf)).await {
            Err(_) if pending => {
                pending = false;
                if let Some(f) = split.flush() {
                    frames += 1;
                    publish_coded(hub, &split, f);
                }
            }
            Err(_) if frames == 0 && started.elapsed() > FIRST_FRAME => {
                let _ = child.kill().await;
                let msg = err_task.await.unwrap_or_default();
                tracing::warn!("video: nessuna immagine in {} s; ffmpeg dice: {}", FIRST_FRAME.as_secs(), msg.trim());
                let msg = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                return Err(lanusb_core::tr!(format!("il dispositivo non manda immagini (forse è usato da un altro programma) {msg}"), format!("the device sends no images (maybe another program uses it) {msg}")));
            }
            Err(_) => continue, // nessun dato per ora: si ricontrolla chi guarda
            Ok(Ok(0)) => break,
            Ok(Ok(n)) => {
                for f in split.push(&buf[..n]) {
                    frames += 1;
                    publish_coded(hub, &split, f);
                }
                pending = matches!(split, Split::Coded(_));
            }
            Ok(Err(e)) => return Err(lanusb_core::tr!(format!("lettura dal video: {e}"), format!("reading from the video: {e}"))),
        }
    }
    drop(feeder);
    if let Some(f) = split.flush() {
        frames += 1;
        publish_coded(hub, &split, f);
    }
    let _ = child.wait().await;
    let msg = err_task.await.unwrap_or_default();
    if !msg.trim().is_empty() {
        tracing::warn!("video terminato dopo {frames} immagini; ffmpeg dice: {}", msg.trim());
    }
    let msg = msg.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    Err(if frames == 0 { lanusb_core::tr!(format!("il dispositivo non dà immagini: {msg}"), format!("the device gives no images: {msg}")) } else { lanusb_core::tr!(format!("cattura interrotta: {msg}"), format!("capture interrupted: {msg}")) })
}

/// Pubblica e, al primo fotogramma, ricorda misure e stringa del codec.
fn publish_coded(hub: &Hub, split: &Split, f: Frame) {
    let mut m = lock(&hub.meta);
    match split {
        Split::Jpeg(_) => {
            if m.width == 0 {
                if let Some((w, h)) = abr::jpeg_size(&f.data) {
                    m.width = w;
                    m.height = h;
                }
            }
        }
        Split::Coded(s) => {
            if m.codec_string.is_none() && f.key {
                m.codec_string = s.codec_string(m.width, m.height, if m.fps > 0.0 { m.fps } else { 30.0 });
            }
        }
    }
    drop(m);
    publish(hub, f);
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

// ----------------------------------------------------- codificatori

/// Chi fa il lavoro di codifica.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    /// NVIDIA (NVENC).
    Nvenc,
    /// Intel Quick Sync.
    Qsv,
    /// AMD (AMF).
    Amf,
    /// Linux: Intel/AMD con VAAPI.
    Vaapi,
    /// macOS.
    VideoToolbox,
    /// Windows: Media Foundation (il chip video di qualsiasi marca).
    MediaFoundation,
    /// Raspberry Pi e simili.
    V4l2m2m,
    /// Processore (solo se scelto a mano).
    Software,
}

/// Un codificatore provato e funzionante.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Encoder {
    pub codec: VideoCodec,
    /// Nome in ffmpeg («hevc_nvenc»).
    pub name: String,
    pub family: Family,
    /// Anche decodifica e ridimensionamento nel chip video (CPU quasi a zero).
    pub gpu_pipeline: bool,
    pub hw: bool,
}

/// Uscita di un gradino.
#[derive(Debug, Clone, PartialEq)]
pub struct Output {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub kbps: u32,
    /// MJPEG: qualità di ffmpeg (2 ottima … 31).
    pub quality: u8,
    /// Ridimensionare (altrimenti si tiene la misura della webcam).
    pub scale: bool,
}

/// Candidati, dal migliore: per ogni codec prima il chip video con tutto il
/// lavoro dentro, poi solo la codifica nel chip, poi il processore.
fn candidates() -> Vec<Encoder> {
    let mut v = Vec::new();
    let mut add = |codec: VideoCodec, name: &str, family: Family, gpu_pipeline: bool| v.push(Encoder { codec, name: name.into(), family, gpu_pipeline, hw: family != Family::Software });
    for codec in [VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264] {
        let n = match codec {
            VideoCodec::Av1 => "av1",
            VideoCodec::Hevc => "hevc",
            _ => "h264",
        };
        add(codec, &format!("{n}_nvenc"), Family::Nvenc, true);
        add(codec, &format!("{n}_nvenc"), Family::Nvenc, false);
        add(codec, &format!("{n}_qsv"), Family::Qsv, true);
        add(codec, &format!("{n}_qsv"), Family::Qsv, false);
        add(codec, &format!("{n}_amf"), Family::Amf, false);
        add(codec, &format!("{n}_vaapi"), Family::Vaapi, true);
        add(codec, &format!("{n}_vaapi"), Family::Vaapi, false);
        if codec != VideoCodec::Av1 {
            add(codec, &format!("{n}_videotoolbox"), Family::VideoToolbox, false);
            add(codec, &format!("{n}_mf"), Family::MediaFoundation, false);
            add(codec, &format!("{n}_v4l2m2m"), Family::V4l2m2m, false);
        }
        match codec {
            VideoCodec::H264 => {
                add(codec, "libx264", Family::Software, false);
                add(codec, "libopenh264", Family::Software, false);
            }
            VideoCodec::Hevc => add(codec, "libx265", Family::Software, false),
            _ => add(codec, "libsvtav1", Family::Software, false),
        }
    }
    v
}

/// Il primo nodo di rendering (`/dev/dri/renderD128`).
fn render_node() -> String {
    let mut nodes: Vec<String> = std::fs::read_dir("/dev/dri").into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("renderD")).collect();
    nodes.sort();
    format!("/dev/dri/{}", nodes.first().map(String::as_str).unwrap_or("renderD128"))
}

/// Argomenti di ffmpeg per un gradino: legge immagini JPEG (formato
/// multipart, da `input`) e scrive il flusso grezzo su stdout. `enc` None =
/// MJPEG ridotto.
pub fn transcode_args(enc: Option<&Encoder>, o: &Output, input: &str) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-probesize", "32", "-analyzeduration", "0", "-flags", "low_delay"].map(String::from).to_vec();
    let s = |v: &mut Vec<String>, items: &[&str]| v.extend(items.iter().map(|x| x.to_string()));
    let size = format!("{}:{}", o.width, o.height);
    let soft_scale = if o.scale { format!("scale={size}:flags=fast_bilinear,") } else { String::new() };
    let Some(e) = enc else {
        s(&mut a, &["-f", "mpjpeg", "-i", input]);
        let mut vf = soft_scale;
        vf.push_str("format=yuvj420p");
        s(&mut a, &["-vf", &vf, "-c:v", "mjpeg", "-q:v", &o.quality.to_string(), "-f", "mjpeg", "-flush_packets", "1", "pipe:1"]);
        return a;
    };
    let dev = render_node();
    // Decodifica (e ridimensionamento) nel chip video.
    let vf: Option<String> = match (e.family, e.gpu_pipeline) {
        (Family::Nvenc, true) => {
            s(&mut a, &["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
            o.scale.then(|| format!("scale_cuda={size}"))
        }
        (Family::Qsv, true) => {
            s(&mut a, &["-hwaccel", "qsv", "-hwaccel_output_format", "qsv", "-c:v", "mjpeg_qsv"]);
            o.scale.then(|| format!("scale_qsv=w={}:h={}", o.width, o.height))
        }
        (Family::Vaapi, true) => {
            s(&mut a, &["-hwaccel", "vaapi", "-hwaccel_output_format", "vaapi", "-hwaccel_device", &dev]);
            Some(if o.scale { format!("scale_vaapi=w={}:h={}:format=nv12", o.width, o.height) } else { "scale_vaapi=format=nv12".into() })
        }
        (Family::Vaapi, false) => {
            s(&mut a, &["-vaapi_device", &dev]);
            Some(format!("{soft_scale}format=nv12,hwupload"))
        }
        (Family::Software | Family::V4l2m2m, _) => Some(format!("{soft_scale}format=yuv420p")),
        _ => Some(format!("{soft_scale}format=nv12")),
    };
    s(&mut a, &["-f", "mpjpeg", "-i", input]);
    if let Some(vf) = vf {
        s(&mut a, &["-vf", &vf]);
    }
    s(&mut a, &["-c:v", &e.name]);
    let av1 = e.codec == VideoCodec::Av1;
    match e.family {
        Family::Nvenc => s(&mut a, &["-preset", "p1", "-tune", "ull", "-rc", "cbr"]),
        Family::Qsv => s(&mut a, &["-preset", "veryfast", "-async_depth", "1"]),
        Family::Amf => s(&mut a, &["-usage", if av1 { "lowlatency" } else { "ultralowlatency" }, "-quality", "speed", "-rc", "cbr"]),
        Family::Vaapi => s(&mut a, &["-rc_mode", "CBR"]),
        Family::VideoToolbox => s(&mut a, &["-realtime", "1"]),
        Family::MediaFoundation => s(&mut a, &["-hw_encoding", "1", "-rate_control", "cbr", "-scenario", "display_remoting"]),
        Family::V4l2m2m => {}
        Family::Software => match e.name.as_str() {
            "libx264" => s(&mut a, &["-preset", "ultrafast", "-tune", "zerolatency"]),
            "libx265" => s(&mut a, &["-preset", "ultrafast", "-tune", "zerolatency", "-x265-params", "bframes=0:log-level=error"]),
            "libsvtav1" => s(&mut a, &["-preset", "12", "-svtav1-params", "pred-struct=1"]),
            _ => {}
        },
    }
    if !av1 && e.family != Family::V4l2m2m {
        s(&mut a, &["-bf", "0"]);
    }
    // ffmpeg conta 25 immagini al secondo (le JPEG non hanno orari): il
    // bitrate si corregge perché a ogni immagine tocchi la parte giusta.
    let fps = o.fps.clamp(1.0, abr::MAX_FPS);
    let k = ((f64::from(o.kbps) * 25.0 / fps) as u32).max(100);
    let gop = (fps.round() as u32).clamp(10, 120).to_string();
    s(&mut a, &["-g", &gop, "-b:v", &format!("{k}k")]);
    // SVT-AV1 vuole un massimo più alto del bitrate: senza tetto.
    if e.name != "libsvtav1" {
        s(&mut a, &["-maxrate", &format!("{k}k"), "-bufsize", &format!("{}k", (k / 2).max(100))]);
    }
    match e.codec {
        VideoCodec::H264 => s(&mut a, &["-bsf:v", "h264_metadata=aud=insert"]),
        VideoCodec::Hevc => s(&mut a, &["-bsf:v", "hevc_metadata=aud=insert"]),
        _ => {}
    }
    s(&mut a, &["-f", e.codec.ffmpeg_format(), "-flush_packets", "1", "pipe:1"]);
    a
}

/// Prova davvero i codificatori che ffmpeg conosce (una manciata di
/// immagini 1280×720 ridotte a 640×360): restano il migliore nel chip video
/// e quello del processore per ogni codec. Dura pochi secondi; si fa una
/// volta all'avvio del principale.
pub fn probe_encoders(exe: &Path) -> Vec<Encoder> {
    let listed = run_quiet(exe, &["-hide_banner", "-encoders"], None, Duration::from_secs(15)).map(|o| lanusb_core::text::decode(&o.stdout).into_owned()).unwrap_or_default();
    let known: Vec<&str> = listed.lines().filter_map(|l| l.split_whitespace().nth(1)).collect();
    let dir = std::env::temp_dir().join(format!("lanusb-probe-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let sample = dir.join("prova.mjpeg");
    let made = run_quiet(exe, &["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30", "-frames:v", "6", "-c:v", "mjpeg", "-q:v", "5", "-f", "mjpeg"], Some(&sample), Duration::from_secs(20));
    let mut found: Vec<Encoder> = Vec::new();
    if made.is_some_and(|o| o.status.success()) {
        // Lo stesso campione come lo riceve un gradino (parti multipart).
        let data = std::fs::read(&sample).unwrap_or_default();
        let mut split = MjpegSplitter::default();
        let parts: Vec<u8> = split.push(&data).iter().flat_map(|f| multipart_part(f).to_vec()).collect();
        let input = dir.join("prova.mpjpeg");
        let _ = std::fs::write(&input, parts);
        let out = Output { width: 640, height: 360, fps: 30.0, kbps: 1500, quality: 7, scale: true };
        for c in candidates() {
            if !known.contains(&c.name.as_str()) || found.iter().any(|f| f.codec == c.codec && f.hw == c.hw) {
                continue;
            }
            let args = transcode_args(Some(&c), &out, &input.to_string_lossy());
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let ok = run_quiet(exe, &args, None, Duration::from_secs(15)).is_some_and(|o| {
                let mut s = bitstream::Splitter::new(c.codec);
                let mut units = s.push(&o.stdout);
                units.extend(s.flush());
                o.status.success() && units.first().is_some_and(|u| u.key)
            });
            tracing::debug!("video: prova di {} ({:?}, tutto nel chip: {}): {}", c.name, c.family, c.gpu_pipeline, if ok { "funziona" } else { "no" });
            if ok {
                found.push(c);
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    found
}

/// Programma con un tempo massimo; `out_file` come ultimo argomento.
fn run_quiet(exe: &Path, args: &[&str], out_file: Option<&Path>, limit: Duration) -> Option<std::process::Output> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    if let Some(f) = out_file {
        cmd.arg(f);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let child = cmd.spawn().ok()?;
    let id = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(limit) {
        Ok(r) => r.ok(),
        Err(_) => {
            kill_pid(id);
            None
        }
    }
}

fn kill_pid(id: u32) {
    #[cfg(unix)]
    {
        let _ = std::process::Command::new("kill").args(["-9", &id.to_string()]).status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill").args(["/F", "/PID", &id.to_string()]).creation_flags(0x0800_0000).status();
    }
}

// ------------------------------------------------- invio adattivo

/// Un gradino concreto per una postazione.
#[derive(Debug, Clone, PartialEq)]
struct Rendition {
    out: Output,
    /// None = MJPEG.
    encoder: Option<Encoder>,
    /// Il flusso della webcam così com'è.
    passthrough: bool,
}

impl Rendition {
    fn codec(&self) -> VideoCodec {
        self.encoder.as_ref().map_or(VideoCodec::Mjpeg, |e| e.codec)
    }

    fn id(&self) -> String {
        let o = &self.out;
        match &self.encoder {
            Some(e) => format!("{}-{}x{}-{}fps-{}k", e.name, o.width, o.height, o.fps.round(), o.kbps),
            None => format!("mjpeg-{}x{}-q{}-{}fps", o.width, o.height, o.quality, o.fps.round()),
        }
    }
}

/// Cosa chiede la postazione.
#[derive(Debug, Clone, Default)]
pub struct SendOpts {
    /// Codec che la postazione sa decodificare (vuoto = solo MJPEG).
    pub accept: Vec<VideoCodec>,
    /// Codec che decodifica solo col processore (solo se scelti nelle impostazioni).
    pub accept_sw: Vec<VideoCodec>,
    /// Codec scelto nelle impostazioni della webcam.
    pub wanted: Option<VideoCodec>,
    /// Altezza massima utile alla postazione.
    pub max_height: Option<u32>,
    /// Immagini al secondo massime.
    pub max_fps: Option<u32>,
    /// Identifica questa visione per il riscontro della postazione.
    pub sid: Option<String>,
    /// false = sempre il flusso originale.
    pub adaptive: bool,
    /// Per il registro.
    pub client: String,
}

/// Parte multipart con le informazioni per il lettore.
pub fn video_part(f: &Frame, codec: VideoCodec, meta: &Meta, info: &str) -> Bytes {
    let mut h = format!("--{BOUNDARY}\r\nContent-Type: {}\r\nContent-Length: {}\r\n", codec.mime(), f.data.len());
    if codec != VideoCodec::Mjpeg {
        h.push_str(if f.key { "X-Key: 1\r\n" } else { "X-Key: 0\r\n" });
        if let Some(c) = &meta.codec_string {
            h.push_str(&format!("X-Codec: {c}\r\n"));
        }
    }
    if meta.width > 0 {
        h.push_str(&format!("X-Size: {}x{}\r\n", meta.width, meta.height));
    }
    if !info.is_empty() {
        h.push_str(&format!("X-Info: {info}\r\n"));
    }
    h.push_str("\r\n");
    let mut v = Vec::with_capacity(h.len() + f.data.len() + 2);
    v.extend_from_slice(h.as_bytes());
    v.extend_from_slice(&f.data);
    v.extend_from_slice(b"\r\n");
    Bytes::from(v)
}

/// Flusso per una postazione: sceglie codec e gradino, misura rete,
/// postazione e codificatore ogni secondo e cambia gradino per restare
/// sopra i 24 fps con la qualità più alta possibile. Manda sempre le
/// immagini più recenti.
pub fn adaptive_stream(hubs: Arc<VideoHubs>, base_key: String, base: Viewer, o: SendOpts) -> tokio::sync::mpsc::Receiver<Bytes> {
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(1);
    tokio::spawn(async move {
        if let Err(e) = send_adaptive(&hubs, &base_key, base, &o, &tx).await {
            tracing::info!("video {base_key} → {}: {e}", o.client);
        }
    });
    rx
}

struct Current {
    viewer: Viewer,
    rendition: Rendition,
    meta: Meta,
}

async fn next_of(c: &mut Option<Current>) -> Option<Frame> {
    match c {
        Some(c) => c.viewer.next().await,
        None => std::future::pending().await,
    }
}

async fn send_adaptive(hubs: &Arc<VideoHubs>, base_key: &str, mut base: Viewer, o: &SendOpts, tx: &tokio::sync::mpsc::Sender<Bytes>) -> Result<(), String> {
    // La prima immagine dice le misure della webcam.
    let first = tokio::time::timeout(FIRST_FRAME + Duration::from_secs(3), base.next()).await.ok().flatten().ok_or("nessuna immagine")?;
    let (sw, sh) = abr::jpeg_size(&first.data).unwrap_or((0, 0));
    base.first.push_front(first);
    let mut source_fps = 30.0;
    // Quanto fa la webcam: misurato nel primo mezzo secondo.
    {
        let n0 = base.produced();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let n = base.produced() - n0;
        if n > 0 {
            source_fps = (n as f64 * 2.0).clamp(1.0, abr::MAX_FPS);
        }
    }
    let encoders = hubs.encoders();
    let server: Vec<VideoCodec> = encoders.iter().filter(|e| e.hw || o.wanted == Some(e.codec)).map(|e| e.codec).collect();
    let mut codec = if sw == 0 || find_ffmpeg().is_none() { VideoCodec::Mjpeg } else { abr::pick_codec(&server, &o.accept, &o.accept_sw, o.wanted) };
    let cap_fps = |fps: f64| o.max_fps.map_or(fps, |m| fps.min(f64::from(m.max(1))));
    let build = |codec: VideoCodec, source_fps: f64| -> Vec<Rendition> {
        let enc = encoders.iter().find(|e| e.codec == codec && (e.hw || o.wanted == Some(codec))).cloned();
        abr::ladder(sh, o.max_height)
            .into_iter()
            .enumerate()
            .map(|(i, r)| {
                let (h, q) = r.map_or((sh, 5), |r| (r.height, r.quality));
                let w = if sh > 0 { ((u64::from(sw) * u64::from(h) / u64::from(sh)) as u32 + 1) & !1 } else { sw };
                // Sotto l'originale al massimo 60 fps: oltre non si vede la
                // differenza e si risparmia metà del lavoro.
                let fps = cap_fps(if i == 0 { source_fps } else { source_fps.min(60.0) });
                let out = Output { width: w, height: h, fps, kbps: abr::bitrate_kbps(codec, w, h, fps), quality: q, scale: r.is_some() };
                let passthrough = codec == VideoCodec::Mjpeg && r.is_none();
                Rendition { out, encoder: if codec == VideoCodec::Mjpeg { None } else { enc.clone() }, passthrough }
            })
            .collect()
    };
    let mut ladder = build(codec, source_fps);
    let mut why = String::new();
    // Si parte da 1080p (o meno) e si sale se c'è margine.
    let start = if o.adaptive { ladder.iter().position(|r| r.out.height <= 1080).unwrap_or(0) } else { 0 };
    let mut abr = abr::Abr::new(ladder.len(), start);
    abr.set_free_top(ladder[0].passthrough);
    // Qualità scelta a mano (gradino), dalla finestra di chi guarda.
    let mut manual: Option<usize> = None;
    // Il server non ci è riuscito poco fa con questa webcam: subito le
    // originali, senza fargli provare di nuovo a ridurle.
    let remembered = o.adaptive && ladder[0].passthrough && weak_server(base_key);
    if remembered {
        abr = abr::Abr::new(ladder.len(), 0);
        abr.set_free_top(true);
        abr.pin(0);
        why = ";originale".into();
        tracing::info!("video {base_key} → {}: immagini originali (il server non è riuscito a ridurle poco fa)", o.client);
    }
    let open = |r: &Rendition| -> Result<Current, String> {
        let viewer = if r.passthrough { base.resubscribe().ok_or("fine del flusso")? } else { hubs.rendition(base_key, r)? };
        let mut meta = viewer.meta();
        if meta.width == 0 || r.out.scale {
            meta.width = r.out.width;
            meta.height = r.out.height;
        }
        Ok(Current { viewer, rendition: r.clone(), meta })
    };
    let mut cur = open(&ladder[abr.rung()])?;
    let mut next: Option<Current> = None;
    tracing::info!("video {base_key} → {}: {}x{} {} ({}), {:.0} fps", o.client, cur.rendition.out.width, cur.rendition.out.height, codec.label(), cur.rendition.encoder.as_ref().map_or("MJPEG", |e| e.name.as_str()), source_fps);
    let mut queue: VecDeque<Frame> = VecDeque::new();
    let mut wait_key = false;
    let mut queued_at: Option<Instant> = None;
    let mut stalled = Duration::ZERO;
    let mut sent = 0u64;
    let mut last_gap: Option<Instant> = None;
    let min_gap = o.max_fps.map(|f| Duration::from_secs_f64(0.95 / f64::from(f.clamp(1, 120))));
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (mut base_n, mut cur_n) = (base.produced(), cur.viewer.produced());
    // Misure degli ultimi secondi (webcam, codificate, inviate): a 15-20 fps
    // un secondo solo sbaglia di 1-2 immagini e basta a far scendere di
    // gradino. Dopo un cambio si aspetta che il codificatore nuovo sia partito.
    let mut window: VecDeque<(f64, f64, f64, f64)> = VecDeque::new();
    let mut warmup = 2u32;
    loop {
        tokio::select! {
            f = cur.viewer.next() => {
                let Some(f) = f else {
                    if cur.rendition.passthrough {
                        return Err("fine del flusso".into());
                    }
                    // Il gradino si è fermato (codificatore rotto): MJPEG.
                    codec = VideoCodec::Mjpeg;
                    ladder = build(codec, source_fps);
                    abr = abr::Abr::new(ladder.len(), abr.rung().min(ladder.len() - 1));
                    abr.set_free_top(ladder[0].passthrough);
                    manual = None;
                    cur = open(&ladder[abr.rung()])?;
                    next = None;
                    queue.clear();
                    cur_n = cur.viewer.produced();
                    continue;
                };
                if cur.viewer.codec() == VideoCodec::Mjpeg {
                    if let (Some(g), Some(t)) = (min_gap, last_gap) {
                        if t.elapsed() < g {
                            continue;
                        }
                    }
                    last_gap = Some(Instant::now());
                    // Sempre la più recente.
                    queue.clear();
                    queue.push_back(f);
                } else {
                    if wait_key && !f.key {
                        continue;
                    }
                    wait_key = false;
                    queue.push_back(f);
                    // Rete ferma più di mezzo secondo: si ricomincia dal prossimo fotogramma chiave.
                    if queue.len() as f64 > (cur.rendition.out.fps / 2.0).max(8.0) {
                        queue.clear();
                        wait_key = true;
                    }
                }
                if queued_at.is_none() && !queue.is_empty() {
                    queued_at = Some(Instant::now());
                }
            }
            f = next_of(&mut next) => {
                match f {
                    // Cambio al primo fotogramma che si decodifica da solo.
                    Some(f) if f.key => {
                        if let Some(n) = next.take() {
                            cur = n;
                            cur_n = cur.viewer.produced().saturating_sub(1);
                            window.clear();
                            warmup = 2;
                            queue.clear();
                            wait_key = false;
                            queue.push_back(f);
                            queued_at.get_or_insert_with(Instant::now);
                        }
                    }
                    Some(_) => {}
                    None => next = None,
                }
            }
            permit = tx.reserve(), if !queue.is_empty() => {
                let Ok(permit) = permit else { return Ok(()) };
                if let Some(t) = queued_at.take() {
                    stalled += t.elapsed();
                }
                if let Some(f) = queue.pop_front() {
                    if f.key && cur.meta.codec_string.is_none() {
                        cur.meta.codec_string = cur.viewer.meta().codec_string;
                    }
                    let heights: Vec<String> = ladder.iter().map(|r| r.out.height.to_string()).collect();
                    let info = format!("{}/{};{}{};{}", abr.rung() + 1, ladder.len(), cur.rendition.encoder.as_ref().map_or("mjpeg", |e| e.name.as_str()), if why.is_empty() { ";" } else { why.as_str() }, heights.join(","));
                    permit.send(video_part(&f, cur.viewer.codec(), &cur.meta, &info));
                    sent += 1;
                }
                if !queue.is_empty() {
                    queued_at = Some(Instant::now());
                }
            }
            _ = tick.tick() => {
                if tx.is_closed() {
                    return Ok(());
                }
                let b = base.produced();
                let c = cur.viewer.produced();
                let src = cap_fps((b - base_n) as f64);
                let coded = !cur.rendition.passthrough;
                let encoder_fps = coded.then_some((c - cur_n) as f64);
                (base_n, cur_n) = (b, c);
                if src > 0.0 {
                    source_fps = src;
                }
                let fb = o.sid.as_deref().and_then(|s| hubs.recent_feedback(s));
                let expected = if coded { src.min(cur.rendition.out.fps) } else { src };
                let (sent_now, stalled_now) = (sent as f64, stalled.as_secs_f64().min(1.0));
                sent = 0;
                stalled = Duration::ZERO;
                if !o.adaptive || next.is_some() {
                    continue;
                }
                // Qualità scelta a mano: si fissa il gradino (anche se gli fps
                // calano); «Automatica» torna al regolatore.
                if let Some(f) = fb {
                    let want = f.quality.map(|h| if h == 0 { 0 } else { ladder.iter().position(|r| r.out.height <= h).unwrap_or(ladder.len() - 1) });
                    if want != manual {
                        manual = want;
                        let r = match want {
                            Some(r) => {
                                abr.pin(r);
                                why = ";scelta".into();
                                r
                            }
                            None => {
                                abr.unpin();
                                why.clear();
                                if ladder[0].passthrough && weak_server(base_key) {
                                    abr.pin(0);
                                    why = ";originale".into();
                                }
                                abr.rung()
                            }
                        };
                        tracing::info!("video {base_key} → {}: qualità {}", o.client, want.map_or("automatica".to_string(), |r| format!("{}x{} scelta a mano", ladder[r].out.width, ladder[r].out.height)));
                        if r != ladder.iter().position(|l| l.id() == cur.rendition.id()).unwrap_or(usize::MAX) {
                            match open(&ladder[r]) {
                                Ok(n) => next = Some(n),
                                Err(e) => tracing::warn!("video {base_key}: gradino non disponibile: {e}"),
                            }
                        }
                        window.clear();
                        warmup = 2;
                        continue;
                    }
                }
                if warmup > 0 {
                    warmup -= 1;
                    continue;
                }
                window.push_back((expected, encoder_fps.unwrap_or(f64::INFINITY), sent_now, stalled_now));
                if window.len() > 3 {
                    window.pop_front();
                }
                let avg = |f: fn(&(f64, f64, f64, f64)) -> f64| window.iter().map(f).sum::<f64>() / window.len() as f64;
                let sample = abr::AbrSample {
                    source_fps: avg(|w| w.0),
                    sent_fps: avg(|w| w.2),
                    stalled: avg(|w| w.3),
                    client_fps: fb.map(|f| f.fps),
                    client_busy: fb.map(|f| f.decode_ms * f.fps / 1000.0),
                    encoder_fps: encoder_fps.map(|_| avg(|w| w.1)),
                };
                if let Some((mut r, reason)) = abr.tick(&sample) {
                    // Il server non riesce a ridurre le immagini (processore
                    // debole, nessun codificatore nel chip): scendere ancora
                    // peggiora. Si mandano le immagini originali della webcam,
                    // copiate senza lavoro, e le riduce la postazione.
                    let originals = reason == abr::Bottleneck::Server && ladder[0].passthrough;
                    if originals {
                        abr.pin(0);
                        mark_weak_server(base_key);
                        r = 0;
                        tracing::warn!("video {base_key} → {}: il server non riesce a ridurre le immagini ({:.0}/{:.0} fps): immagini originali, le riduce la postazione", o.client, sample.encoder_fps.unwrap_or(0.0), sample.source_fps);
                    }
                    let target = &ladder[r];
                    tracing::info!("video {base_key} → {}: {}x{} {} ({reason:?}; inviate {:.0}/{:.0} fps, rete ferma {:.0}%)", o.client, target.out.width, target.out.height, codec.label(), sample.sent_fps, sample.source_fps, sample.stalled * 100.0);
                    why = format!(";{}", match reason {
                        _ if originals => "originale",
                        abr::Bottleneck::Network => "rete",
                        abr::Bottleneck::Client => "postazione",
                        abr::Bottleneck::Server => "server",
                        abr::Bottleneck::Headroom => "margine",
                    });
                    // Si cambia alla prima immagine del gradino nuovo che si
                    // decodifica da sola (in MJPEG: la prima).
                    match open(target) {
                        Ok(n) => next = Some(n),
                        Err(e) => tracing::warn!("video {base_key}: gradino non disponibile: {e}"),
                    }
                }
            }
        }
    }
}

/// Webcam per cui il server non è riuscito a ridurre le immagini, con
/// l'ora: per un'ora le visioni nuove partono dalle originali.
static WEAK_SERVER: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
const WEAK_SERVER_FOR: Duration = Duration::from_secs(3600);

fn weak_server(key: &str) -> bool {
    let mut v = WEAK_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(_, t)| t.elapsed() < WEAK_SERVER_FOR);
    v.iter().any(|(k, _)| k == key)
}

fn mark_weak_server(key: &str) {
    let mut v = WEAK_SERVER.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(k, _)| k != key);
    v.push((key.to_string(), Instant::now()));
}

/// Immagini di prova (JPEG minimo valido con un contatore nei commenti): servono a provare il trasporto senza webcam né ffmpeg.
async fn synthetic(hub: &Hub, fps: u32, idle_since: &mut Option<Instant>) -> Result<(), String> {
    let mut n = 0u64;
    let period = Duration::from_millis(1000 / fps.max(1) as u64);
    loop {
        if should_stop(hub, idle_since) {
            return Ok(());
        }
        n += 1;
        publish(hub, Frame::jpeg(test_jpeg(n)));
        tokio::time::sleep(period).await;
    }
}

/// Fotogrammi da fuori finché arrivano e qualcuno guarda.
async fn external(hub: &Hub, mut rx: broadcast::Receiver<Bytes>, idle_since: &mut Option<Instant>) {
    loop {
        if should_stop(hub, idle_since) {
            return;
        }
        match tokio::time::timeout(Duration::from_secs(1), rx.recv()).await {
            Ok(Ok(jpeg)) => publish(hub, Frame::jpeg(jpeg)),
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => {}
            Ok(Err(broadcast::error::RecvError::Closed)) => return,
            Err(_) => {} // nessuna immagine da un secondo: si controlla chi guarda
        }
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

    #[test]
    fn reads_parts_with_headers() {
        let meta = Meta { width: 1920, height: 1080, codec_string: Some("avc1.640028".into()), fps: 30.0 };
        let key = Frame { data: Bytes::from_static(&[0, 0, 0, 1, 9, 0xF0, 0, 0, 0, 1, 0x65, 1, 2]), key: true };
        let inter = Frame { data: Bytes::from_static(&[0, 0, 0, 1, 9, 0xF0, 0, 0, 0, 1, 0x41, 3]), key: false };
        let mut wire = video_part(&key, VideoCodec::H264, &meta, "1/5;h264_nvenc").to_vec();
        wire.extend_from_slice(&video_part(&inter, VideoCodec::H264, &meta, ""));
        wire.extend_from_slice(&video_part(&Frame::jpeg(test_jpeg(3)), VideoCodec::Mjpeg, &Meta::default(), ""));
        let mut r = PartReader::default();
        let mut got = Vec::new();
        for c in wire.chunks(5) {
            got.extend(r.push(c));
        }
        assert_eq!(got.len(), 3);
        assert_eq!((got[0].codec, got[0].key, got[0].size), (VideoCodec::H264, true, Some((1920, 1080))));
        assert_eq!(got[0].codec_string.as_deref(), Some("avc1.640028"));
        assert_eq!(got[0].info.as_deref(), Some("1/5;h264_nvenc"));
        assert_eq!(got[0].data, key.data);
        assert!(!got[1].key);
        assert_eq!((got[2].codec, got[2].key), (VideoCodec::Mjpeg, true));
        // Server vecchio senza lunghezze: si cercano i JPEG.
        let mut old = PartReader::default();
        let parts = old.push(&[b"--x\r\nContent-Type: image/jpeg\r\n\r\n".as_slice(), &test_jpeg(1), b"\r\n"].concat());
        assert_eq!(parts.len(), 1);
        assert_eq!(parts[0].data, test_jpeg(1));
    }

    #[test]
    fn capture_modes_in_arguments() {
        let m = CaptureMode { width: 3840, height: 2160, fps: 30.0, codec: abr::CaptureCodec::Mjpeg, pixel_format: None };
        let a = capture_args("dshow", "video=Cam", true, Some(&m)).join(" ");
        assert!(a.contains("-f dshow -vcodec mjpeg -rtbufsize 256M -video_size 3840x2160 -framerate 30 -i video=Cam -c:v copy"), "{a}");
        let f = encode_fallback(&capture_args("dshow", "video=Cam", true, Some(&m))).join(" ");
        assert!(!f.contains("-video_size") && !f.contains("-framerate") && f.contains("-c:v mjpeg -q:v 5"), "{f}");
        let raw = CaptureMode { width: 640, height: 480, fps: 0.0, codec: abr::CaptureCodec::Raw, pixel_format: Some("yuyv422".into()) };
        let v = capture_args("v4l2", "/dev/video0", false, Some(&raw)).join(" ");
        assert!(v.contains("-f v4l2 -input_format yuyv422 -video_size 640x480 -i /dev/video0 -c:v mjpeg"), "{v}");
    }

    #[test]
    fn encoder_arguments() {
        let o = Output { width: 1280, height: 720, fps: 60.0, kbps: 6000, quality: 7, scale: true };
        let nv = Encoder { codec: VideoCodec::Hevc, name: "hevc_nvenc".into(), family: Family::Nvenc, gpu_pipeline: true, hw: true };
        let a = transcode_args(Some(&nv), &o, "pipe:0").join(" ");
        assert!(a.contains("-hwaccel cuda -hwaccel_output_format cuda -f mpjpeg -i pipe:0 -vf scale_cuda=1280:720 -c:v hevc_nvenc -preset p1 -tune ull"), "{a}");
        // 6000 kbit/s a 60 fps, ffmpeg ne conta 25: 2500k.
        assert!(a.contains("-g 60 -b:v 2500k -maxrate 2500k -bufsize 1250k -bsf:v hevc_metadata=aud=insert -f hevc"), "{a}");
        let qsv = Encoder { codec: VideoCodec::Av1, name: "av1_qsv".into(), family: Family::Qsv, gpu_pipeline: false, hw: true };
        let q = transcode_args(Some(&qsv), &o, "pipe:0").join(" ");
        assert!(q.contains("-vf scale=1280:720:flags=fast_bilinear,format=nv12 -c:v av1_qsv") && q.contains("-f obu") && !q.contains("-bf"), "{q}");
        let mj = transcode_args(None, &Output { scale: true, ..o }, "pipe:0").join(" ");
        assert!(mj.contains("-f mpjpeg -i pipe:0 -vf scale=1280:720:flags=fast_bilinear,format=yuvj420p -c:v mjpeg -q:v 7 -f mjpeg"), "{mj}");
    }

    /// Webcam finta (ffmpeg) a 1280×720: la postazione chiede H.264 e lo riceve
    /// davvero, con fotogramma chiave all'inizio e stringa del codec.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn adaptive_h264_end_to_end() {
        let Some(ff) = find_ffmpeg() else { return };
        let encs = tokio::task::spawn_blocking(move || probe_encoders(&ff)).await.unwrap();
        if !encs.iter().any(|e| e.name == "libx264") {
            return;
        }
        let hubs = Arc::new(VideoHubs::default());
        hubs.set_encoders(encs);
        let exe = find_ffmpeg().unwrap();
        let base = hubs.watch("cam:t", || Ok(Source::Ffmpeg { exe, args: ffmpeg_args("lavfi", "testsrc2=size=1280x720:rate=30", false) })).unwrap();
        let opts = SendOpts { accept: vec![VideoCodec::H264], wanted: Some(VideoCodec::H264), adaptive: true, client: "prova".into(), ..Default::default() };
        let mut rx = adaptive_stream(hubs.clone(), "cam:t".into(), base, opts);
        let mut r = PartReader::default();
        let mut parts = Vec::new();
        let until = Instant::now() + Duration::from_secs(20);
        while parts.len() < 40 && Instant::now() < until {
            match tokio::time::timeout(Duration::from_secs(10), rx.recv()).await {
                Ok(Some(b)) => parts.extend(r.push(&b)),
                _ => break,
            }
        }
        assert!(parts.len() >= 40, "solo {} immagini", parts.len());
        assert!(parts.iter().all(|p| p.codec == VideoCodec::H264));
        assert!(parts[0].key, "il primo deve essere un fotogramma chiave");
        assert_eq!(parts[0].size, Some((1280, 720)));
        assert!(parts.iter().any(|p| p.codec_string.as_deref().is_some_and(|c| c.starts_with("avc1."))));
        assert!(parts[0].info.as_deref().unwrap_or("").contains("libx264"));
        // Il flusso compresso è molto più leggero dei JPEG.
        let avg: usize = parts.iter().skip(1).map(|p| p.data.len()).sum::<usize>() / (parts.len() - 1);
        assert!(avg < 40_000, "media {avg} byte");
    }

    /// Postazione lenta (legge 4 immagini al secondo): il server scende di
    /// gradino da solo; con max_h si parte già piccoli.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn adaptive_mjpeg_steps_down_for_a_slow_viewer() {
        let Some(exe) = find_ffmpeg() else { return };
        let hubs = Arc::new(VideoHubs::default());
        hubs.set_encoders(Vec::new());
        let base = hubs.watch("cam:s", || Ok(Source::Ffmpeg { exe, args: ffmpeg_args("lavfi", "testsrc2=size=1280x720:rate=30", false) })).unwrap();
        let small = hubs.watch("cam:s", || panic!("già avviato")).unwrap();
        let mut rx_small = adaptive_stream(hubs.clone(), "cam:s".into(), small, SendOpts { max_height: Some(360), adaptive: true, client: "piccola".into(), ..Default::default() });
        let mut rx = adaptive_stream(hubs.clone(), "cam:s".into(), base, SendOpts { adaptive: true, client: "lenta".into(), ..Default::default() });
        // Con max_h=360 le immagini sono 640×360.
        let mut r = PartReader::default();
        let mut got = None;
        while got.is_none() {
            let b = tokio::time::timeout(Duration::from_secs(20), rx_small.recv()).await.unwrap().unwrap();
            got = r.push(&b).into_iter().next();
        }
        assert_eq!(abr::jpeg_size(&got.unwrap().data), Some((640, 360)));
        drop(rx_small);
        let mut r = PartReader::default();
        let mut first_info = None;
        let mut stepped = false;
        let until = Instant::now() + Duration::from_secs(25);
        while Instant::now() < until && !stepped {
            let Ok(Some(b)) = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await else { break };
            for p in r.push(&b) {
                let rung = p.info.clone().unwrap_or_default().split(';').next().unwrap_or("").to_string();
                match &first_info {
                    None => first_info = Some(rung),
                    Some(f) if *f != rung => stepped = true,
                    _ => {}
                }
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        assert_eq!(first_info.as_deref(), Some("1/4"));
        assert!(stepped, "il gradino non è cambiato");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn quality_chosen_by_hand() {
        let Some(exe) = find_ffmpeg() else { return };
        let hubs = Arc::new(VideoHubs::default());
        hubs.set_encoders(Vec::new());
        let base = hubs.watch("cam:q", || Ok(Source::Ffmpeg { exe, args: ffmpeg_args("lavfi", "testsrc2=size=1280x720:rate=30", false) })).unwrap();
        let mut rx = adaptive_stream(hubs.clone(), "cam:q".into(), base, SendOpts { adaptive: true, sid: Some("|v1".into()), client: "mano".into(), ..Default::default() });
        let mut r = PartReader::default();
        let mut seen = None;
        let until = Instant::now() + Duration::from_secs(25);
        while Instant::now() < until {
            // Il lettore chiede 360p (anche se la rete regge l'originale).
            hubs.feedback("|v1", Feedback { fps: 30.0, decode_ms: 1.0, quality: Some(360) });
            let Ok(Some(b)) = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await else { break };
            for p in r.push(&b) {
                let info = p.info.clone().unwrap_or_default();
                // Gradini e altezze nelle informazioni del flusso.
                assert!(info.split(';').nth(3).is_some_and(|l| l.starts_with("720,")), "{info}");
                if info.contains(";scelta") && abr::jpeg_size(&p.data).is_some_and(|(_, h)| h == 360) {
                    seen = Some(info);
                }
            }
            if seen.is_some() {
                break;
            }
        }
        assert!(seen.is_some(), "la qualità scelta non è arrivata");
    }

    /// Le immagini ricevute si decodificano davvero con ffmpeg (tutti i
    /// codec che il ffmpeg di prova sa codificare).
    #[test]
    fn decoder_input_round_trip() {
        let Some(ff) = find_ffmpeg() else { return };
        for (codec, enc, bsf) in [(VideoCodec::H264, "libx264", "h264_metadata=aud=insert"), (VideoCodec::Hevc, "libx265", "hevc_metadata=aud=insert"), (VideoCodec::Av1, "libsvtav1", ""), (VideoCodec::Mjpeg, "mjpeg", "")] {
            let mut args = vec!["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30", "-frames:v", "12", "-c:v", enc];
            if codec != VideoCodec::Mjpeg {
                args.extend(["-g", "6"]);
            }
            if !bsf.is_empty() {
                args.extend(["-bsf:v", bsf]);
            }
            args.extend(["-f", codec.ffmpeg_format(), "pipe:1"]);
            let Ok(out) = std::process::Command::new(&ff).args(&args).output() else { continue };
            if !out.status.success() {
                continue; // codificatore assente in questo ffmpeg
            }
            let frames: Vec<Bytes> = if codec == VideoCodec::Mjpeg {
                MjpegSplitter::default().push(&out.stdout)
            } else {
                let mut s = bitstream::Splitter::new(codec);
                let mut u = s.push(&out.stdout);
                u.extend(s.flush());
                u.into_iter().map(|u| Bytes::from(u.data)).collect()
            };
            assert_eq!(frames.len(), 12, "{enc}");
            let input: Vec<u8> = decoder_preamble(codec).iter().copied().chain(frames.into_iter().flat_map(|data| decoder_bytes(&Part { data, codec, key: true, size: None, codec_string: None, info: None }))).collect();
            let mut child = spawn_decoder(codec, &["-pix_fmt", "gray", "-f", "rawvideo", "pipe:1"].map(String::from)).unwrap();
            let mut stdin = child.stdin.take().unwrap();
            let writer = std::thread::spawn(move || {
                use std::io::Write;
                let _ = stdin.write_all(&input);
            });
            let o = child.wait_with_output().unwrap();
            writer.join().unwrap();
            assert_eq!(o.stdout.len(), 320 * 180 * 12, "{enc}: {} byte", o.stdout.len());
        }
        assert_eq!(fit_size(Some((6144, 3456)), 3840, 2160), (3840, 2160));
        assert_eq!(fit_size(Some((1280, 720)), 3840, 2160), (1280, 720));
        assert_eq!(fit_size(Some((4000, 3000)), 3840, 2160), (2880, 2160));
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
        assert!(fa.data.starts_with(&[0xFF, 0xD8]) && fb.data.starts_with(&[0xFF, 0xD8]));
        assert_eq!(hubs.viewers(), vec![("cam".to_string(), 2)]);
        drop(a);
        assert_eq!(hubs.viewers(), vec![("cam".to_string(), 1)]);
    }
}
