//! Stampa in AutoShare: i lavori di tutte le postazioni entrano in una
//! coda comune sul principale, ognuno con le impostazioni scelte da chi lo
//! manda (o con un preset del produttore, es. "DS620 15×20 opaco").
//!
//! * Debian 13 / macOS: CUPS (`lp` con le opzioni del driver).
//! * Windows: la via principale è la stampante condivisa con il driver del
//!   produttore (le impostazioni del driver viaggiano con il lavoro e lo
//!   spooler le applica); la stampa diretta di file con preset dal
//!   servizio arriva con la Fase 5.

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
        let base = presets.get(name).ok_or_else(|| format!("preset «{name}» non definito sul principale"))?;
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
            return Err("copie: da 1 a 999".into());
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
}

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
}

pub struct WindowsPrintSink;

impl PrintSink for WindowsPrintSink {
    fn name(&self) -> &'static str {
        "spooler di Windows"
    }

    fn submit(&self, _queue: &str, _file: &Path, _title: &str, _s: &PrintSettings) -> Result<String> {
        Err(BackendError::Failed {
            cmd: "stampa AutoShare".into(),
            code: None,
            stderr: "su un principale Windows stampa dalla stampante condivisa (le impostazioni del driver scelte sulla postazione vengono applicate); l'invio di file con preset arriva con la Fase 5".into(),
        })
    }

    fn is_done(&self, _queue: &str, _job_ref: &str) -> Result<bool> {
        Ok(true)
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
        let mut g = self.received.lock().unwrap();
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
}
