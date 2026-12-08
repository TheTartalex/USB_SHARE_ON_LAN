//! Code di stampa del sistema: stato e pausa/ripresa.
//!
//! Servono alla condivisione vera delle stampanti: lo stato "lavoro in
//! corso" alimenta l'arbitro, e la pausa permette il prestito USB dedicato
//! (manutenzione DNP / Epson) senza conflitti con le stampe in arrivo.
//!
//! * Windows: spooler, via PowerShell.
//! * Linux / Debian 13: CUPS (`lpstat`, `cupsdisable`, `cupsenable`).
//!   `cupsdisable` ferma la stampa ma la coda continua ad accettare lavori.

use crate::backend::{run, Result};

pub trait PrintSpooler: Send + Sync {
    /// Lavori presenti nella coda (in stampa o in attesa).
    fn job_count(&self, queue: &str) -> Result<usize>;
    fn pause(&self, queue: &str) -> Result<()>;
    fn resume(&self, queue: &str) -> Result<()>;
    /// Code di stampa disponibili (per le impostazioni del dispositivo).
    fn queues(&self) -> Result<Vec<String>>;
}

/// Spooler del sistema operativo corrente.
pub fn system_spooler() -> Box<dyn PrintSpooler> {
    if cfg!(windows) {
        Box::new(WindowsSpooler)
    } else {
        Box::new(CupsSpooler)
    }
}

pub struct WindowsSpooler;

/// Stringa PowerShell tra apici singoli (l'apice si raddoppia).
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn powershell(script: &str) -> Result<String> {
    run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
}

impl PrintSpooler for WindowsSpooler {
    fn job_count(&self, queue: &str) -> Result<usize> {
        let out = powershell(&format!("@(Get-PrintJob -PrinterName {}).Count", ps_quote(queue)))?;
        Ok(out.trim().parse().unwrap_or(0))
    }

    fn pause(&self, queue: &str) -> Result<()> {
        powershell(&format!(
            "Get-CimInstance Win32_Printer | Where-Object Name -eq {} | Invoke-CimMethod -MethodName Pause | Out-Null",
            ps_quote(queue)
        ))
        .map(drop)
    }

    fn resume(&self, queue: &str) -> Result<()> {
        powershell(&format!(
            "Get-CimInstance Win32_Printer | Where-Object Name -eq {} | Invoke-CimMethod -MethodName Resume | Out-Null",
            ps_quote(queue)
        ))
        .map(drop)
    }

    fn queues(&self) -> Result<Vec<String>> {
        let out = powershell("Get-Printer | ForEach-Object { $_.Name }")?;
        Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
    }
}

pub struct CupsSpooler;

impl PrintSpooler for CupsSpooler {
    fn job_count(&self, queue: &str) -> Result<usize> {
        Ok(run("lpstat", &["-o", queue])?.lines().filter(|l| !l.trim().is_empty()).count())
    }

    fn pause(&self, queue: &str) -> Result<()> {
        run("cupsdisable", &[queue]).map(drop)
    }

    fn resume(&self, queue: &str) -> Result<()> {
        run("cupsenable", &[queue]).map(drop)
    }

    fn queues(&self) -> Result<Vec<String>> {
        Ok(parse_lpstat_queues(&run("lpstat", &["-e"])?))
    }
}

fn parse_lpstat_queues(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_quoting() {
        assert_eq!(ps_quote("DNP DS620"), "'DNP DS620'");
        assert_eq!(ps_quote("Bob's printer"), "'Bob''s printer'");
    }

    #[test]
    fn lpstat_queues() {
        assert_eq!(parse_lpstat_queues("DNP_DS620\nEPSON_SL-D800\n\n"), vec!["DNP_DS620", "EPSON_SL-D800"]);
    }
}
