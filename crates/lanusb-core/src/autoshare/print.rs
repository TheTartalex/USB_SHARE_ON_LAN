//! Stampa in AutoShare: i lavori di tutte le postazioni entrano in una
//! coda comune sul principale, ognuno con le impostazioni scelte da chi lo
//! manda (o con un preset del produttore, es. "DS620 15×20 opaco").
//!
//! * Debian 13 / macOS: CUPS (`lp` con le opzioni del driver).
//! * Windows: la via principale è la stampante condivisa con il driver del
//!   produttore (le impostazioni del driver viaggiano con il lavoro e lo
//!   spooler le applica); AutoShare stampa direttamente le immagini (foto)
//!   con copie, formato e riempi/adatta.

use crate::backend::{run, BackendError, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    /// Riempi il formato (ritaglia i bordi): tipico delle stampe foto.
    Fill,
    /// Adatta senza ritagliare.
    Fit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrintSettings {
    pub copies: u32,
    /// Preset del principale da cui partire.
    pub preset: Option<String>,
    /// Formato (nome del driver, es. "w288h432" o "15x20").
    pub media: Option<String>,
    pub fit: Option<FitMode>,
    /// Opzioni specifiche del driver (es. finitura opaca, taglio 2×6).
    pub options: BTreeMap<String, String>,
}

impl Default for PrintSettings {
    fn default() -> Self {
        Self { copies: 1, preset: None, media: None, fit: None, options: BTreeMap::new() }
    }
}

impl PrintSettings {
    /// Applica il preset scelto: si parte dal preset e si sovrascrive con
    /// quanto indicato dalla postazione.
    pub fn resolve(&self, presets: &BTreeMap<String, PrintSettings>) -> std::result::Result<PrintSettings, String> {
        let Some(name) = &self.preset else { return Ok(self.clone()) };
        let base = presets.get(name).ok_or_else(|| crate::tr!(format!("preset «{name}» non definito sul server"), format!("preset «{name}» not defined on the server")))?;
        let mut out = base.clone();
        out.preset = Some(name.clone());
        if self.copies != 1 {
            out.copies = self.copies;
        }
        if self.media.is_some() {
            out.media = self.media.clone();
        }
        if self.fit.is_some() {
            out.fit = self.fit;
        }
        out.options.extend(self.options.clone());
        Ok(out)
    }

    pub fn validate(&self) -> std::result::Result<(), String> {
        if !(1..=999).contains(&self.copies) {
            return Err(crate::tr!("copie: da 1 a 999", "copies: from 1 to 999").into());
        }
        Ok(())
    }
}

pub trait PrintSink: Send + Sync {
    fn name(&self) -> &'static str;
    /// Invia il file alla coda; restituisce l'identificativo del lavoro di sistema.
    fn submit(&self, queue: &str, file: &Path, title: &str, s: &PrintSettings) -> Result<String>;
    /// Il lavoro di sistema è terminato (stampato o rimosso)?
    fn is_done(&self, queue: &str, job_ref: &str) -> Result<bool>;
    /// Perché il lavoro di sistema non va avanti (carta finita, stampante
    /// spenta…), se si sa.
    fn problem(&self, _queue: &str, _job_ref: &str) -> Result<Option<String>> {
        Ok(None)
    }
    /// Toglie il lavoro dalla coda di sistema (lavoro annullato).
    fn remove(&self, _queue: &str, _job_ref: &str) -> Result<()> {
        Ok(())
    }
}

/// Tempo massimo per consegnare un lavoro alla coda di Windows: un driver
/// che non risponde non deve bloccare la coda AutoShare per sempre.
pub const WINDOWS_SUBMIT_LIMIT_SECS: u64 = 180;

pub fn system_print_sink() -> Box<dyn PrintSink> {
    if cfg!(windows) {
        Box::new(WindowsPrintSink)
    } else {
        Box::new(CupsSink)
    }
}

pub struct CupsSink;

pub fn lp_args(queue: &str, file: &Path, title: &str, s: &PrintSettings) -> Vec<String> {
    let mut a = vec!["-d".into(), queue.into(), "-n".into(), s.copies.to_string(), "-t".into(), title.into()];
    if let Some(m) = &s.media {
        a.extend(["-o".into(), format!("media={m}")]);
    }
    if let Some(f) = s.fit {
        let v = match f {
            FitMode::Fill => "fill",
            FitMode::Fit => "fit",
        };
        a.extend(["-o".into(), format!("print-scaling={v}")]);
    }
    for (k, v) in &s.options {
        a.extend(["-o".into(), format!("{k}={v}")]);
    }
    a.extend(["--".into(), file.to_string_lossy().into_owned()]);
    a
}

/// "request id is DNP_DS620-42 (1 file(s))" → "DNP_DS620-42".
pub fn parse_lp_request(out: &str) -> Option<String> {
    let rest = out.split("request id is ").nth(1)?;
    Some(rest.split_whitespace().next()?.to_string())
}

impl PrintSink for CupsSink {
    fn name(&self) -> &'static str {
        "CUPS"
    }

    fn submit(&self, queue: &str, file: &Path, title: &str, s: &PrintSettings) -> Result<String> {
        let args = lp_args(queue, file, title, s);
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = run("lp", &refs)?;
        parse_lp_request(&out).ok_or_else(|| BackendError::Parse { cmd: "lp".into(), detail: out.trim().to_string() })
    }

    fn is_done(&self, queue: &str, job_ref: &str) -> Result<bool> {
        let out = run("lpstat", &["-W", "not-completed", "-o", queue])?;
        Ok(!out.lines().any(|l| l.split_whitespace().next() == Some(job_ref)))
    }

    fn remove(&self, _queue: &str, job_ref: &str) -> Result<()> {
        run("cancel", &[job_ref]).map(drop)
    }
}

pub struct WindowsPrintSink;

/// Windows: stampa di immagini (JPEG, PNG, TIFF, BMP, GIF) con il driver
/// della stampante (System.Drawing.Printing): copie, formato carta per
/// nome, riempi/adatta, orientamento secondo la foto. Le opzioni private
/// del driver (finitura, taglio) restano quelle predefinite della
/// stampante sul principale.
pub const WINDOWS_PRINT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$img = [System.Drawing.Image]::FromFile($env:LANUSB_FILE)
try {
  $doc = New-Object System.Drawing.Printing.PrintDocument
  $doc.PrinterSettings.PrinterName = $env:LANUSB_QUEUE
  if (-not $doc.PrinterSettings.IsValid) { throw "stampante non trovata: $($env:LANUSB_QUEUE)" }
  $doc.DocumentName = $env:LANUSB_TITLE
  $doc.PrinterSettings.Copies = [int]$env:LANUSB_COPIES
  if ($env:LANUSB_MEDIA) {
    $m = $env:LANUSB_MEDIA
    $ps = $doc.PrinterSettings.PaperSizes | Where-Object { $_.PaperName -eq $m } | Select-Object -First 1
    if (-not $ps) { $ps = $doc.PrinterSettings.PaperSizes | Where-Object { $_.PaperName -like "*$m*" } | Select-Object -First 1 }
    if (-not $ps) { throw "formato «$m» non disponibile sulla stampante" }
    $doc.DefaultPageSettings.PaperSize = $ps
  }
  $paper = $doc.DefaultPageSettings.PaperSize
  $doc.DefaultPageSettings.Landscape = (($img.Width -gt $img.Height) -ne ($paper.Width -gt $paper.Height))
  $fill = $env:LANUSB_FIT -ne 'fit'
  $doc.add_PrintPage({
    param($sender, $e)
    $b = $e.PageSettings.Bounds
    $ir = $img.Width / $img.Height
    $pr = $b.Width / $b.Height
    if (($ir -gt $pr) -eq $fill) { $h = $b.Height; $w = $h * $ir } else { $w = $b.Width; $h = $w / $ir }
    $x = ($b.Width - $w) / 2 - $e.PageSettings.HardMarginX
    $y = ($b.Height - $h) / 2 - $e.PageSettings.HardMarginY
    $e.Graphics.DrawImage($img, [float]$x, [float]$y, [float]$w, [float]$h)
    $e.HasMorePages = $false
  })
  $doc.Print()
} finally { $img.Dispose() }
"#;

/// Il lavoro di sistema è ancora in coda? (per nome del documento)
pub const WINDOWS_JOB_PENDING_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
@(Get-PrintJob -PrinterName $env:LANUSB_QUEUE | Where-Object { $_.DocumentName -eq $env:LANUSB_TITLE }).Count
"#;

/// Formati che il principale Windows sa stampare da sé.
pub fn windows_printable(file: &Path) -> bool {
    let head = std::fs::read(file).map(|b| b.into_iter().take(8).collect::<Vec<u8>>()).unwrap_or_default();
    head.starts_with(&[0xFF, 0xD8]) // JPEG
        || head.starts_with(b"\x89PNG")
        || head.starts_with(b"II*\0")
        || head.starts_with(b"MM\0*") // TIFF
        || head.starts_with(b"BM")
        || head.starts_with(b"GIF8")
}

fn powershell_env(script: &str, env: &[(&str, String)], secs: u64) -> Result<String> {
    crate::backend::run_limited_env("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script], env, secs).map(|o| o.trim().to_string())
}

/// Lavoro di Windows con il nome del documento `title`.
fn windows_job(queue: &str, title: &str) -> Result<Option<crate::spooler::SysJob>> {
    use crate::spooler::PrintSpooler;
    Ok(crate::spooler::WindowsSpooler.jobs(queue)?.into_iter().find(|j| j.document == title))
}

impl PrintSink for WindowsPrintSink {
    fn name(&self) -> &'static str {
        crate::tr!("spooler di Windows", "Windows spooler")
    }

    fn submit(&self, queue: &str, file: &Path, title: &str, s: &PrintSettings) -> Result<String> {
        if !windows_printable(file) {
            return Err(BackendError::Failed {
                cmd: crate::tr!("stampa AutoShare", "AutoShare print").into(),
                code: None,
                stderr: crate::tr!("su un server Windows AutoShare stampa immagini (JPEG, PNG, TIFF, BMP); per PDF e documenti si usa la stampante condivisa dal programma", "on a Windows server AutoShare prints images (JPEG, PNG, TIFF, BMP); for PDFs and documents use the printer shared by the program").into(),
            });
        }
        if !s.options.is_empty() {
            tracing::info!("stampa su Windows: opzioni del driver {:?} non applicabili da qui, valgono quelle predefinite della stampante", s.options);
        }
        powershell_env(
            WINDOWS_PRINT_SCRIPT,
            &[
                ("LANUSB_FILE", file.to_string_lossy().into_owned()),
                ("LANUSB_QUEUE", queue.to_string()),
                ("LANUSB_TITLE", title.to_string()),
                ("LANUSB_COPIES", s.copies.to_string()),
                ("LANUSB_MEDIA", s.media.clone().unwrap_or_default()),
                ("LANUSB_FIT", match s.fit { Some(FitMode::Fit) => "fit".into(), _ => "fill".into() }),
            ],
            WINDOWS_SUBMIT_LIMIT_SECS,
        )
        .map_err(|e| match e {
            BackendError::Failed { code: None, .. } => BackendError::Failed {
                cmd: crate::tr!("stampa AutoShare", "AutoShare print").into(),
                code: None,
                stderr: crate::tr!(
                    format!("il driver della stampante non ha accettato il lavoro entro {} minuti (stampante spenta o driver bloccato?)", WINDOWS_SUBMIT_LIMIT_SECS / 60),
                    format!("the printer driver did not accept the job within {} minutes (printer off or driver stuck?)", WINDOWS_SUBMIT_LIMIT_SECS / 60)
                ),
            },
            e => e,
        })?;
        // Il nome del documento identifica il lavoro nello spooler.
        Ok(title.to_string())
    }

    fn is_done(&self, queue: &str, job_ref: &str) -> Result<bool> {
        if cfg!(windows) {
            // Chiamata di sistema: niente PowerShell ogni 2 secondi.
            return Ok(windows_job(queue, job_ref)?.is_none());
        }
        let n = powershell_env(WINDOWS_JOB_PENDING_SCRIPT, &[("LANUSB_QUEUE", queue.to_string()), ("LANUSB_TITLE", job_ref.to_string())], 60)?;
        Ok(n.trim() == "0")
    }

    fn problem(&self, queue: &str, job_ref: &str) -> Result<Option<String>> {
        let Some(j) = windows_job(queue, job_ref)? else { return Ok(None) };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        Ok(crate::spooler::job_problem(&j, now).map(|p| {
            // Il driver a volte dice di più (es. «Inchiostro esaurito»).
            let extra = j.status_text.trim();
            if extra.is_empty() {
                p.text().to_string()
            } else {
                format!("{} ({extra})", p.text())
            }
        }))
    }

    fn remove(&self, queue: &str, job_ref: &str) -> Result<()> {
        use crate::spooler::PrintSpooler;
        match windows_job(queue, job_ref)? {
            Some(j) => crate::spooler::WindowsSpooler.control(queue, j.id, crate::spooler::JobAction::Delete),
            None => Ok(()),
        }
    }
}

/// Destinazione finta: ricorda i lavori ricevuti.
#[derive(Default)]
pub struct MockSink {
    pub received: Mutex<Vec<(String, String, PrintSettings)>>,
}

impl PrintSink for MockSink {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn submit(&self, queue: &str, file: &Path, title: &str, s: &PrintSettings) -> Result<String> {
        std::fs::metadata(file)?;
        let mut g = self.received.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        g.push((queue.to_string(), title.to_string(), s.clone()));
        Ok(format!("{queue}-{}", g.len()))
    }

    fn is_done(&self, _queue: &str, _job_ref: &str) -> Result<bool> {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_resolution() {
        let mut presets = BTreeMap::new();
        presets.insert(
            "15x20 opaco".to_string(),
            PrintSettings { media: Some("w432h576".into()), fit: Some(FitMode::Fill), options: [("Finish".to_string(), "Matte".to_string())].into(), ..Default::default() },
        );
        let req = PrintSettings { copies: 3, preset: Some("15x20 opaco".into()), ..Default::default() };
        let r = req.resolve(&presets).unwrap();
        assert_eq!(r.copies, 3);
        assert_eq!(r.media.as_deref(), Some("w432h576"));
        assert_eq!(r.options.get("Finish").map(String::as_str), Some("Matte"));
        assert!(PrintSettings { preset: Some("x".into()), ..Default::default() }.resolve(&presets).is_err());
    }

    #[test]
    fn lp_command_line() {
        let s = PrintSettings { copies: 2, media: Some("w288h432".into()), fit: Some(FitMode::Fill), options: [("Cutter".to_string(), "2x6".to_string())].into(), ..Default::default() };
        let a = lp_args("DNP_DS620", Path::new("/tmp/f.jpg"), "Banco-1: f.jpg", &s).join(" ");
        assert_eq!(a, "-d DNP_DS620 -n 2 -t Banco-1: f.jpg -o media=w288h432 -o print-scaling=fill -o Cutter=2x6 -- /tmp/f.jpg");
        assert_eq!(parse_lp_request("request id is DNP_DS620-42 (1 file(s))\n").as_deref(), Some("DNP_DS620-42"));
    }

    #[test]
    fn windows_formats() {
        let d = tempfile::tempdir().unwrap();
        let f = |name: &str, b: &[u8]| {
            let p = d.path().join(name);
            std::fs::write(&p, b).unwrap();
            windows_printable(&p)
        };
        assert!(f("a.jpg", &[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(f("a.png", b"\x89PNG\r\n"));
        assert!(!f("a.pdf", b"%PDF-1.7"));
        assert!(WINDOWS_PRINT_SCRIPT.contains("PaperSizes") && WINDOWS_PRINT_SCRIPT.contains("$env:LANUSB_COPIES"));
    }
}
