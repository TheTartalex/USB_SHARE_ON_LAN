//! Scanner in AutoShare: le postazioni mandano richieste con le proprie
//! impostazioni, il principale le esegue in ordine e restituisce il file.
//!
//! * Windows: WIA (driver del produttore installato sul principale).
//! * Debian 13 / macOS: SANE (`scanimage`).

use crate::backend::{run, run_limited, BackendError, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScanSource {
    #[default]
    Flatbed,
    /// Pellicole e diapositive (unità per trasparenti, es. coperchio del V700).
    Transparency,
    Feeder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ColorMode {
    #[default]
    Color,
    Gray,
    BlackWhite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ScanFormat {
    #[default]
    Tiff,
    Png,
    Jpeg,
    Pdf,
}

impl ScanFormat {
    pub fn ext(self) -> &'static str {
        match self {
            ScanFormat::Tiff => "tiff",
            ScanFormat::Png => "png",
            ScanFormat::Jpeg => "jpg",
            ScanFormat::Pdf => "pdf",
        }
    }
    pub fn mime(self) -> &'static str {
        match self {
            ScanFormat::Tiff => "image/tiff",
            ScanFormat::Png => "image/png",
            ScanFormat::Jpeg => "image/jpeg",
            ScanFormat::Pdf => "application/pdf",
        }
    }
}

/// Area in millimetri dall'angolo in alto a sinistra.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScanArea {
    pub x_mm: f64,
    pub y_mm: f64,
    pub w_mm: f64,
    pub h_mm: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanSettings {
    pub source: ScanSource,
    pub dpi: u32,
    pub color: ColorMode,
    /// 8 o 16 bit per canale (1 per bianco e nero).
    pub bit_depth: u8,
    pub area: Option<ScanArea>,
    pub format: ScanFormat,
    /// Anteprima veloce: bassa risoluzione, JPEG, passa davanti in coda.
    pub preview: bool,
    /// Più foto sul vetro: ognuna trovata, raddrizzata e salvata a parte
    /// (dalla 0.4.3; i server precedenti lo ignorano).
    pub split: bool,
    /// Alimentatore: fronte e retro (dalla 0.4.4).
    pub duplex: bool,
    /// Alimentatore: scarta le pagine bianche (dalla 0.4.4).
    pub skip_blank: bool,
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self { source: ScanSource::Flatbed, dpi: 300, color: ColorMode::Color, bit_depth: 8, area: None, format: ScanFormat::Tiff, preview: false, split: false, duplex: false, skip_blank: false }
    }
}

impl ScanSettings {
    /// Impostazioni effettive (l'anteprima forza bassa risoluzione e JPEG).
    pub fn effective(&self) -> ScanSettings {
        let mut s = self.clone();
        if s.preview {
            s.dpi = s.dpi.min(75);
            s.format = ScanFormat::Jpeg;
            s.bit_depth = 8;
            s.split = false;
        }
        if s.color == ColorMode::BlackWhite {
            s.bit_depth = 1;
        }
        s
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        if !(50..=12800).contains(&self.dpi) {
            return Err(crate::tr!(format!("risoluzione {} dpi fuori dai limiti (50–12800)", self.dpi), format!("resolution {} dpi out of range (50–12800)", self.dpi)));
        }
        if ![1, 8, 16].contains(&self.bit_depth) {
            return Err(crate::tr!("profondità colore: 8 o 16 bit", "colour depth: 8 or 16 bit").into());
        }
        if self.bit_depth == 16 && matches!(self.format, ScanFormat::Jpeg) {
            return Err(crate::tr!("il JPEG non supporta 16 bit: usa TIFF o PNG", "JPEG does not support 16 bit: use TIFF or PNG").into());
        }
        if self.split && !self.preview {
            if self.source != ScanSource::Flatbed {
                return Err(crate::tr!("le foto separate si fanno solo dal piano", "separate photos only work from the flatbed").into());
            }
            if self.color == ColorMode::BlackWhite {
                return Err(crate::tr!("per separare le foto scegli colori o grigi", "to separate the photos choose colour or greyscale").into());
            }
        }
        if let Some(a) = self.area {
            if a.w_mm <= 0.0 || a.h_mm <= 0.0 || a.x_mm < 0.0 || a.y_mm < 0.0 {
                return Err(crate::tr!("area di scansione non valida", "invalid scan area").into());
            }
        }
        Ok(())
    }
}

/// Lo scanner da usare, come lo conosce il principale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanTarget {
    pub description: String,
    pub busid: String,
    /// Identificativo esplicito (nome SANE o ID WIA) dalle impostazioni.
    pub scanner_id: Option<String>,
}

/// Che cosa sa fare davvero uno scanner, come lo dichiara il suo driver.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanCaps {
    /// false: valori prudenti, lo scanner non ha (ancora) risposto.
    pub known: bool,
    /// Risoluzioni offerte, in ordine crescente.
    pub resolutions: Vec<u32>,
    /// 16 bit per canale.
    pub deep: bool,
    /// Vetro, in millimetri.
    pub width_mm: f64,
    pub height_mm: f64,
    /// Originali possibili (vuoto = non dichiarati).
    pub sources: Vec<ScanSource>,
    /// L'alimentatore legge fronte e retro.
    #[serde(default)]
    pub duplex: bool,
}

impl Default for ScanCaps {
    fn default() -> Self {
        Self { known: false, resolutions: vec![75, 100, 150, 200, 300, 600], deep: false, width_mm: 215.9, height_mm: 297.0, sources: vec![], duplex: false }
    }
}

/// Risoluzioni proposte quando lo scanner dichiara un intervallo.
const USUAL_DPI: &[u32] = &[75, 100, 150, 200, 300, 400, 600, 800, 1200, 1600, 2400, 3200, 4800, 6400, 9600, 12800];

impl ScanCaps {
    pub fn max_dpi(&self) -> u32 {
        self.resolutions.last().copied().unwrap_or(600)
    }

    /// La risoluzione più vicina tra quelle vere (a pari distanza la più alta).
    pub fn nearest_dpi(&self, dpi: u32) -> u32 {
        self.resolutions.iter().copied().min_by_key(|r| (r.abs_diff(dpi), std::cmp::Reverse(*r))).unwrap_or(dpi)
    }

    /// Imposta le risoluzioni da un elenco o da un intervallo, senza superare
    /// quella ottica (oltre, il driver inventa i punti). false = non valide.
    fn set_resolutions(&mut self, list: &[u32], range: Option<(u32, u32, u32)>, optical: Option<u32>) -> bool {
        let top = optical.filter(|o| *o >= 100).unwrap_or(12800).min(12800);
        let mut v: Vec<u32> = match range {
            Some((lo, hi, step)) => USUAL_DPI.iter().copied().chain([hi.min(top)]).filter(|d| (lo..=hi).contains(d) && (step <= 1 || (d - lo) % step == 0)).collect(),
            None => list.to_vec(),
        };
        v.retain(|d| (50..=top).contains(d));
        v.sort_unstable();
        v.dedup();
        if v.is_empty() {
            return false;
        }
        self.resolutions = v;
        true
    }

    fn set_size(&mut self, w_mm: f64, h_mm: f64) {
        if (20.0..=1000.0).contains(&w_mm) && (20.0..=2000.0).contains(&h_mm) {
            self.width_mm = w_mm;
            self.height_mm = h_mm;
        }
    }
}

pub trait ScanBackend: Send + Sync {
    fn name(&self) -> &'static str;
    /// Che cosa sa fare lo scanner (può metterci qualche secondo).
    fn capabilities(&self, _target: &ScanTarget) -> Result<ScanCaps> {
        Ok(ScanCaps::default())
    }
    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()>;
    /// Tutti i fogli dell'alimentatore, un file per facciata
    /// (`<stem>-001.<ext>`…). Chi non lo sa fare ne prende uno solo.
    fn scan_all(&self, target: &ScanTarget, settings: &ScanSettings, dir: &Path, stem: &str) -> Result<Vec<PathBuf>> {
        let out = page_file(dir, stem, 1, settings.effective().format);
        self.scan(target, settings, &out)?;
        Ok(vec![out])
    }
}

/// Fogli al massimo in una scansione dall'alimentatore.
pub const MAX_PAGES: usize = 500;

fn page_file(dir: &Path, stem: &str, n: usize, f: ScanFormat) -> PathBuf {
    dir.join(format!("{stem}-{n:03}.{}", f.ext()))
}

/// Le pagine già scritte, in ordine. Un file vuoto (foglio non arrivato) si toglie.
fn pages_written(dir: &Path, stem: &str, f: ScanFormat) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for n in 1..=MAX_PAGES {
        let p = page_file(dir, stem, n, f);
        match std::fs::metadata(&p) {
            Ok(m) if m.len() > 0 => v.push(p),
            Ok(_) => drop(std::fs::remove_file(&p)),
            Err(_) => break,
        }
    }
    v
}

pub fn system_scanner() -> Box<dyn ScanBackend> {
    if cfg!(windows) {
        Box::new(WiaScanner)
    } else {
        Box::new(SaneScanner::default())
    }
}

// ------------------------------------------------------------------ SANE

pub struct SaneScanner {
    exe: String,
    sysfs_devices: PathBuf,
}

impl Default for SaneScanner {
    fn default() -> Self {
        Self { exe: "scanimage".into(), sysfs_devices: PathBuf::from("/sys/bus/usb/devices") }
    }
}

/// Nomi dei dispositivi da `scanimage -L`
/// (righe ``device `epson2:libusb:001:004' is a Epson ...``).
pub fn parse_sane_list(out: &str) -> Vec<(String, String)> {
    out.lines()
        .filter_map(|l| {
            let rest = l.trim().strip_prefix("device `")?;
            let (name, desc) = rest.split_once('\'')?;
            Some((name.to_string(), desc.trim_start_matches(" is a ").trim().to_string()))
        })
        .collect()
}

/// Sceglie il dispositivo SANE: nome esplicito, poi stessa porta USB
/// (`libusb:BUS:DEV`), poi modello nella descrizione, poi l'unico presente.
pub fn pick_sane_device(list: &[(String, String)], target: &ScanTarget, usb_addr: Option<(u32, u32)>) -> Option<String> {
    if let Some(id) = &target.scanner_id {
        return Some(id.clone());
    }
    if let Some((bus, dev)) = usb_addr {
        let tag = format!("libusb:{bus:03}:{dev:03}");
        if let Some((n, _)) = list.iter().find(|(n, _)| n.contains(&tag)) {
            return Some(n.clone());
        }
    }
    let words: Vec<String> = target.description.to_lowercase().split_whitespace().filter(|w| w.len() >= 3 && w.chars().any(|c| c.is_ascii_digit())).map(String::from).collect();
    if let Some((n, _)) = list.iter().find(|(_, d)| words.iter().any(|w| d.to_lowercase().contains(w))) {
        return Some(n.clone());
    }
    match list {
        [(n, _)] => Some(n.clone()),
        _ => None,
    }
}

/// Un'opzione di `scanimage -A`: nome e valori possibili (il testo tra il
/// nome e il valore attuale). Le opzioni «[inactive]» non si possono usare.
fn sane_option<'a>(out: &'a str, name: &str) -> Option<&'a str> {
    out.lines().find_map(|l| {
        let l = l.trim();
        let rest = l.strip_prefix(name)?;
        if !rest.starts_with([' ', '[', '=']) || l.ends_with("[inactive]") {
            return None;
        }
        Some(rest.rsplit_once('[').map_or(rest, |(v, _)| v).trim())
    })
}

/// `50..6400dpi (in steps of 1)` → (50, 6400, 1).
fn sane_range(v: &str) -> Option<(f64, f64, f64)> {
    let num = |t: &str| {
        let t = t.trim();
        let end = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(t.len());
        t[..end].parse::<f64>().ok()
    };
    let (lo, hi) = v.split_once("..")?;
    let step = v.split_once("in steps of ").and_then(|(_, t)| num(t)).unwrap_or(0.0);
    Some((num(lo)?, num(hi)?, step))
}

/// Capacità da `scanimage -A`.
pub fn parse_sane_caps(out: &str) -> ScanCaps {
    let mut c = ScanCaps::default();
    if let Some(v) = sane_option(out, "--resolution") {
        let range = sane_range(v).map(|(a, b, s)| (a.max(0.0).ceil() as u32, b.max(0.0) as u32, s.max(0.0) as u32));
        let list: Vec<u32> = v.split('|').filter_map(|t| t.trim().trim_end_matches("dpi").parse().ok()).collect();
        c.known = c.set_resolutions(&list, range, None);
    }
    c.deep = sane_option(out, "--depth").is_some_and(|v| v.split('|').any(|t| t.trim().trim_end_matches("bit").trim() == "16"));
    let size = |n: &str| sane_option(out, n).and_then(sane_range).map(|r| r.1);
    if let (Some(w), Some(h)) = (size("-x"), size("-y")) {
        c.set_size(w, h);
    }
    if let Some(v) = sane_option(out, "--source") {
        for s in v.split('|') {
            let k = source_kind(s);
            c.duplex |= k == ScanSource::Feeder && s.to_lowercase().contains("duplex");
            if !c.sources.contains(&k) {
                c.sources.push(k);
            }
        }
    }
    c.duplex |= out.contains("--duplex") || sane_option(out, "--adf-mode").is_some_and(|v| v.to_lowercase().contains("duplex"));
    c
}

/// Tipo di originale dal nome che gli dà il driver SANE.
fn source_kind(name: &str) -> ScanSource {
    let n = name.to_lowercase();
    if ["transp", "tpu", "film", "negative", "positive", "slide"].iter().any(|w| n.contains(w)) {
        ScanSource::Transparency
    } else if ["adf", "feeder"].iter().any(|w| n.contains(w)) {
        ScanSource::Feeder
    } else {
        ScanSource::Flatbed
    }
}

/// Adatta gli argomenti alle opzioni che il driver ha davvero: molti scanner
/// non hanno `--source` o `--depth`, o li chiamano in un altro modo, e
/// `scanimage` si ferma alla prima opzione che non conosce.
pub fn fit_sane_args(mut args: Vec<String>, options: &str) -> Vec<String> {
    if !options.contains("--resolution") {
        // Elenco delle opzioni non letto: si prova con i nomi soliti.
        return args;
    }
    for name in ["--source", "--mode", "--depth"] {
        let Some(i) = args.iter().position(|a| a == name) else { continue };
        let Some(values) = sane_option(options, name) else {
            args.drain(i..i + 2);
            continue;
        };
        let values: Vec<&str> = values.split('|').map(str::trim).collect();
        let want = args[i + 1].clone();
        if name == "--depth" || values.iter().any(|v| v.eq_ignore_ascii_case(&want)) {
            continue;
        }
        let other = match name {
            // Fronte e retro ha un nome suo («ADF Duplex»); chi non lo vuole
            // prende l'alimentatore semplice, se c'è.
            "--source" => {
                let two = |v: &str| v.to_lowercase().contains("duplex");
                let same = |v: &&&str| source_kind(v) == source_kind(&want);
                values.iter().filter(same).find(|v| two(v) == two(&want)).or_else(|| values.iter().find(same))
            }
            // «Color» e «Lineart» hanno nomi propri in alcuni driver
            // («24bit Color[Fast]», «Black & White»).
            _ => values.iter().find(|v| {
                let (v, w) = (v.to_lowercase(), want.to_lowercase());
                v.contains(&w) || (w == "lineart" && (v.contains("black & white") || v.contains("binary"))) || (w == "gray" && v.contains("grey"))
            }),
        };
        if let Some(v) = other {
            args[i + 1] = v.to_string();
        }
    }
    args
}

pub fn sane_args(device: &str, s: &ScanSettings, out: &Path) -> Vec<String> {
    let s = s.effective();
    let mode = match s.color {
        ColorMode::Color => "Color",
        ColorMode::Gray => "Gray",
        ColorMode::BlackWhite => "Lineart",
    };
    let source = match s.source {
        ScanSource::Flatbed => "Flatbed",
        ScanSource::Transparency => "Transparency Unit",
        ScanSource::Feeder if s.duplex => "ADF Duplex",
        ScanSource::Feeder => "Automatic Document Feeder",
    };
    let format = match s.format {
        ScanFormat::Tiff => "tiff",
        ScanFormat::Png => "png",
        ScanFormat::Jpeg => "jpeg",
        ScanFormat::Pdf => "pdf",
    };
    let mut a = vec![
        "-d".into(),
        device.into(),
        "--source".into(),
        source.into(),
        "--mode".into(),
        mode.into(),
        "--resolution".into(),
        s.dpi.to_string(),
        "--depth".into(),
        s.bit_depth.to_string(),
        format!("--format={format}"),
        "-o".into(),
        out.to_string_lossy().into_owned(),
    ];
    if let Some(ar) = s.area {
        for (flag, v) in [("-l", ar.x_mm), ("-t", ar.y_mm), ("-x", ar.w_mm), ("-y", ar.h_mm)] {
            a.push(flag.into());
            a.push(format!("{v:.1}"));
        }
    }
    a
}

impl SaneScanner {
    fn usb_addr(&self, busid: &str) -> Option<(u32, u32)> {
        let read = |f: &str| std::fs::read_to_string(self.sysfs_devices.join(busid).join(f)).ok()?.trim().parse().ok();
        Some((read("busnum")?, read("devnum")?))
    }

    fn device(&self, target: &ScanTarget) -> Result<String> {
        if let Some(id) = &target.scanner_id {
            return Ok(id.clone());
        }
        let list = parse_sane_list(&run(&self.exe, &["-L"])?);
        pick_sane_device(&list, target, self.usb_addr(&target.busid)).ok_or_else(|| BackendError::NotFound(crate::tr!(format!("scanner SANE per {}", target.description), format!("SANE scanner for {}", target.description))))
    }

    /// Opzioni del driver (`scanimage -A`).
    fn options(&self, dev: &str) -> Result<String> {
        run_limited(&self.exe, &["-d", dev, "-A"], 45)
    }
}

impl ScanBackend for SaneScanner {
    fn name(&self) -> &'static str {
        "SANE"
    }

    fn capabilities(&self, target: &ScanTarget) -> Result<ScanCaps> {
        let dev = self.device(target)?;
        Ok(parse_sane_caps(&self.options(&dev)?))
    }

    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()> {
        let dev = self.device(target)?;
        let options = self.options(&dev).unwrap_or_default();
        let mut args = fit_sane_args(sane_args(&dev, settings, out), &options);
        // Tutto il vetro: alcuni driver partono da un'area più piccola.
        if settings.area.is_none() && settings.source == ScanSource::Flatbed {
            for flag in ["-x", "-y"] {
                if let Some((_, max, _)) = sane_option(&options, flag).and_then(sane_range) {
                    args.extend([flag.to_string(), format!("{:.1}", (max * 10.0).floor() / 10.0)]);
                }
            }
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&self.exe, &refs).map(drop)
    }

    fn scan_all(&self, target: &ScanTarget, settings: &ScanSettings, dir: &Path, stem: &str) -> Result<Vec<PathBuf>> {
        let dev = self.device(target)?;
        let options = self.options(&dev).unwrap_or_default();
        let f = settings.effective().format;
        let args = sane_batch_args(fit_sane_args(sane_args(&dev, settings, Path::new("-")), &options), &options, settings.duplex, &dir.join(format!("{stem}-%03d.{}", f.ext())));
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        // `scanimage` finisce con «alimentatore vuoto»: conta quello che ha scritto.
        let r = run(&self.exe, &refs);
        let pages = pages_written(dir, stem, f);
        match r {
            Err(e) if pages.is_empty() => Err(e),
            Err(e) => {
                if !e.to_string().to_lowercase().contains("out of documents") {
                    tracing::warn!("alimentatore: fermo dopo {} pagine ({e})", pages.len());
                }
                Ok(pages)
            }
            Ok(_) => Ok(pages),
        }
    }
}

/// Dagli argomenti di una scansione a quelli di tutto l'alimentatore. Alcuni
/// driver hanno il fronte e retro come opzione a parte (`--duplex`,
/// `--adf-mode`).
pub fn sane_batch_args(mut a: Vec<String>, options: &str, duplex: bool, pattern: &Path) -> Vec<String> {
    if let Some(i) = a.iter().position(|x| x == "-o") {
        a.drain(i..i + 2);
    }
    if let Some(v) = sane_option(options, "--adf-mode") {
        if let Some(m) = v.split('|').map(str::trim).find(|m| m.to_lowercase().contains(if duplex { "duplex" } else { "simplex" })) {
            a.extend(["--adf-mode".into(), m.into()]);
        }
    } else if options.contains("--duplex") {
        a.push(format!("--duplex={}", if duplex { "yes" } else { "no" }));
    }
    a.extend([format!("--batch={}", pattern.display()), "--batch-start=1".into(), format!("--batch-count={MAX_PAGES}")]);
    a
}

// ------------------------------------------------------------------- WIA

pub struct WiaScanner;

/// Formati di trasferimento WIA.
fn wia_format(f: ScanFormat) -> &'static str {
    match f {
        ScanFormat::Png => "{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}",
        ScanFormat::Jpeg => "{B96B3CAE-0728-11D3-9D7B-0000F81EF32E}",
        // WIA non produce PDF: ci pensa `scan`, partendo da un JPEG.
        ScanFormat::Tiff | ScanFormat::Pdf => "{B96B3CB1-0728-11D3-9D7B-0000F81EF32E}",
    }
}

fn ps_quote(s: &str) -> String {
    crate::text::ps_quote(s)
}

/// Condizione PowerShell che riconosce lo scanner tra quelli WIA.
fn wia_selector(target: &ScanTarget) -> String {
    let model = target.description.split_whitespace().find(|w| w.chars().any(|c| c.is_ascii_digit())).unwrap_or(&target.description);
    match &target.scanner_id {
        Some(id) => format!("$_.DeviceID -eq {}", ps_quote(id)),
        None => format!("$_.Properties.Item('Name').Value -like {}", ps_quote(&format!("*{model}*"))),
    }
}

/// Script che stampa le capacità dello scanner, una per riga
/// (`res.list=…`, `res.range=min,max,passo`, `optical=…`, `bed=…`).
pub fn wia_caps_script(target: &ScanTarget) -> String {
    // Proprietà WIA: 6147 risoluzione e 4104 bit per pixel (dell'elemento),
    // 3074/3075 vetro in millesimi di pollice, 3090 risoluzione ottica, 3086
    // alimentatore e trasparenti (dell'apparecchio). SubType 1 = intervallo,
    // 2 = elenco.
    format!(
        r#"$ErrorActionPreference = 'Stop'
function GetP($o, $id) {{ foreach ($p in $o.Properties) {{ if ($p.PropertyID -eq $id) {{ return $p }} }} }}
function Vals($p) {{ $v = @(); try {{ foreach ($x in $p.SubTypeValues) {{ $v += [string]$x }} }} catch {{}}; $v -join ',' }}
$dm = New-Object -ComObject WIA.DeviceManager
$info = @($dm.DeviceInfos) | Where-Object {{ $_.Type -eq 1 -and ({selector}) }} | Select-Object -First 1
if (-not $info) {{ throw 'Scanner WIA non trovato' }}
$dev = $info.Connect()
$items = @($dev.Items)
$item = $items | Where-Object {{ $_.Properties.Item('Item Name').Value -match 'flatbed|piano|top' }} | Select-Object -First 1
if (-not $item) {{ $item = $items[0] }}
$p = GetP $item 6147
if ($p) {{ if ($p.SubType -eq 1) {{ "res.range=$($p.SubTypeMin),$($p.SubTypeMax),$($p.SubTypeStep)" }} elseif ($p.SubType -eq 2) {{ "res.list=$(Vals $p)" }} }}
$p = GetP $item 4104
if ($p -and $p.SubType -eq 2) {{ "depth=$(Vals $p)" }}
$o = GetP $dev 3090; if (-not $o) {{ $o = GetP $item 3090 }}
if ($o) {{ "optical=$($o.Value)" }}
$w = GetP $dev 3074; $h = GetP $dev 3075
if ($w -and $h) {{ "bed=$($w.Value),$($h.Value)" }}
$c = GetP $dev 3086
if ($c) {{ "handling=$($c.Value)" }}
foreach ($i in $items) {{ "item=$($i.Properties.Item('Item Name').Value)" }}
"#,
        selector = wia_selector(target),
    )
}

pub fn parse_wia_caps(out: &str) -> ScanCaps {
    let mut c = ScanCaps::default();
    let get = |k: &str| out.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=')).map(str::trim);
    let nums = |v: &str| v.split(',').filter_map(|t| t.trim().parse::<u32>().ok()).collect::<Vec<_>>();
    let optical = get("optical").and_then(|v| v.parse().ok());
    let range = get("res.range").map(nums).and_then(|v| match v[..] {
        [lo, hi, step] => Some((lo, hi, step)),
        _ => None,
    });
    let list = get("res.list").map(nums).unwrap_or_default();
    c.known = c.set_resolutions(&list, range, optical);
    c.deep = get("depth").map(nums).unwrap_or_default().contains(&48);
    if let Some([w, h]) = get("bed").map(nums).as_deref() {
        c.set_size(f64::from(*w) * 0.0254, f64::from(*h) * 0.0254);
    }
    let handling: u32 = get("handling").and_then(|v| v.parse().ok()).unwrap_or(0);
    let items: String = out.lines().filter_map(|l| l.trim().strip_prefix("item=")).collect::<Vec<_>>().join(" ").to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| items.contains(w));
    if handling & 0x02 != 0 || has(&["flatbed", "piano", "top"]) {
        c.sources.push(ScanSource::Flatbed);
    }
    if handling & 0x200 != 0 || has(&["film", "transpar", "pellicol"]) {
        c.sources.push(ScanSource::Transparency);
    }
    if handling & 0x01 != 0 || has(&["feeder", "adf", "alimentatore"]) {
        c.sources.push(ScanSource::Feeder);
        c.duplex = handling & 0x04 != 0;
    }
    c
}

/// Script PowerShell (WIA Automation) per una scansione.
pub fn wia_script(target: &ScanTarget, s: &ScanSettings, out: &Path) -> String {
    let s = s.effective();
    // Proprietà WIA: 6146 intento, 6147/6148 risoluzione, 6149–6152 area
    // (pixel), 4104 bit per pixel.
    let (intent, depth) = match s.color {
        ColorMode::Color => (1, if s.bit_depth == 16 { 48 } else { 24 }),
        ColorMode::Gray => (2, if s.bit_depth == 16 { 16 } else { 8 }),
        ColorMode::BlackWhite => (4, 1),
    };
    let selector = wia_selector(target);
    let item_pick = match s.source {
        ScanSource::Transparency => "$items | Where-Object { $_.Properties.Item('Item Name').Value -match 'film|transpar|pellicol|dia' } | Select-Object -First 1",
        ScanSource::Feeder => "$items | Where-Object { $_.Properties.Item('Item Name').Value -match 'feeder|adf|alimentatore' } | Select-Object -First 1",
        ScanSource::Flatbed => "$items | Where-Object { $_.Properties.Item('Item Name').Value -match 'flatbed|piano|top' } | Select-Object -First 1",
    };
    let px = |mm: f64| (mm / 25.4 * s.dpi as f64).round() as i64;
    let area = match s.area {
        Some(a) => format!("SetP $item 6149 {}; SetP $item 6150 {}; SetP $item 6151 {}; SetP $item 6152 {}", px(a.x_mm), px(a.y_mm), px(a.w_mm), px(a.h_mm)),
        None => String::new(),
    };
    format!(
        r#"$ErrorActionPreference = 'Stop'
function SetP($it, $id, $v) {{ foreach ($p in $it.Properties) {{ if ($p.PropertyID -eq $id) {{ $p.Value = $v }} }} }}
$dm = New-Object -ComObject WIA.DeviceManager
$info = @($dm.DeviceInfos) | Where-Object {{ $_.Type -eq 1 -and ({selector}) }} | Select-Object -First 1
if (-not $info) {{ throw 'Scanner WIA non trovato' }}
$dev = $info.Connect()
$items = @($dev.Items)
$item = {item_pick}
if (-not $item) {{ $item = $items[0] }}
SetP $item 6146 {intent}
SetP $item 4104 {depth}
SetP $item 6147 {dpi}
SetP $item 6148 {dpi}
{area}
$img = $item.Transfer('{fmt}')
if ($img.FormatID -ne '{fmt}') {{
  $ip = New-Object -ComObject WIA.ImageProcess
  $ip.Filters.Add($ip.FilterInfos.Item('Convert').FilterID)
  $ip.Filters.Item(1).Properties.Item('FormatID').Value = '{fmt}'
  if ('{fmt}' -eq '{jpeg}') {{ $ip.Filters.Item(1).Properties.Item('Quality').Value = 95 }}
  $img = $ip.Apply($img)
}}
if (Test-Path {out}) {{ Remove-Item {out} }}
$img.SaveFile({out})
"#,
        dpi = s.dpi,
        // Molti driver consegnano sempre un BMP, qualunque formato si chieda:
        // si converte, altrimenti il file avrebbe il nome sbagliato.
        fmt = wia_format(s.format),
        jpeg = wia_format(ScanFormat::Jpeg),
        out = ps_quote(&out.to_string_lossy()),
    )
}

/// Script per tutti i fogli dell'alimentatore: un file per facciata. Si ferma
/// quando lo scanner dice «carta finita» (0x80210003).
pub fn wia_feeder_script(target: &ScanTarget, s: &ScanSettings, dir: &Path, stem: &str) -> String {
    let one = wia_script(target, s, Path::new("PAGINA"));
    // Stessa preparazione di una scansione sola, poi il ciclo.
    let (head, tail) = one.split_once("$img = $item.Transfer").expect("nello script");
    let tail = tail.replace(&ps_quote("PAGINA"), "$file");
    // 3088: alimentatore (1) e fronte/retro (4); 3096: tutte le pagine.
    let feed = format!("SetP $dev 3088 {}\ntry {{ SetP $dev 3096 0 }} catch {{}}\n", if s.duplex { 5 } else { 1 });
    let head = head.replacen("$items = @($dev.Items)", &format!("{feed}$items = @($dev.Items)"), 1);
    format!(
        r#"{head}$n = 0
while ($n -lt {MAX_PAGES}) {{
  $file = Join-Path {dir} ('{stem}-{{0:000}}.{ext}' -f ($n + 1))
  try {{
$img = $item.Transfer{tail}  }} catch {{
    $code = $_.Exception.HResult
    if ($_.Exception.InnerException) {{ $code = $_.Exception.InnerException.HResult }}
    if ($n -gt 0 -or $code -eq -2145320957) {{ if ($code -ne -2145320957) {{ "fermo: $($_.Exception.Message)" }}; break }}
    throw
  }}
  $n++
}}
"pagine=$n"
"#,
        dir = ps_quote(&dir.to_string_lossy()),
        ext = s.effective().format.ext(),
    )
}

impl ScanBackend for WiaScanner {
    fn name(&self) -> &'static str {
        "WIA"
    }

    fn capabilities(&self, target: &ScanTarget) -> Result<ScanCaps> {
        let script = wia_caps_script(target);
        Ok(parse_wia_caps(&run_limited("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script], 45)?))
    }

    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()> {
        let mut s = settings.effective();
        // WIA non produce PDF: si scansiona in JPEG e lo si mette in un PDF.
        let pdf = s.format == ScanFormat::Pdf;
        let file = if pdf {
            s.format = ScanFormat::Jpeg;
            s.bit_depth = s.bit_depth.min(8);
            out.with_extension("jpg")
        } else {
            out.to_path_buf()
        };
        let script = wia_script(target, &s, &file);
        run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script])?;
        if pdf {
            let jpg = std::fs::read(&file)?;
            let _ = std::fs::remove_file(&file);
            let doc = super::pdf::from_jpegs(&[jpg], s.dpi).ok_or_else(|| std::io::Error::other(crate::tr!("la scansione non si può mettere in PDF", "the scan cannot be put in a PDF")))?;
            std::fs::write(out, doc)?;
        }
        Ok(())
    }

    fn scan_all(&self, target: &ScanTarget, settings: &ScanSettings, dir: &Path, stem: &str) -> Result<Vec<PathBuf>> {
        let script = wia_feeder_script(target, settings, dir, stem);
        let r = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]);
        let pages = pages_written(dir, stem, settings.effective().format);
        if pages.is_empty() {
            r?;
        }
        Ok(pages)
    }
}

// ------------------------------------------------------------------ prove

/// Scanner finto: scrive un file di prova.
#[derive(Default)]
pub struct MockScanner {
    pub delay: std::time::Duration,
}

impl ScanBackend for MockScanner {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()> {
        std::thread::sleep(self.delay);
        let s = settings.effective();
        // Prove dell'interfaccia: un'immagine vera al posto del testo.
        if let Some(img) = std::env::var_os("LANUSB_MOCK_SCAN").filter(|_| s.format == ScanFormat::Jpeg) {
            std::fs::copy(img, out)?;
            return Ok(());
        }
        std::fs::write(out, format!("LANUSB-MOCK-SCAN {} {} dpi {:?} {:?}", target.description, s.dpi, s.color, s.source))?;
        Ok(())
    }

    /// Tre fogli (sei facciate in fronte e retro).
    fn scan_all(&self, target: &ScanTarget, settings: &ScanSettings, dir: &Path, stem: &str) -> Result<Vec<PathBuf>> {
        (1..=if settings.duplex { 6 } else { 3 })
            .map(|n| {
                let p = page_file(dir, stem, n, settings.effective().format);
                self.scan(target, settings, &p).map(|()| p)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: Option<&str>) -> ScanTarget {
        ScanTarget { description: "EPSON Perfection V700".into(), busid: "1-4".into(), scanner_id: id.map(String::from) }
    }

    #[test]
    fn parses_scanimage_list_and_picks_device() {
        let out = "device `epson2:libusb:001:004' is a Epson PID 012C flatbed scanner\ndevice `v4l:/dev/video0' is a Noname HD Webcam virtual device\n";
        let l = parse_sane_list(out);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].0, "epson2:libusb:001:004");
        assert_eq!(pick_sane_device(&l, &target(None), Some((1, 4))).as_deref(), Some("epson2:libusb:001:004"));
        assert_eq!(pick_sane_device(&l, &target(Some("x:y")), None).as_deref(), Some("x:y"));
        let named = vec![("epsonscan2:Perfection V700:esci".to_string(), "EPSON Perfection V700".to_string()), l[1].clone()];
        assert_eq!(pick_sane_device(&named, &target(None), None).as_deref(), Some("epsonscan2:Perfection V700:esci"));
    }

    #[test]
    fn sane_arguments() {
        let s = ScanSettings {
            source: ScanSource::Transparency,
            dpi: 2400,
            bit_depth: 16,
            area: Some(ScanArea { x_mm: 10.0, y_mm: 5.0, w_mm: 36.0, h_mm: 24.0 }),
            ..Default::default()
        };
        let a = sane_args("epson2:libusb:001:004", &s, Path::new("/tmp/x.tiff")).join(" ");
        assert!(a.contains("--source Transparency Unit"));
        assert!(a.contains("--resolution 2400 --depth 16 --format=tiff -o /tmp/x.tiff"));
        assert!(a.ends_with("-l 10.0 -t 5.0 -x 36.0 -y 24.0"));
    }

    #[test]
    fn preview_and_validation() {
        let p = ScanSettings { preview: true, dpi: 1200, bit_depth: 16, ..Default::default() }.effective();
        assert_eq!((p.dpi, p.format, p.bit_depth), (75, ScanFormat::Jpeg, 8));
        assert!(ScanSettings { dpi: 20, ..Default::default() }.validate().is_err());
        assert!(ScanSettings { bit_depth: 16, format: ScanFormat::Jpeg, ..Default::default() }.validate().is_err());
        assert!(ScanSettings::default().validate().is_ok());
    }

    #[test]
    fn wia_script_contents() {
        let s = ScanSettings { color: ColorMode::Gray, dpi: 600, area: Some(ScanArea { x_mm: 25.4, y_mm: 0.0, w_mm: 50.8, h_mm: 25.4 }), ..Default::default() };
        let sc = wia_script(&target(None), &s, Path::new(r"C:\ProgramData\LanUSB\jobs\a.tiff"));
        assert!(sc.contains("-like '*V700*'"));
        assert!(sc.contains("SetP $item 6146 2"));
        assert!(sc.contains("SetP $item 6149 600; SetP $item 6150 0; SetP $item 6151 1200; SetP $item 6152 600"));
        assert!(sc.contains("{B96B3CB1-0728-11D3-9D7B-0000F81EF32E}"));
    }

    #[test]
    fn real_capabilities_from_sane() {
        let out = "  Scan Mode:\n    --mode Lineart|Gray|Color [Gray]\n    --depth 8|16bit [8]\n    --resolution 50..6400dpi (in steps of 1) [300]\n        Sets the resolution.\n    --source Flatbed|Transparency Unit [Flatbed]\n  Geometry:\n    -l 0..215.9mm [0]\n    -x 0..215.9mm [215.9]\n    -y 0..297.18mm [297.18]\n";
        let c = parse_sane_caps(out);
        assert!(c.known && c.deep);
        assert_eq!((c.resolutions.first(), c.max_dpi()), (Some(&75), 6400));
        assert_eq!((c.width_mm, c.height_mm), (215.9, 297.18));
        assert_eq!(c.sources, [ScanSource::Flatbed, ScanSource::Transparency]);
        assert_eq!((c.nearest_dpi(1000), c.nearest_dpi(10000), c.nearest_dpi(1210)), (1200, 6400, 1200));
        // Elenco preciso; niente profondità né sorgente.
        let c = parse_sane_caps("    --resolution 75|150|300|1200dpi [75]\n    --depth 8|16 [inactive]\n");
        assert_eq!(c.resolutions, [75, 150, 300, 1200]);
        assert!(!c.deep && c.sources.is_empty());
        assert!(!parse_sane_caps("errore").known);
    }

    #[test]
    fn sane_arguments_follow_the_driver() {
        let s = ScanSettings { source: ScanSource::Feeder, ..Default::default() };
        let base = sane_args("x", &s, Path::new("/tmp/x.tiff"));
        assert_eq!(fit_sane_args(base.clone(), ""), base);
        let a = fit_sane_args(base.clone(), "    --resolution 75|300dpi [75]\n    --mode Black & White|24bit Color[Fast] [24bit Color[Fast]]\n    --source FlatBed|ADF [FlatBed]\n").join(" ");
        assert!(a.contains("--source ADF") && a.contains("--mode 24bit Color[Fast]") && !a.contains("--depth"), "{a}");
        let a = fit_sane_args(base, "    --resolution 75|300dpi [75]\n    --mode Color|Gray [Color]\n").join(" ");
        assert!(!a.contains("--source") && a.contains("--mode Color"), "{a}");
    }

    #[test]
    fn real_capabilities_from_wia() {
        let c = parse_wia_caps("res.range=50,12800,1\r\ndepth=1,8,24,48\r\noptical=6400\r\nbed=8500,11700\r\nhandling=514\r\nitem=Flatbed\r\n");
        assert!(c.known && c.deep);
        // Mai oltre la risoluzione ottica.
        assert_eq!(c.max_dpi(), 6400);
        assert!((c.width_mm - 215.9).abs() < 0.01 && (c.height_mm - 297.18).abs() < 0.01);
        assert_eq!(c.sources, [ScanSource::Flatbed, ScanSource::Transparency]);
        let c = parse_wia_caps("res.list=100,200,300,600\nhandling=3\n");
        assert_eq!((c.max_dpi(), c.deep), (600, false));
        assert_eq!(c.sources, [ScanSource::Flatbed, ScanSource::Feeder]);
        assert!(!parse_wia_caps("").known);
        assert!(wia_caps_script(&target(None)).contains("-like '*V700*'"));
    }

    #[test]
    fn separate_photos_need_the_flatbed() {
        let s = ScanSettings { split: true, ..Default::default() };
        s.validate().unwrap();
        assert!(ScanSettings { source: ScanSource::Feeder, ..s.clone() }.validate().is_err());
        assert!(ScanSettings { color: ColorMode::BlackWhite, ..s.clone() }.validate().is_err());
        assert!(!ScanSettings { preview: true, ..s }.effective().split);
        // Un client vecchio non manda il campo.
        assert!(!serde_json::from_str::<ScanSettings>("{}").unwrap().split);
    }

    #[test]
    fn whole_feeder() {
        let s = ScanSettings { source: ScanSource::Feeder, duplex: true, format: ScanFormat::Jpeg, ..Default::default() };
        let opts = "    --resolution 75|300dpi [75]\n    --source Flatbed|ADF Front|ADF Duplex [Flatbed]\n";
        let a = sane_batch_args(fit_sane_args(sane_args("x", &s, Path::new("-")), opts), opts, true, Path::new("/tmp/p-%03d.jpg")).join(" ");
        assert!(a.contains("--source ADF Duplex") && a.contains("--batch=/tmp/p-%03d.jpg") && !a.contains("-o -"), "{a}");
        let one = ScanSettings { duplex: false, ..s.clone() };
        assert!(fit_sane_args(sane_args("x", &one, Path::new("-")), opts).join(" ").contains("--source ADF Front"));
        let opts = "    --resolution 75|300dpi [75]\n    --source Flatbed|ADF [Flatbed]\n    --adf-mode Simplex|Duplex [Simplex]\n";
        assert!(sane_batch_args(vec![], opts, true, Path::new("p")).join(" ").contains("--adf-mode Duplex"));
        assert!(parse_sane_caps(opts).duplex);
        let w = wia_feeder_script(&target(None), &s, Path::new(r"C:\ProgramData\LanUSB\jobs"), "ab");
        assert!(w.contains("SetP $dev 3088 5") && w.contains("'ab-{0:000}.jpg' -f") && w.contains("$img.SaveFile($file)") && w.contains("-2145320957"), "{w}");
        // Le graffe restano in pari: lo script è composto da due pezzi.
        assert_eq!(w.matches('{').count(), w.matches('}').count());
        let d = tempfile::tempdir().unwrap();
        assert_eq!(MockScanner::default().scan_all(&target(None), &s, d.path(), "k").unwrap().len(), 6);
        assert_eq!(pages_written(d.path(), "k", ScanFormat::Jpeg).len(), 6);
    }

    /// Con lo scanner finto di SANE (`sane-utils` installato):
    /// `cargo test -p lanusb-core real_sane -- --ignored`.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn real_sane_test_scanner() {
        let b = SaneScanner::default();
        let t = target(Some("test:0"));
        let c = b.capabilities(&t).unwrap();
        assert!(c.known && c.deep && c.max_dpi() >= 1200, "{c:?}");
        let d = tempfile::tempdir().unwrap();
        for (color, bit_depth, ty) in [(ColorMode::Gray, 8, 0u8), (ColorMode::Color, 8, 2), (ColorMode::Color, 16, 2)] {
            let out = d.path().join(format!("{ty}-{bit_depth}.png"));
            let s = ScanSettings { dpi: 100, color, bit_depth, format: ScanFormat::Png, ..Default::default() };
            b.scan(&t, &s, &out).unwrap();
            let f = std::fs::read(&out).unwrap();
            let n = |i: usize| u32::from_be_bytes(f[i..i + 4].try_into().unwrap());
            // Tutto il vetro (200 mm), non solo la zona predefinita del driver (80 × 100 mm).
            assert!((780..=790).contains(&n(16)) && (780..=790).contains(&n(20)), "{}x{}", n(16), n(20));
            assert_eq!((f[24], f[25]), (bit_depth, ty));
        }
    }
}
