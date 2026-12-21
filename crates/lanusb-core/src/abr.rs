//! **Video adattivo**: modalità di cattura della webcam (fino a 6K e
//! 120 fps), gradini di qualità e regolatore che sceglie, per ogni
//! postazione, il gradino più alto che mantiene almeno 24 immagini al
//! secondo.
//!
//! Il regolatore guarda tre cose, ogni secondo:
//! * **la rete** tra server e postazione: quanto il server resta in attesa
//!   che la postazione accetti i dati;
//! * **la postazione**: immagini mostrate davvero e tempo speso a
//!   decodificarle (lo riferisce la postazione);
//! * **il server**: se la ricodifica di un gradino ridotto tiene il passo.
//!
//! Scende subito quando non si arriva al minimo; risale con prudenza, dopo
//! un periodo stabile che raddoppia se il tentativo precedente è fallito.

use serde::{Deserialize, Serialize};

/// Massimi gestiti: 6K (6144×3456) e 120 immagini al secondo.
pub const MAX_WIDTH: u32 = 6144;
pub const MAX_HEIGHT: u32 = 3456;
pub const MAX_FPS: f64 = 120.0;
/// Immagini al secondo minime che il regolatore difende.
pub const MIN_FPS: f64 = 24.0;
/// Oltre questa misura, con fps sconosciuti, la scelta automatica non va.
const FULL_HD: u64 = 1920 * 1080;

// ------------------------------------------------------------ modalità

/// Come la webcam consegna le immagini.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureCodec {
    /// Già compresse in JPEG: il server le inoltra senza ricodificare.
    Mjpeg,
    /// Non compresse (YUYV, NV12…): il server le comprime.
    Raw,
}

/// Una modalità della webcam.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureMode {
    pub width: u32,
    pub height: u32,
    /// Immagini al secondo massime (0 = non note: il driver sceglie).
    pub fps: f64,
    pub codec: CaptureCodec,
    /// Formato da chiedere a ffmpeg per le modalità non compresse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixel_format: Option<String>,
}

impl CaptureMode {
    pub fn pixels(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    fn within_limits(&self) -> bool {
        self.width <= MAX_WIDTH && self.height <= MAX_HEIGHT && self.pixels() <= u64::from(MAX_WIDTH) * u64::from(MAX_HEIGHT)
    }

    /// «3840x2160@30» (come nelle impostazioni).
    pub fn label(&self) -> String {
        if self.fps > 0.0 {
            format!("{}x{}@{}", self.width, self.height, self.fps.round() as u32)
        } else {
            format!("{}x{}", self.width, self.height)
        }
    }
}

/// Modalità dall'elenco di DirectShow (`ffmpeg -f dshow -list_options true`):
/// `vcodec=mjpeg  min s=1920x1080 fps=5 max s=1920x1080 fps=30.0003`.
pub fn parse_dshow_options(stderr: &str) -> Vec<CaptureMode> {
    let mut out: Vec<CaptureMode> = Vec::new();
    for line in stderr.lines() {
        let (codec, pixfmt) = if let Some(v) = field(line, "vcodec=") {
            if v != "mjpeg" {
                continue; // H.264 e altri: non gestiti (si resta sul JPEG)
            }
            (CaptureCodec::Mjpeg, None)
        } else if let Some(p) = field(line, "pixel_format=") {
            (CaptureCodec::Raw, Some(p.to_string()))
        } else {
            continue;
        };
        let Some(max) = line.split("max ").nth(1) else { continue };
        let Some((w, h)) = field(max, "s=").and_then(parse_size) else { continue };
        let fps = field(max, "fps=").and_then(|f| f.parse::<f64>().ok()).unwrap_or(0.0);
        let m = CaptureMode { width: w, height: h, fps, codec, pixel_format: pixfmt };
        if !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Modalità dall'elenco di V4L2 (`ffmpeg -f v4l2 -list_formats all`):
/// `Compressed: mjpeg : Motion-JPEG : 1920x1080 1280x720` (senza fps).
pub fn parse_v4l2_formats(stderr: &str) -> Vec<CaptureMode> {
    let mut out = Vec::new();
    for line in stderr.lines() {
        let compressed = line.contains("Compressed");
        let label = if compressed { "Compressed" } else { "Raw" };
        let Some((_, rest)) = line.split_once(label) else { continue };
        let parts: Vec<&str> = rest.trim_start_matches([' ', ':']).split(" : ").map(str::trim).collect();
        if parts.len() < 3 {
            continue;
        }
        let name = parts[0];
        let codec = if compressed {
            if !name.eq_ignore_ascii_case("mjpeg") {
                continue;
            }
            CaptureCodec::Mjpeg
        } else {
            CaptureCodec::Raw
        };
        for s in parts[parts.len() - 1].split_whitespace() {
            if let Some((w, h)) = parse_size(s) {
                out.push(CaptureMode { width: w, height: h, fps: 0.0, codec, pixel_format: (codec == CaptureCodec::Raw).then(|| name.to_string()) });
            }
        }
    }
    out
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let i = line.find(key)?;
    line[i + key.len()..].split_whitespace().next()
}

fn parse_size(s: &str) -> Option<(u32, u32)> {
    let (w, h) = s.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Preferenza per la modalità (impostazione `video_mode` del dispositivo).
#[derive(Debug, Clone, PartialEq)]
pub enum ModePref {
    /// Massima risoluzione con almeno 24 fps, poi più fps.
    Auto,
    /// Più immagini al secondo possibile (almeno 720p, se c'è).
    MaxFps,
    /// Una modalità precisa («1920x1080@60»): la più vicina.
    Exact { width: u32, height: u32, fps: f64 },
}

impl ModePref {
    pub fn parse(s: Option<&str>) -> Self {
        let s = s.map(str::trim).unwrap_or("");
        match s.to_ascii_lowercase().as_str() {
            "" | "auto" => ModePref::Auto,
            "max_fps" | "max-fps" | "maxfps" | "fps" => ModePref::MaxFps,
            other => {
                let (size, fps) = other.split_once('@').map(|(a, b)| (a, b.parse().unwrap_or(0.0))).unwrap_or((other, 0.0));
                match parse_size(size) {
                    Some((width, height)) => ModePref::Exact { width, height, fps },
                    None => ModePref::Auto,
                }
            }
        }
    }
}

/// Sceglie la modalità di cattura. A parità si preferisce il JPEG (niente
/// ricodifica sul server). Fuori dai massimi (oltre 6K o 120 fps) non si va.
pub fn pick_mode(modes: &[CaptureMode], pref: &ModePref) -> Option<CaptureMode> {
    let ok: Vec<&CaptureMode> = modes.iter().filter(|m| m.within_limits()).collect();
    let fps = |m: &CaptureMode| if m.fps > 0.0 { m.fps.min(MAX_FPS) } else { 30.0 };
    let mjpeg = |m: &CaptureMode| u8::from(m.codec == CaptureCodec::Mjpeg);
    let pick = match pref {
        ModePref::Auto => {
            // Fps sconosciuti (Linux: ffmpeg non li dice) oltre il Full HD:
            // spesso sono modalità da foto a pochi fps (es. 4208x3120 di una
            // telecamera intraorale) che costringono il server a decodificare
            // immagini enormi per ogni gradino. Si scelgono solo a mano.
            let fluid: Vec<&&CaptureMode> = ok.iter().filter(|m| fps(m) >= MIN_FPS - 0.5 && (m.fps > 0.0 || m.pixels() <= FULL_HD)).collect();
            let pool: Vec<&CaptureMode> = if fluid.is_empty() { ok.clone() } else { fluid.into_iter().copied().collect() };
            pool.into_iter().max_by(|a, b| (a.pixels(), mjpeg(a)).cmp(&(b.pixels(), mjpeg(b))).then(fps(a).total_cmp(&fps(b))))
        }
        ModePref::MaxFps => {
            let hd: Vec<&CaptureMode> = ok.iter().copied().filter(|m| m.height >= 720).collect();
            let pool = if hd.is_empty() { ok.clone() } else { hd };
            pool.into_iter().max_by(|a, b| fps(a).total_cmp(&fps(b)).then((a.pixels(), mjpeg(a)).cmp(&(b.pixels(), mjpeg(b)))))
        }
        ModePref::Exact { width, height, fps: want } => {
            let want_px = f64::from(*width) * f64::from(*height);
            ok.into_iter().min_by(|a, b| {
                let d = |m: &CaptureMode| {
                    let px = (m.pixels() as f64 / want_px).ln().abs();
                    let f = if *want > 0.0 { (fps(m) / want).ln().abs() } else { 0.0 };
                    px * 4.0 + f - f64::from(mjpeg(m)) * 0.01
                };
                d(a).total_cmp(&d(b))
            })
        }
    };
    pick.cloned()
}

// ------------------------------------------------------------ codec

/// Come viaggiano le immagini verso la postazione.
///
/// * **MJPEG**: ogni immagine a sé. Nessuna ricodifica se la webcam lo dà
///   già (CPU del server a zero), latenza minima, ma molta rete (4K a 30
///   fps ≈ 150–300 Mbit/s).
/// * **H.264 / H.265 / AV1** con il chip video (NVIDIA, Intel, AMD, Apple,
///   VAAPI, Raspberry): 10–30 volte meno rete del MJPEG, CPU quasi a zero
///   sui due lati (codifica e decodifica nel chip). H.265 risparmia circa
///   un terzo rispetto a H.264, AV1 circa la metà.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    Mjpeg,
    H264,
    Hevc,
    Av1,
}

impl VideoCodec {
    pub const ALL: [VideoCodec; 4] = [VideoCodec::Mjpeg, VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1];

    pub fn name(self) -> &'static str {
        match self {
            VideoCodec::Mjpeg => "mjpeg",
            VideoCodec::H264 => "h264",
            VideoCodec::Hevc => "hevc",
            VideoCodec::Av1 => "av1",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mjpeg" | "jpeg" | "mjpg" => Some(VideoCodec::Mjpeg),
            "h264" | "avc" | "h.264" => Some(VideoCodec::H264),
            "hevc" | "h265" | "h.265" => Some(VideoCodec::Hevc),
            "av1" => Some(VideoCodec::Av1),
            _ => None,
        }
    }

    /// Elenco «h264,hevc» → codec (gli sconosciuti si ignorano).
    pub fn parse_list(s: &str) -> Vec<Self> {
        let mut v: Vec<Self> = s.split(',').filter_map(Self::parse).collect();
        v.dedup();
        v
    }

    /// Elenco «accept» della postazione: «av1,h264,sw:hevc» = AV1 e H.264
    /// nel chip video, H.265 solo col processore (usato solo se scelto
    /// nelle impostazioni della webcam). Restituisce (chip, processore).
    pub fn parse_accept(s: &str) -> (Vec<Self>, Vec<Self>) {
        let (sw, hw): (Vec<&str>, Vec<&str>) = s.split(',').map(str::trim).partition(|t| t.starts_with("sw:"));
        let hw = Self::parse_list(&hw.join(","));
        let sw = Self::parse_list(&sw.iter().map(|t| &t[3..]).collect::<Vec<_>>().join(","));
        (hw, sw)
    }

    /// Tipo della parte multipart.
    pub fn mime(self) -> &'static str {
        match self {
            VideoCodec::Mjpeg => "image/jpeg",
            VideoCodec::H264 => "video/h264",
            VideoCodec::Hevc => "video/hevc",
            VideoCodec::Av1 => "video/av1",
        }
    }

    pub fn from_mime(m: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| m.trim().eq_ignore_ascii_case(c.mime()))
    }

    pub fn label(self) -> &'static str {
        match self {
            VideoCodec::Mjpeg => "MJPEG",
            VideoCodec::H264 => "H.264",
            VideoCodec::Hevc => "H.265",
            VideoCodec::Av1 => "AV1",
        }
    }

    /// Formato grezzo di ffmpeg (`-f`).
    pub fn ffmpeg_format(self) -> &'static str {
        match self {
            VideoCodec::Mjpeg => "mjpeg",
            VideoCodec::H264 => "h264",
            VideoCodec::Hevc => "hevc",
            VideoCodec::Av1 => "obu",
        }
    }

    /// Bit per pixel rispetto a H.264 a pari qualità.
    fn efficiency(self) -> f64 {
        match self {
            VideoCodec::Mjpeg => 8.0,
            VideoCodec::H264 => 1.0,
            VideoCodec::Hevc => 0.65,
            VideoCodec::Av1 => 0.5,
        }
    }
}

/// Bitrate (kbit/s) di un gradino compresso: ~0.08 bit per pixel in H.264
/// a 1080p 30 fps; un po' meno per immagine quando sono di più (si
/// somigliano), un po' di più per pixel nelle immagini piccole (i dettagli
/// pesano di più) e meno in 4K/6K.
pub fn bitrate_kbps(codec: VideoCodec, width: u32, height: u32, fps: f64) -> u32 {
    let fps = fps.clamp(1.0, MAX_FPS);
    let size = (1920.0 * 1080.0 / (f64::from(width) * f64::from(height)).max(1.0)).powf(0.15);
    let bpp = 0.08 * (30.0 / fps).powf(0.35) * size * codec.efficiency();
    let kbps = f64::from(width) * f64::from(height) * fps * bpp / 1000.0;
    kbps.clamp(300.0, 150_000.0) as u32
}

/// Codec da usare: quello chiesto (se il server lo codifica e la
/// postazione lo decodifica, anche solo col processore: `client_sw`),
/// altrimenti il più efficiente che entrambi sanno fare nel chip video,
/// altrimenti MJPEG.
pub fn pick_codec(server: &[VideoCodec], client: &[VideoCodec], client_sw: &[VideoCodec], wanted: Option<VideoCodec>) -> VideoCodec {
    if let Some(w) = wanted {
        if w == VideoCodec::Mjpeg || (server.contains(&w) && (client.contains(&w) || client_sw.contains(&w))) {
            return w;
        }
    }
    [VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264].into_iter().find(|c| server.contains(c) && client.contains(c)).unwrap_or(VideoCodec::Mjpeg)
}

// ------------------------------------------------------------ gradini

/// Un gradino della scala: altezza massima e qualità JPEG di ffmpeg
/// (`-q:v`, 2 = ottima … 31 = pessima). Il gradino 0 è il flusso originale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rung {
    pub height: u32,
    pub quality: u8,
}

const STEPS: [(u32, u8); 7] = [(2160, 5), (1440, 5), (1080, 6), (720, 7), (540, 9), (360, 12), (240, 16)];

/// Scala per un flusso alto `source_height`: [originale, gradini più bassi…].
/// `max_height` (la postazione non accetta di più) toglie i gradini troppo
/// alti, originale compreso.
pub fn ladder(source_height: u32, max_height: Option<u32>) -> Vec<Option<Rung>> {
    let cap = max_height.filter(|h| *h > 0).unwrap_or(u32::MAX);
    let mut v: Vec<Option<Rung>> = Vec::new();
    if source_height <= cap {
        v.push(None);
    }
    v.extend(STEPS.iter().filter(|(h, _)| *h < source_height && *h <= cap).map(|&(height, quality)| Some(Rung { height, quality })));
    if v.is_empty() {
        // Postazione che vuole meno di 240 righe: il gradino più basso.
        v.push(Some(Rung { height: STEPS[STEPS.len() - 1].0.min(cap.max(120)), quality: 16 }));
    }
    v
}

/// Larghezza e altezza di un JPEG (dal segmento SOF), senza decodificarlo.
pub fn jpeg_size(j: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    if j.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    while i + 4 <= j.len() {
        if j[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = j[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xD8 || (0xD0..=0xD7).contains(&m) || m == 0x01 {
            i += 2;
            continue;
        }
        let len = usize::from(u16::from_be_bytes([j[i + 2], j[i + 3]]));
        // SOF0..SOF15 tranne DHT (C4), JPG (C8) e DAC (CC).
        if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
            let h = u16::from_be_bytes([*j.get(i + 5)?, *j.get(i + 6)?]);
            let w = u16::from_be_bytes([*j.get(i + 7)?, *j.get(i + 8)?]);
            return Some((u32::from(w), u32::from(h)));
        }
        if m == 0xDA {
            return None;
        }
        i += 2 + len;
    }
    None
}

// ------------------------------------------------------------ regolatore

/// Misure di un secondo per una postazione.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AbrSample {
    /// Immagini al secondo prodotte dalla webcam.
    pub source_fps: f64,
    /// Immagini al secondo spedite a questa postazione.
    pub sent_fps: f64,
    /// Quota del tempo in cui il server aspetta la rete (0..1).
    pub stalled: f64,
    /// Immagini al secondo mostrate dalla postazione (se lo dice).
    pub client_fps: Option<f64>,
    /// Quota del tempo che la postazione passa a decodificare (0..1).
    pub client_busy: Option<f64>,
    /// Gradino ridotto: immagini al secondo che il server riesce a ricodificare.
    pub encoder_fps: Option<f64>,
}

/// Perché si è cambiato gradino (per il registro e l'interfaccia).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bottleneck {
    Network,
    Client,
    Server,
    Headroom,
}

#[derive(Debug, Clone)]
pub struct Abr {
    rungs: usize,
    rung: usize,
    bad: u32,
    good: u32,
    hold: u32,
    /// Secondi stabili richiesti prima di provare a salire, per gradino.
    up_wait: Vec<u32>,
    /// Ultimo tentativo di salita: (gradino provato, gradino di partenza,
    /// secondi da allora).
    probing: Option<(usize, usize, u32)>,
    /// Gradino da cui si è scesi per un calo: appena c'è margine si torna
    /// subito lì, non un gradino alla volta.
    resume: Option<usize>,
    pub min_fps: f64,
    /// Fermo su un gradino (vedi [`Abr::pin`]): non cambia più.
    pinned: bool,
    /// Il gradino 0 non costa niente al server (immagini originali copiate):
    /// per tornarci non serve che il server riesca a ricodificare.
    free_top: bool,
}

const UP_WAIT_START: u32 = 3;
const UP_WAIT_MAX: u32 = 20;

impl Abr {
    /// `rungs` gradini (0 = il migliore), partendo da `start`.
    pub fn new(rungs: usize, start: usize) -> Self {
        let rungs = rungs.max(1);
        Self {
            rungs,
            rung: start.min(rungs - 1),
            bad: 0,
            good: 0,
            hold: 0,
            up_wait: vec![UP_WAIT_START; rungs],
            probing: None,
            resume: None,
            min_fps: MIN_FPS,
            pinned: false,
            free_top: false,
        }
    }

    /// Il gradino 0 è la copia delle immagini originali (niente lavoro sul server).
    pub fn set_free_top(&mut self, free: bool) {
        self.free_top = free;
    }

    /// Resta su `rung` finché non si chiama [`Abr::unpin`] (scelta a mano,
    /// o server che non riesce a ridurre le immagini).
    pub fn pin(&mut self, rung: usize) {
        self.rung = rung.min(self.rungs - 1);
        self.pinned = true;
    }

    /// Di nuovo automatico, dal gradino attuale.
    pub fn unpin(&mut self) {
        self.pinned = false;
        (self.bad, self.good, self.hold, self.probing, self.resume) = (0, 0, 2, None, None);
        self.up_wait.iter_mut().for_each(|w| *w = UP_WAIT_START);
    }

    pub fn pinned(&self) -> bool {
        self.pinned
    }

    pub fn rung(&self) -> usize {
        self.rung
    }

    /// Valuta un secondo di misure: Some((gradino nuovo, motivo)) se cambia.
    ///
    /// Si preferisce la qualità: 1-2 immagini al secondo sotto l'obiettivo
    /// non fanno scendere, e si scende solo dopo tre secondi di fila (due se
    /// si è sotto la metà). Dopo un calo si torna al gradino di prima appena
    /// ci sono tre secondi di margine.
    pub fn tick(&mut self, s: &AbrSample) -> Option<(usize, Bottleneck)> {
        if s.source_fps <= 0.0 || self.pinned {
            return None; // la webcam non manda, o gradino fissato: niente da regolare
        }
        if self.hold > 0 {
            self.hold -= 1;
        }
        if let Some((tried, _, t)) = self.probing.as_mut() {
            *t += 1;
            if *t > 5 {
                // Salita riuscita: si riparte dall'attesa breve.
                self.up_wait[*tried] = UP_WAIT_START;
                self.probing = None;
                if self.resume.is_some_and(|r| r >= self.rung) {
                    self.resume = None;
                }
            }
        }
        // Obiettivo: 24 fps, o quelli della webcam se ne fa meno; con un
        // margine di 2-3 immagini al secondo a favore della qualità.
        let target = s.source_fps.min(self.min_fps);
        let slack = (target * 0.1).max(2.5).min(target * 0.25);
        let client = s.client_fps.unwrap_or(f64::INFINITY);
        let encoder = s.encoder_fps.unwrap_or(f64::INFINITY);
        let delivered = s.sent_fps.min(client).min(encoder);
        let busy = s.client_busy.unwrap_or(0.0);
        let severe = delivered < target * 0.5;
        let bad = delivered < target - slack || busy > 0.92;
        if bad {
            self.good = 0;
            self.bad += 1;
            let failed_probe = self.probing.take();
            let due = if severe { 2 } else { 3 };
            if (self.bad >= due || failed_probe.is_some()) && self.hold == 0 && self.rung + 1 < self.rungs {
                if let Some((tried, _, _)) = failed_probe {
                    self.up_wait[tried] = (self.up_wait[tried] * 2).min(UP_WAIT_MAX);
                }
                let why = if encoder < target - slack {
                    Bottleneck::Server
                } else if busy > 0.85 || client < s.sent_fps * 0.8 {
                    Bottleneck::Client
                } else {
                    Bottleneck::Network
                };
                // Salita fallita: si torna dove si era (e non si ritenta
                // subito il salto lungo); altrimenti giù di uno (di due se
                // si è sotto la metà), ricordando da dove.
                self.rung = match failed_probe {
                    Some((_, from, _)) => {
                        self.resume = None;
                        from
                    }
                    None => {
                        self.resume = Some(self.resume.map_or(self.rung, |r| r.min(self.rung)));
                        (self.rung + if severe { 2 } else { 1 }).min(self.rungs - 1)
                    }
                };
                self.bad = 0;
                self.hold = 2;
                return Some((self.rung, why));
            }
            return None;
        }
        self.bad = 0;
        let up = self.resume.filter(|r| *r < self.rung).unwrap_or(self.rung.saturating_sub(1));
        // Margine: la rete non frena, la postazione non è al limite e il
        // server tiene il passo con la webcam (se per salire deve ricodificare).
        let server_ok = encoder >= s.source_fps.min(self.min_fps) - slack || (self.free_top && up == 0);
        let roomy = s.stalled < 0.3 && busy < 0.7 && server_ok && client >= s.sent_fps * 0.85;
        if roomy && self.rung > 0 && self.hold == 0 {
            self.good += 1;
            if self.good >= self.up_wait[up] {
                self.good = 0;
                self.probing = Some((up, self.rung, 0));
                self.rung = up;
                self.hold = 2;
                return Some((self.rung, Bottleneck::Headroom));
            }
        } else if !roomy {
            self.good = 0;
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dshow_modes_and_choice() {
        let out = "[dshow @ 0] DirectShow video device options (from video devices)\n\
            [dshow @ 0]  Pin \"Capture\" (alternative pin name \"0\")\n\
            [dshow @ 0]   vcodec=mjpeg  min s=3840x2160 fps=5 max s=3840x2160 fps=30\n\
            [dshow @ 0]   vcodec=mjpeg  min s=1920x1080 fps=5 max s=1920x1080 fps=120\n\
            [dshow @ 0]   vcodec=mjpeg  min s=7680x4320 fps=5 max s=7680x4320 fps=15\n\
            [dshow @ 0]   pixel_format=yuyv422  min s=640x480 fps=5 max s=640x480 fps=30\n\
            [dshow @ 0]   vcodec=h264  min s=3840x2160 fps=5 max s=3840x2160 fps=60\n";
        let m = parse_dshow_options(out);
        assert_eq!(m.len(), 4);
        assert_eq!(m[3].pixel_format.as_deref(), Some("yuyv422"));
        // 8K a 15 fps è oltre i limiti: 4K30 in JPEG.
        assert_eq!(pick_mode(&m, &ModePref::Auto).unwrap().label(), "3840x2160@30");
        assert_eq!(pick_mode(&m, &ModePref::MaxFps).unwrap().label(), "1920x1080@120");
        assert_eq!(pick_mode(&m, &ModePref::parse(Some("1920x1080@60"))).unwrap().label(), "1920x1080@120");
        assert_eq!(pick_mode(&m, &ModePref::parse(Some("640x480"))).unwrap().label(), "640x480@30");
    }

    #[test]
    fn sixk_is_allowed_and_slow_modes_lose() {
        let m = vec![
            CaptureMode { width: 6144, height: 3456, fps: 24.0, codec: CaptureCodec::Mjpeg, pixel_format: None },
            CaptureMode { width: 6144, height: 3456, fps: 10.0, codec: CaptureCodec::Raw, pixel_format: Some("nv12".into()) },
            CaptureMode { width: 3840, height: 2160, fps: 60.0, codec: CaptureCodec::Mjpeg, pixel_format: None },
        ];
        assert_eq!(pick_mode(&m, &ModePref::Auto).unwrap().label(), "6144x3456@24");
        // Solo modalità lente: si prende comunque la più grande.
        let slow = vec![CaptureMode { width: 4000, height: 3000, fps: 8.0, codec: CaptureCodec::Mjpeg, pixel_format: None }];
        assert_eq!(pick_mode(&slow, &ModePref::Auto).unwrap().width, 4000);
        assert_eq!(ModePref::parse(Some("max_fps")), ModePref::MaxFps);
        assert_eq!(ModePref::parse(Some("boh")), ModePref::Auto);
    }

    #[test]
    fn v4l2_formats() {
        let out = "[video4linux2,v4l2 @ 0x5] Compressed:       mjpeg :          Motion-JPEG : 3840x2160 1920x1080 1280x720\n\
                   [video4linux2,v4l2 @ 0x5] Raw       :     yuyv422 :           YUYV 4:2:2 : 640x480 1280x720\n\
                   [video4linux2,v4l2 @ 0x5] Compressed:        h264 :                H.264 : 1920x1080\n";
        let m = parse_v4l2_formats(out);
        assert_eq!(m.len(), 5);
        // Fps sconosciuti: in automatico non oltre il Full HD; il 4K si sceglie a mano.
        assert_eq!(pick_mode(&m, &ModePref::Auto).unwrap().label(), "1920x1080");
        assert_eq!(pick_mode(&m, &ModePref::parse(Some("3840x2160"))).unwrap().label(), "3840x2160");
        assert_eq!(m[3].pixel_format.as_deref(), Some("yuyv422"));
        // Telecamera con modalità da foto: niente 13 megapixel in automatico.
        let cam = parse_v4l2_formats("[video4linux2,v4l2 @ 0x5] Compressed:       mjpeg :          Motion-JPEG : 4208x3120 3840x2160 1920x1080 1280x720 640x480\n");
        assert_eq!(pick_mode(&cam, &ModePref::Auto).unwrap().label(), "1920x1080");
        // Solo modalità grandi: se ne prende comunque una.
        let big = parse_v4l2_formats("[video4linux2,v4l2 @ 0x5] Compressed:       mjpeg :          Motion-JPEG : 4208x3120 3840x2160\n");
        assert!(pick_mode(&big, &ModePref::Auto).is_some());
    }

    #[test]
    fn codecs() {
        assert_eq!(VideoCodec::parse_list("h265,h264,boh,av1"), vec![VideoCodec::Hevc, VideoCodec::H264, VideoCodec::Av1]);
        let hw = [VideoCodec::H264, VideoCodec::Hevc];
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1], &[], None), VideoCodec::Hevc);
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264], &[], None), VideoCodec::H264);
        assert_eq!(pick_codec(&[], &[VideoCodec::H264], &[], None), VideoCodec::Mjpeg);
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264, VideoCodec::Hevc], &[], Some(VideoCodec::Mjpeg)), VideoCodec::Mjpeg);
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264], &[], Some(VideoCodec::Av1)), VideoCodec::H264);
        // Scelto nelle impostazioni: va bene anche la decodifica col processore.
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264], &[VideoCodec::Hevc], Some(VideoCodec::Hevc)), VideoCodec::Hevc);
        assert_eq!(pick_codec(&hw, &[VideoCodec::H264], &[VideoCodec::Hevc], None), VideoCodec::H264);
        assert_eq!(VideoCodec::parse_accept("av1, h264,sw:hevc,sw:zzz"), (vec![VideoCodec::Av1, VideoCodec::H264], vec![VideoCodec::Hevc]));
        assert_eq!(VideoCodec::from_mime("video/hevc"), Some(VideoCodec::Hevc));
        // 1080p30 in H.264 ≈ 5 Mbit/s; H.265 meno; 6K a 120 fps resta sotto il tetto.
        let b = bitrate_kbps(VideoCodec::H264, 1920, 1080, 30.0);
        assert!((4_000..6_000).contains(&b), "{b}");
        assert!(bitrate_kbps(VideoCodec::Hevc, 1920, 1080, 30.0) < b);
        assert!(bitrate_kbps(VideoCodec::H264, 6144, 3456, 120.0) <= 150_000);
        // 360p30 ≈ 0.8 Mbit/s; 4K30 ≈ 16 Mbit/s.
        let small = bitrate_kbps(VideoCodec::H264, 640, 360, 30.0);
        assert!((700..1_000).contains(&small), "{small}");
        let uhd = bitrate_kbps(VideoCodec::H264, 3840, 2160, 30.0);
        assert!((14_000..19_000).contains(&uhd), "{uhd}");
    }

    #[test]
    fn ladders() {
        let l = ladder(2160, None);
        assert_eq!(l[0], None);
        assert_eq!(l[1].unwrap().height, 1440);
        assert_eq!(l.last().unwrap().unwrap().height, 240);
        // 6K: c'è anche il gradino 2160.
        assert_eq!(ladder(3456, None)[1].unwrap().height, 2160);
        // La postazione accetta al massimo 1080 righe: niente originale 4K.
        let c = ladder(2160, Some(1080));
        assert_eq!(c[0].unwrap().height, 1080);
        assert_eq!(ladder(16, None), vec![None]);
    }

    #[test]
    fn jpeg_dimensions() {
        // SOF0 di un JPEG 640x360 dopo un segmento APP0.
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x00, 0x00];
        j.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0x68, 0x02, 0x80, 0x03]);
        j.extend_from_slice(&[0u8; 12]);
        assert_eq!(jpeg_size(&j), Some((640, 360)));
        assert_eq!(jpeg_size(b"nope"), None);
    }

    fn sample(sent: f64, stalled: f64) -> AbrSample {
        AbrSample { source_fps: 60.0, sent_fps: sent, stalled, ..Default::default() }
    }

    #[test]
    fn slow_network_steps_down_then_recovers() {
        let mut a = Abr::new(5, 0);
        // Rete lenta: 15 fps su 24. Dopo tre secondi giù di un gradino.
        assert_eq!(a.tick(&sample(15.0, 0.9)), None);
        assert_eq!(a.tick(&sample(15.0, 0.9)), None);
        assert_eq!(a.tick(&sample(15.0, 0.9)), Some((1, Bottleneck::Network)));
        // Sotto la metà: giù di due, dopo due secondi (e la pausa).
        let downs: Vec<_> = (0..3).filter_map(|_| a.tick(&sample(8.0, 0.9))).collect();
        assert_eq!(downs, vec![(3, Bottleneck::Network)]);
        // Ora 40 fps ma la rete è al limite: si resta.
        for _ in 0..20 {
            assert_eq!(a.tick(&sample(40.0, 0.6)), None);
        }
        // La rete si libera: dopo 3 s stabili si torna subito al massimo,
        // non un gradino alla volta.
        let ups: Vec<_> = (0..4).filter_map(|_| a.tick(&sample(60.0, 0.05))).collect();
        assert_eq!(ups, vec![(0, Bottleneck::Headroom)]);
    }

    #[test]
    fn one_or_two_fps_short_keeps_the_quality() {
        let mut a = Abr::new(4, 0);
        for _ in 0..30 {
            assert_eq!(a.tick(&sample(22.0, 0.5)), None);
        }
        assert_eq!(a.rung(), 0);
        // Webcam a 15 fps: l'obiettivo è 15, non 24.
        let mut w = Abr::new(3, 0);
        for _ in 0..10 {
            assert_eq!(w.tick(&AbrSample { source_fps: 15.0, sent_fps: 13.0, ..Default::default() }), None);
        }
    }

    #[test]
    fn failed_probe_doubles_the_wait() {
        let mut a = Abr::new(4, 2);
        for _ in 0..3 {
            a.tick(&sample(60.0, 0.0));
        }
        assert_eq!(a.rung(), 1);
        for _ in 0..2 {
            a.tick(&sample(60.0, 0.0));
        }
        // Il gradino più alto non regge: si torna giù subito...
        assert_eq!(a.tick(&sample(10.0, 0.9)), Some((2, Bottleneck::Network)));
        // ...e il prossimo tentativo arriva dopo 6 s, non 3.
        let mut n = 0;
        while a.rung() == 2 && n < 40 {
            a.tick(&sample(60.0, 0.0));
            n += 1;
        }
        assert!((6..=10).contains(&n), "{n}");
        // Dopo molti tentativi falliti si riprova comunque entro 20 s.
        let mut b = Abr::new(3, 1);
        for _ in 0..8 {
            while b.rung() == 1 {
                b.tick(&sample(60.0, 0.0));
            }
            b.tick(&sample(5.0, 1.0));
        }
        let mut n = 0;
        while b.rung() == 1 && n < 60 {
            b.tick(&sample(60.0, 0.0));
            n += 1;
        }
        assert!(n <= UP_WAIT_MAX + 3, "{n}");
    }

    #[test]
    fn back_to_originals_without_the_server() {
        // Gradino ridotto: il server ricodifica a fatica (18 fps), ma il
        // gradino 0 è la copia delle originali: si torna lì.
        let mut a = Abr::new(4, 1);
        a.set_free_top(true);
        let s = AbrSample { source_fps: 30.0, sent_fps: 30.0, encoder_fps: Some(23.0), ..Default::default() };
        let ups: Vec<_> = (0..4).filter_map(|_| a.tick(&s)).collect();
        assert_eq!(ups, vec![(0, Bottleneck::Headroom)]);
        // Senza: si resta (salire chiederebbe al server ancora più lavoro).
        let mut b = Abr::new(4, 2);
        let s = AbrSample { encoder_fps: Some(15.0), ..s };
        for _ in 0..10 {
            b.tick(&s);
        }
        assert_eq!(b.rung(), 3);
    }

    #[test]
    fn manual_pin_and_back_to_auto() {
        let mut a = Abr::new(4, 0);
        a.pin(2);
        for _ in 0..10 {
            assert_eq!(a.tick(&sample(60.0, 0.0)), None);
        }
        a.unpin();
        let ups: Vec<_> = (0..8).filter_map(|_| a.tick(&sample(60.0, 0.0))).collect();
        assert_eq!(ups.first(), Some(&(1, Bottleneck::Headroom)));
    }

    #[test]
    fn slow_client_and_server_are_told_apart() {
        let mut a = Abr::new(4, 0);
        let c = AbrSample { source_fps: 30.0, sent_fps: 30.0, client_fps: Some(10.0), client_busy: Some(0.99), ..Default::default() };
        a.tick(&c);
        assert_eq!(a.tick(&c), Some((2, Bottleneck::Client)));
        let mut b = Abr::new(4, 1);
        let s = AbrSample { source_fps: 30.0, sent_fps: 15.0, encoder_fps: Some(15.0), ..Default::default() };
        b.tick(&s);
        b.tick(&s);
        assert_eq!(b.tick(&s).map(|x| x.1), Some(Bottleneck::Server));
        // Server che non ce la fa: si torna all'originale e lì si resta.
        b.pin(0);
        assert_eq!(b.rung(), 0);
        for _ in 0..20 {
            assert_eq!(b.tick(&s), None);
        }
    }
}
