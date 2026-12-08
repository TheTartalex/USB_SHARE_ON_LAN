//! Scanner in AutoShare: le postazioni mandano richieste con le proprie
//! impostazioni, il principale le esegue in ordine e restituisce il file.
//!
//! * Windows: WIA (driver del produttore installato sul principale).
//! * Debian 13 / macOS: SANE (`scanimage`).

use crate::backend::{run, BackendError, Result};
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
}

impl Default for ScanSettings {
    fn default() -> Self {
        Self { source: ScanSource::Flatbed, dpi: 300, color: ColorMode::Color, bit_depth: 8, area: None, format: ScanFormat::Tiff, preview: false }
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

pub trait ScanBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()>;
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
}

impl ScanBackend for SaneScanner {
    fn name(&self) -> &'static str {
        "SANE"
    }

    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()> {
        let list = parse_sane_list(&run(&self.exe, &["-L"])?);
        let dev = pick_sane_device(&list, target, self.usb_addr(&target.busid)).ok_or_else(|| BackendError::NotFound(crate::tr!(format!("scanner SANE per {}", target.description), format!("SANE scanner for {}", target.description))))?;
        let args = sane_args(&dev, settings, out);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        run(&self.exe, &refs).map(drop)
    }
}

// ------------------------------------------------------------------- WIA

pub struct WiaScanner;

/// Formati di trasferimento WIA.
fn wia_format(f: ScanFormat) -> &'static str {
    match f {
        ScanFormat::Png => "{B96B3CAF-0728-11D3-9D7B-0000F81EF32E}",
        ScanFormat::Jpeg => "{B96B3CAE-0728-11D3-9D7B-0000F81EF32E}",
        // WIA non produce PDF: si scansiona in TIFF.
        ScanFormat::Tiff | ScanFormat::Pdf => "{B96B3CB1-0728-11D3-9D7B-0000F81EF32E}",
    }
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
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
    let model = target
        .description
        .split_whitespace()
        .find(|w| w.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or(&target.description)
        .to_string();
    let selector = match &target.scanner_id {
        Some(id) => format!("$_.DeviceID -eq {}", ps_quote(id)),
        None => format!("$_.Properties.Item('Name').Value -like {}", ps_quote(&format!("*{model}*"))),
    };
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
if (Test-Path {out}) {{ Remove-Item {out} }}
$img.SaveFile({out})
"#,
        dpi = s.dpi,
        fmt = wia_format(s.format),
        out = ps_quote(&out.to_string_lossy()),
    )
}

impl ScanBackend for WiaScanner {
    fn name(&self) -> &'static str {
        "WIA"
    }

    fn scan(&self, target: &ScanTarget, settings: &ScanSettings, out: &Path) -> Result<()> {
        let script = wia_script(target, settings, out);
        run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]).map(drop)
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
        std::fs::write(out, format!("LANUSB-MOCK-SCAN {} {} dpi {:?} {:?}", target.description, s.dpi, s.color, s.source))?;
        Ok(())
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
}
