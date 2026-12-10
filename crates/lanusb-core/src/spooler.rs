//! Code di stampa del sistema: stato e pausa/ripresa.
//!
//! Servono alAutoShare delle stampanti: lo stato "lavoro in
//! corso" alimenta l'arbitro, e la pausa permette il prestito in USB fisico
//! (manutenzione DNP / Epson) senza conflitti con le stampe in arrivo.
//!
//! * Windows: spooler; i lavori si contano con la chiamata di sistema
//!   (ogni 2 secondi, senza avviare PowerShell), pausa e ripresa via PowerShell.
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

/// Lavori in coda con OpenPrinter/EnumJobs: niente processi da avviare.
#[cfg(windows)]
fn native_job_count(queue: &str) -> Option<usize> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Graphics::Printing::{ClosePrinter, EnumJobsW, OpenPrinterW};
    let name: Vec<u16> = queue.encode_utf16().chain(std::iter::once(0)).collect();
    let mut h: HANDLE = std::ptr::null_mut();
    // SAFETY: nome terminato da zero, h valido finché non si chiude.
    if unsafe { OpenPrinterW(name.as_ptr(), &mut h, std::ptr::null()) } == 0 {
        return None;
    }
    let (mut need, mut n) = (0u32, 0u32);
    // Prima chiamata senza memoria: dice quanta ne serve (0 = coda vuota).
    let ok = unsafe { EnumJobsW(h, 0, u32::MAX, 1, std::ptr::null_mut(), 0, &mut need, &mut n) } != 0;
    let count = if ok || need == 0 {
        Some(n as usize)
    } else {
        let mut buf = vec![0u8; need as usize + 1024];
        let ok = unsafe { EnumJobsW(h, 0, u32::MAX, 1, buf.as_mut_ptr(), buf.len() as u32, &mut need, &mut n) } != 0;
        ok.then_some(n as usize)
    };
    unsafe { ClosePrinter(h) };
    count
}

impl PrintSpooler for WindowsSpooler {
    fn job_count(&self, queue: &str) -> Result<usize> {
        #[cfg(windows)]
        if let Some(n) = native_job_count(queue) {
            return Ok(n);
        }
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

    /// Conteggio con la chiamata di sistema (gira sulle macchine Windows della CI).
    #[cfg(windows)]
    #[test]
    fn native_count() {
        assert_eq!(native_job_count("LanUSB coda che non esiste"), None);
        let pdf = native_job_count("Microsoft Print to PDF");
        eprintln!("Microsoft Print to PDF: {pdf:?}");
        if let Some(n) = pdf {
            assert_eq!(n, 0);
            assert_eq!(WindowsSpooler.job_count("Microsoft Print to PDF").unwrap(), 0);
        }
    }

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
