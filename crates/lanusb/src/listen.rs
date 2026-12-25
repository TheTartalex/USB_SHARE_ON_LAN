//! **Audio in rete sulla postazione** (`lanusb audio DISPOSITIVO`): il suono
//! del microfono (o della scheda audio) del principale va agli altoparlanti
//! di questo PC, a un microfono virtuale che i programmi vedono come vero
//! (Zoom, Teams, Discord, OBS, il programma di registrazione) o in un file.
//!
//! * Linux: microfono virtuale «LanUSB Microfono» con PipeWire/PulseAudio
//!   (`module-pipe-source`); altoparlanti con `pacat` o `aplay`.
//! * Windows: si suona nell'uscita di un cavo audio virtuale (il driver di
//!   LanUSB, VB-CABLE, Voicemeeter…): il suo ingresso è il microfono.
//! * Ovunque: file WAV e, per OBS, l'indirizzo locale `/audio.wav`.

use crate::client::ApiClient;
use lanusb_core::audio::AudioFormat;
#[cfg(unix)]
use lanusb_core::audio::VIRTUAL_MIC;
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;

/// Dove va il suono.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Speakers,
    VirtualMic,
    /// Uscita audio di questo PC il cui nome contiene questo testo.
    Output(String),
    File(PathBuf),
}

impl Target {
    pub fn parse(s: &str) -> Self {
        match s.to_lowercase().as_str() {
            "speakers" | "altoparlanti" | "play" | "" => Target::Speakers,
            "mic" | "microfono" | "virtual" => Target::VirtualMic,
            _ if s.to_lowercase().ends_with(".wav") => Target::File(PathBuf::from(s)),
            _ => Target::Output(s.to_string()),
        }
    }
}

/// Riceve l'audio del dispositivo `key` e lo manda a `target` finché il
/// flusso dura o `stop` finisce.
pub async fn run(api: &ApiClient, key: &str, label: &str, client: &str, target: Target, wanted: AudioFormat, stop: impl std::future::Future<Output = ()>) -> anyhow::Result<()> {
    let mut sink = Sink::open(&target, wanted)?;
    let format = sink.format();
    let mut r = api.audio_request(key, client, &format, true).await?;
    println!("{}", lanusb_core::tr!(format!("Audio di «{label}» → {} ({} Hz, {} canali). CTRL+C per fermare.", sink.describe(), format.rate, format.channels), format!("Audio of “{label}” → {} ({} Hz, {} channels). CTRL+C to stop.", sink.describe(), format.rate, format.channels)));
    tokio::pin!(stop);
    let mut aligner = Aligner::new(format);
    loop {
        tokio::select! {
            _ = &mut stop => break,
            c = r.chunk() => match c? {
                Some(c) => {
                    for block in aligner.push(&c) {
                        sink.write(&block).await?;
                    }
                }
                None => anyhow::bail!(lanusb_core::tr!("il server ha chiuso l'audio", "the server closed the audio")),
            },
        }
    }
    sink.finish().await
}

/// La rete spezza il flusso dove capita: si scrive solo a campioni interi
/// (PulseAudio si ferma se riceve mezzo campione) e a blocchi di al massimo
/// 4 KiB, che una FIFO scrive tutti insieme.
pub struct Aligner {
    carry: Vec<u8>,
    frame: usize,
    block: usize,
}

impl Aligner {
    pub fn new(f: AudioFormat) -> Self {
        let frame = f.frame_bytes().max(1);
        Self { carry: Vec::new(), frame, block: (4096 / frame).max(1) * frame }
    }

    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.carry.extend_from_slice(data);
        let whole = self.carry.len() - self.carry.len() % self.frame;
        let rest = self.carry.split_off(whole);
        let ready = std::mem::replace(&mut self.carry, rest);
        ready.chunks(self.block).map(<[u8]>::to_vec).collect()
    }
}

#[allow(clippy::large_enum_variant)]
enum Sink {
    File { f: std::fs::File, path: PathBuf, format: AudioFormat, bytes: u64 },
    /// Programma che legge i campioni dallo stdin (pacat, aplay).
    #[cfg_attr(windows, allow(dead_code))]
    Pipe { child: tokio::process::Child, what: String, format: AudioFormat },
    /// FIFO letta dal microfono virtuale di PipeWire/PulseAudio.
    #[cfg(unix)]
    Fifo { f: std::fs::File, module: String, path: PathBuf, format: AudioFormat },
    #[cfg(windows)]
    Device(win::Player),
}

impl Sink {
    fn open(target: &Target, wanted: AudioFormat) -> anyhow::Result<Self> {
        match target {
            Target::File(p) => {
                use std::io::Write;
                let mut f = std::fs::File::create(p)?;
                f.write_all(&wanted.wav_header())?;
                Ok(Sink::File { f, path: p.clone(), format: wanted, bytes: 0 })
            }
            #[cfg(windows)]
            Target::Speakers => Ok(Sink::Device(win::Player::open(None, wanted)?)),
            #[cfg(windows)]
            Target::Output(name) => Ok(Sink::Device(win::Player::open(Some(name), wanted)?)),
            #[cfg(windows)]
            Target::VirtualMic => {
                let outs = win::outputs();
                let Some((out, mic)) = lanusb_core::audio::pick_virtual_cable(&outs) else {
                    anyhow::bail!(lanusb_core::tr!(
                        "nessun cavo audio virtuale su questo PC: installa VB-CABLE (gratuito) o il driver audio virtuale e riprova; poi nel programma scegli il suo microfono",
                        "no virtual audio cable on this PC: install VB-CABLE (free) or the virtual audio driver and try again; then pick its microphone in your program"
                    ));
                };
                println!("{}", lanusb_core::tr!(format!("Nei programmi scegli il microfono «{mic}»."), format!("In your programs pick the microphone “{mic}”.")));
                Ok(Sink::Device(win::Player::open(Some(&out), wanted)?))
            }
            #[cfg(unix)]
            Target::VirtualMic => linux_mic(wanted),
            #[cfg(unix)]
            Target::Speakers | Target::Output(_) => linux_player(target, wanted),
        }
    }

    fn format(&self) -> AudioFormat {
        match self {
            Sink::File { format, .. } | Sink::Pipe { format, .. } => *format,
            #[cfg(unix)]
            Sink::Fifo { format, .. } => *format,
            #[cfg(windows)]
            Sink::Device(p) => p.format,
        }
    }

    fn describe(&self) -> String {
        match self {
            Sink::File { path, .. } => path.display().to_string(),
            Sink::Pipe { what, .. } => what.clone(),
            #[cfg(unix)]
            Sink::Fifo { .. } => lanusb_core::tr!(format!("«{VIRTUAL_MIC}»"), format!("“{VIRTUAL_MIC}”")),
            #[cfg(windows)]
            Sink::Device(p) => lanusb_core::tr!(format!("«{}»", p.name), format!("“{}”", p.name)),
        }
    }

    async fn write(&mut self, pcm: &[u8]) -> anyhow::Result<()> {
        use tokio::io::AsyncWriteExt;
        match self {
            Sink::File { f, bytes, .. } => {
                use std::io::Write;
                f.write_all(pcm)?;
                *bytes += pcm.len() as u64;
            }
            Sink::Pipe { child, what, .. } => {
                let stdin = child.stdin.as_mut().ok_or_else(|| anyhow::anyhow!("{what}"))?;
                stdin.write_all(pcm).await.map_err(|e| anyhow::anyhow!(lanusb_core::tr!(format!("{what} si è chiuso: {e}"), format!("{what} closed: {e}"))))?;
            }
            #[cfg(unix)]
            Sink::Fifo { f, .. } => {
                // Non bloccante: se nessun programma usa il microfono,
                // PipeWire/PulseAudio non legge e la FIFO si riempie; allora
                // si scarta (blocchi ≤ 4 KiB: scritti tutti o niente).
                use std::io::Write;
                match f.write(pcm) {
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(anyhow::anyhow!("{}", lanusb_core::tr!(format!("il microfono virtuale si è chiuso: {e}"), format!("the virtual microphone closed: {e}")))),
                }
            }
            #[cfg(windows)]
            Sink::Device(p) => p.push(pcm),
        }
        Ok(())
    }

    async fn finish(mut self) -> anyhow::Result<()> {
        match &mut self {
            Sink::File { f, bytes, .. } => {
                use std::io::{Seek, SeekFrom, Write};
                // Misure vere nell'intestazione, ora che si sanno.
                let data = u32::try_from(*bytes).unwrap_or(u32::MAX - 36);
                f.seek(SeekFrom::Start(4))?;
                f.write_all(&(data.saturating_add(36)).to_le_bytes())?;
                f.seek(SeekFrom::Start(40))?;
                f.write_all(&data.to_le_bytes())?;
            }
            Sink::Pipe { child, .. } => {
                drop(child.stdin.take());
                let _ = tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await;
                let _ = child.kill().await;
            }
            #[cfg(unix)]
            Sink::Fifo { module, path, .. } => {
                unload_mic(module, path);
                module.clear();
            }
            #[cfg(windows)]
            Sink::Device(_) => {}
        }
        Ok(())
    }
}

impl Drop for Sink {
    fn drop(&mut self) {
        // Uscita senza finish (errore di rete): il microfono virtuale si toglie.
        #[cfg(unix)]
        if let Sink::Fifo { module, path, .. } = self {
            unload_mic(module, path);
        }
    }
}

#[cfg(unix)]
fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

#[cfg(unix)]
fn linux_player(target: &Target, f: AudioFormat) -> anyhow::Result<Sink> {
    let device = match target {
        Target::Output(n) => Some(n.as_str()),
        _ => None,
    };
    let (exe, args, what): (PathBuf, Vec<String>, &str) = if let Some(p) = which("pacat") {
        let mut a = vec!["--playback".to_string(), "--raw".into(), format!("--format={}", f.ffmpeg_format()), format!("--rate={}", f.rate), format!("--channels={}", f.channels), "--latency-msec=60".into(), "--client-name=LanUSB".into()];
        if let Some(d) = device {
            a.push(format!("--device={d}"));
        }
        (p, a, "PulseAudio/PipeWire")
    } else if let Some(p) = which("aplay") {
        let fmt = if f.bits == 24 { "S24_3LE" } else { "S16_LE" };
        let mut a = vec!["-q".to_string(), "-t".into(), "raw".into(), "-f".into(), fmt.into(), "-r".into(), f.rate.to_string(), "-c".into(), f.channels.to_string(), "--buffer-time=100000".into()];
        if let Some(d) = device {
            a.extend(["-D".to_string(), d.to_string()]);
        }
        (p, a, "ALSA")
    } else {
        anyhow::bail!(lanusb_core::tr!("per ascoltare serve pacat (pulseaudio-utils) o aplay (alsa-utils)", "listening needs pacat (pulseaudio-utils) or aplay (alsa-utils)"));
    };
    let child = tokio::process::Command::new(&exe).args(&args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).kill_on_drop(true).spawn()?;
    Ok(Sink::Pipe { child, what: what.to_string(), format: f })
}

/// Microfono virtuale di PipeWire/PulseAudio: una FIFO letta da
/// `module-pipe-source`, che i programmi vedono come «LanUSB Microfono».
#[cfg(unix)]
fn linux_mic(f: AudioFormat) -> anyhow::Result<Sink> {
    if which("pactl").is_none() {
        anyhow::bail!(lanusb_core::tr!(
            "il microfono virtuale serve PipeWire o PulseAudio (comando pactl, pacchetto pulseaudio-utils)",
            "the virtual microphone needs PipeWire or PulseAudio (pactl command, pulseaudio-utils package)"
        ));
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(std::env::temp_dir);
    let path = dir.join(format!("lanusb-mic-{}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let out = std::process::Command::new("pactl")
        .args([
            "load-module",
            "module-pipe-source",
            &format!("source_name=lanusb_mic_{}", std::process::id()),
            &format!("file={}", path.display()),
            &format!("format={}", f.ffmpeg_format()),
            &format!("rate={}", f.rate),
            &format!("channels={}", f.channels),
            &format!("source_properties=device.description=\"{}\"", VIRTUAL_MIC.replace(' ', "\\ ")),
        ])
        .output()?;
    if !out.status.success() {
        anyhow::bail!(lanusb_core::tr!(format!("microfono virtuale non creato: {}", String::from_utf8_lossy(&out.stderr).trim()), format!("virtual microphone not created: {}", String::from_utf8_lossy(&out.stderr).trim())));
    }
    let module = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // Il modulo crea la FIFO e la apre in lettura; la si apre in scrittura
    // non bloccante (vedi `write`).
    let open = || -> std::io::Result<std::fs::File> {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&path)
    };
    let mut file = None;
    for _ in 0..30 {
        if let Ok(fh) = open() {
            file = Some(fh);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let Some(fh) = file else {
        unload_mic(&module, &path);
        anyhow::bail!(lanusb_core::tr!("il microfono virtuale non si apre", "the virtual microphone does not open"));
    };
    println!("{}", lanusb_core::tr!(format!("Microfono virtuale «{VIRTUAL_MIC}» pronto: sceglilo in Zoom, Teams, Discord, OBS o nelle impostazioni audio."), format!("Virtual microphone “{VIRTUAL_MIC}” ready: pick it in Zoom, Teams, Discord, OBS or in the sound settings.")));
    Ok(Sink::Fifo { f: fh, module, path, format: f })
}

#[cfg(unix)]
fn unload_mic(module: &str, path: &Path) {
    if !module.is_empty() {
        let _ = std::process::Command::new("pactl").args(["unload-module", module]).status();
    }
    let _ = std::fs::remove_file(path);
}

/// Windows: si suona in un'uscita audio con WASAPI (cpal).
#[cfg(windows)]
pub mod win {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use lanusb_core::audio::AudioFormat;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    /// Uscite audio di questo PC.
    pub fn outputs() -> Vec<String> {
        cpal::default_host().output_devices().map(|it| it.filter_map(|d| d.name().ok()).collect()).unwrap_or_default()
    }

    /// Ritardo massimo nel buffer: oltre si salta avanti.
    const MAX_MS: u32 = 200;

    pub struct Player {
        pub name: String,
        pub format: AudioFormat,
        buf: Arc<Mutex<VecDeque<f32>>>,
        max: usize,
        /// Il flusso di cpal vive in un suo thread (non è Send).
        _stop: std::sync::mpsc::Sender<()>,
    }

    impl Player {
        pub fn open(name: Option<&str>, wanted: AudioFormat) -> anyhow::Result<Self> {
            let host = cpal::default_host();
            let dev = match name {
                Some(n) => {
                    let n = n.to_lowercase();
                    host.output_devices()?.find(|d| d.name().map(|x| x.to_lowercase().contains(&n)).unwrap_or(false)).ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!(format!("uscita audio «{n}» non trovata"), format!("audio output “{n}” not found"))))?
                }
                None => host.default_output_device().ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("nessuna uscita audio su questo PC", "no audio output on this PC")))?,
            };
            let dev_name = dev.name().unwrap_or_else(|_| "?".into());
            let cfg = dev.default_output_config()?;
            // Il server manda già frequenza e canali dell'uscita: niente
            // ricampionamento qui.
            let format = AudioFormat::from_query(Some(cfg.sample_rate().0), Some(cfg.channels()), Some(16));
            if format.rate != cfg.sample_rate().0 {
                anyhow::bail!("{}", lanusb_core::tr!(format!("frequenza dell'uscita non gestita: {} Hz", cfg.sample_rate().0), format!("unsupported output rate: {} Hz", cfg.sample_rate().0)));
            }
            let _ = wanted;
            let buf: Arc<Mutex<VecDeque<f32>>> = Arc::default();
            let max = (format.rate * MAX_MS / 1000) as usize * format.channels as usize;
            let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
            let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
            let b2 = buf.clone();
            let sample_format = cfg.sample_format();
            let config: cpal::StreamConfig = cfg.into();
            std::thread::Builder::new().name("lanusb-audio-out".into()).spawn(move || {
                let err = |e| tracing::warn!("uscita audio: {e}");
                let fill = move |out: &mut dyn FnMut(usize, f32), len: usize| {
                    let mut g = b2.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for i in 0..len {
                        out(i, g.pop_front().unwrap_or(0.0));
                    }
                };
                let stream = match sample_format {
                    cpal::SampleFormat::F32 => dev.build_output_stream(&config, move |d: &mut [f32], _| { let n = d.len(); fill(&mut |i, s| d[i] = s, n) }, err, None),
                    cpal::SampleFormat::I16 => dev.build_output_stream(&config, move |d: &mut [i16], _| { let n = d.len(); fill(&mut |i, s| d[i] = (s * 32767.0) as i16, n) }, err, None),
                    cpal::SampleFormat::I32 => dev.build_output_stream(&config, move |d: &mut [i32], _| { let n = d.len(); fill(&mut |i, s| d[i] = (s * 2_147_483_647.0) as i32, n) }, err, None),
                    other => {
                        let _ = ready_tx.send(Err(lanusb_core::tr!(format!("formato dell'uscita non gestito: {other:?}"), format!("unsupported output format: {other:?}"))));
                        return;
                    }
                };
                match stream.map_err(|e| e.to_string()).and_then(|s| s.play().map(|_| s).map_err(|e| e.to_string())) {
                    Ok(s) => {
                        let _ = ready_tx.send(Ok(()));
                        let _ = stop_rx.recv();
                        drop(s);
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                    }
                }
            })?;
            ready_rx.recv().map_err(|_| anyhow::anyhow!("uscita audio"))?.map_err(|e| anyhow::anyhow!(e))?;
            Ok(Self { name: dev_name, format, buf, max, _stop: stop_tx })
        }

        /// Campioni s16le in arrivo: in coda, saltando avanti se il ritardo cresce.
        pub fn push(&self, pcm: &[u8]) {
            let mut g = self.buf.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            g.extend(pcm.as_chunks::<2>().0.iter().map(|c| f32::from(i16::from_le_bytes(*c)) / 32768.0));
            if g.len() > self.max {
                let extra = g.len() - self.max / 2;
                let extra = extra - extra % self.format.channels as usize;
                g.drain(..extra);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligner_writes_whole_frames() {
        let mut a = Aligner::new(AudioFormat { rate: 48_000, channels: 2, bits: 24 });
        assert!(a.push(&[0; 5]).is_empty());
        let out = a.push(&[0; 9000]);
        assert!(out.iter().all(|b| b.len() % 6 == 0 && b.len() <= 4096), "{:?}", out.iter().map(Vec::len).collect::<Vec<_>>());
        assert_eq!(out.iter().map(Vec::len).sum::<usize>(), 9000);
        assert_eq!(a.carry.len(), 5);
    }

    #[test]
    fn targets() {
        assert_eq!(Target::parse("mic"), Target::VirtualMic);
        assert_eq!(Target::parse(""), Target::Speakers);
        assert_eq!(Target::parse("prova.WAV"), Target::File(PathBuf::from("prova.WAV")));
        assert_eq!(Target::parse("CABLE Input"), Target::Output("CABLE Input".into()));
    }

    #[tokio::test]
    async fn wav_file_gets_real_sizes() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.wav");
        let f = AudioFormat::default();
        let mut s = Sink::open(&Target::File(p.clone()), f).unwrap();
        s.write(&[1u8; 1920]).await.unwrap();
        s.write(&[2u8; 1920]).await.unwrap();
        s.finish().await.unwrap();
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 44 + 3840);
        assert_eq!(u32::from_le_bytes(b[40..44].try_into().unwrap()), 3840);
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 3876);
        assert_eq!(AudioFormat::parse_wav(&b).map(|x| x.0), Some(f));
    }
}
