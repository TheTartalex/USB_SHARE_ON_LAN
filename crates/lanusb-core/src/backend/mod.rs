//! Comandi USB/IP.
//!
//! * Server Windows: [`usbipd::UsbipdBackend`] (usbipd-win).
//! * Server Linux / Debian 13: [`linux::LinuxHostBackend`] (modulo kernel
//!   `usbip-host`, pacchetto Debian `usbip`).
//! * Server Mac: [`macos::MacHostBackend`] (solo AutoShare).
//! * Client Windows (usbip-win2) e Linux: [`client::UsbipClient`], stessa
//!   riga di comando `usbip attach/port/detach`.
//! * [`mock::MockBackend`]: dispositivi finti per prove e sviluppo GUI.

pub mod client;
pub mod linux;
pub mod macos;
pub mod mock;
pub mod usbipd;

use crate::model::UsbDeviceInfo;
use std::process::Command;

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("{}", crate::tr!(format!("comando `{cmd}` non trovato o non eseguibile: {source}"), format!("command `{cmd}` not found or cannot be run: {source}")))]
    Spawn { cmd: String, source: std::io::Error },
    #[error("{}", crate::tr!(format!("comando `{cmd}` fallito (codice {code:?}): {stderr}"), format!("command `{cmd}` failed (code {code:?}): {stderr}")))]
    Failed { cmd: String, code: Option<i32>, stderr: String },
    #[error("{}", crate::tr!(format!("risposta non comprensibile da `{cmd}`: {detail}"), format!("unexpected answer from `{cmd}`: {detail}")))]
    Parse { cmd: String, detail: String },
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{}", crate::tr!(format!("dispositivo {0} non trovato", .0), format!("device {0} not found", .0)))]
    NotFound(String),
    /// Programma necessario assente: il messaggio dice già cosa fare.
    #[error("{0}")]
    Unavailable(String),
}

pub type Result<T> = std::result::Result<T, BackendError>;

/// Lato server: elenca i dispositivi e li esporta via USB/IP.
pub trait HostBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn list(&self) -> Result<Vec<UsbDeviceInfo>>;
    /// Rende il dispositivo collegabile da remoto. Finché nessuno si collega,
    /// resta utilizzabile sul server.
    fn share(&self, busid: &str) -> Result<()>;
    fn unshare(&self, busid: &str) -> Result<()>;
    /// Scollega la postazione remota collegata al dispositivo, se c'è.
    fn disconnect(&self, busid: &str) -> Result<()>;
    /// Il dispositivo si può dare intero a un client (USB fisico)?
    fn physical(&self) -> bool {
        true
    }
    /// Spegne la sospensione automatica USB del dispositivo (controller,
    /// stampanti 3D e laser: niente pause a metà lavoro). `Ok(false)`: il
    /// sistema non ne ha bisogno o non lo permette da qui.
    fn keep_awake(&self, _busid: &str) -> Result<bool> {
        Ok(false)
    }
    /// Rimette in funzione i dispositivi condivisi rimasti bloccati in
    /// errore (rifiutano ogni collegamento) e dice quali, con l'esito.
    fn recover(&self) -> Vec<(String, Result<()>)> {
        Vec::new()
    }
}

/// Avviato da PowerShell 7, Windows PowerShell 5 erediterebbe i percorsi
/// dei moduli della 7 e non caricherebbe i propri (Get-PnpDevice...).
/// PowerShell scrive in UTF-8 (senza BOM) invece che nella codifica OEM,
/// così i nomi con lettere accentate (o fuori dalla codepage) arrivano interi.
pub(crate) const PS_UTF8: &str = "try { [Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false } catch {}; ";

/// Argomenti con [`PS_UTF8`] davanti allo script di `-Command`.
fn ps_args(program: &str, args: &[&str]) -> Vec<String> {
    let p = program.to_ascii_lowercase();
    let ps = p.ends_with("powershell.exe") || p.ends_with("powershell") || p.ends_with("pwsh") || p.ends_with("pwsh.exe");
    let mut out = Vec::with_capacity(args.len());
    let mut next_is_script = false;
    for a in args {
        out.push(if next_is_script { format!("{PS_UTF8}{a}") } else { (*a).to_string() });
        next_is_script = ps && a.eq_ignore_ascii_case("-Command");
    }
    out
}

fn clean_env(c: &mut Command, program: &str) {
    let p = program.to_ascii_lowercase();
    if p.ends_with("powershell.exe") || p.ends_with("powershell") {
        c.env_remove("PSModulePath");
    }
}

/// Come [`run`], ma ferma il comando se supera `secs` secondi (per i
/// programmi che potrebbero aspettare una risposta che nessuno darà).
pub fn run_limited(program: &str, args: &[&str], secs: u64) -> Result<String> {
    run_limited_env(program, args, &[], secs)
}

/// Come [`run_limited`], con variabili d'ambiente in più (per passare
/// valori qualsiasi a uno script senza metterli nella riga di comando).
pub fn run_limited_env(program: &str, args: &[&str], env: &[(&str, String)], secs: u64) -> Result<String> {
    run_limited_codes(program, args, env, secs, &[])
}

/// Come [`run_limited_env`], ma i codici di uscita in `fine` non sono errori
/// (pnputil: 259 «già aggiornato», 3010 «serve un riavvio»).
pub fn run_limited_codes(program: &str, args: &[&str], env: &[(&str, String)], secs: u64, fine: &[i32]) -> Result<String> {
    use std::io::Read;
    use std::process::Stdio;
    let cmd = format!("{program} {}", args.join(" "));
    let mut c = Command::new(program);
    c.args(ps_args(program, args)).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    for (k, v) in env {
        c.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    clean_env(&mut c, program);
    let mut child = c.spawn().map_err(|source| {
        tracing::warn!("comando non avviato: {cmd}: {source}");
        BackendError::Spawn { cmd: cmd.clone(), source }
    })?;
    let pipe = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut v);
            }
            crate::text::decode(&v).into_owned()
        })
    };
    let out = pipe(child.stdout.take().map(|r| Box::new(r) as _));
    let err = pipe(child.stderr.take().map(|r| Box::new(r) as _));
    let start = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|source| BackendError::Spawn { cmd: cmd.clone(), source })? {
            break st;
        }
        if start.elapsed().as_secs() >= secs {
            let _ = child.kill();
            let _ = child.wait();
            log_cmd(&cmd, start.elapsed(), None, "nessuna risposta");
            return Err(BackendError::Failed { cmd, code: None, stderr: crate::tr!(format!("nessuna risposta dopo {secs} s"), format!("no answer after {secs} s")) });
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if let Some(c) = status.code().filter(|c| fine.contains(c)) {
        tracing::info!("comando ({} ms, codice {c}: va bene così): {cmd}", start.elapsed().as_millis());
        return Ok(out);
    }
    let why = failure_text(&out, &err);
    log_cmd(&cmd, start.elapsed(), status.code(), &why);
    if !status.success() {
        return Err(BackendError::Failed { cmd, code: status.code(), stderr: why });
    }
    Ok(out)
}

/// Perché un comando è fallito: lo standard error o, se è vuoto (pnputil
/// scrive tutto sullo standard output), le ultime righe dell'uscita.
fn failure_text(out: &str, err: &str) -> String {
    if !err.trim().is_empty() {
        return err.trim().to_string();
    }
    let lines: Vec<&str> = out.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join(" · ")
}

/// Scollegare qualcosa che non è già più collegato: non è un guasto (il
/// cavo è stato tolto, o l'altro PC ha staccato per primo).
fn already_detached(cmd: &str, stderr: &str) -> bool {
    let (c, e) = (cmd.to_ascii_lowercase(), stderr.to_lowercase());
    (c.contains("detach --busid") && e.contains("no device with busid"))
        || (c.contains("detach -p") && ["non connesso", "not connected", "non è connesso"].iter().any(|k| e.contains(k)))
}

/// Il risultato di uno scollegamento: già scollegato vale come riuscito.
pub fn detached(r: Result<String>) -> Result<()> {
    match r {
        Err(BackendError::Failed { cmd, stderr, .. }) if already_detached(&cmd, &stderr) => Ok(()),
        r => r.map(drop),
    }
}

/// Comandi verso i dispositivi e il sistema, nel log: quelli che cambiano
/// qualcosa sempre, le letture frequenti (elenchi, stato) solo in debug.
pub fn log_cmd(cmd: &str, took: std::time::Duration, code: Option<i32>, stderr: &str) {
    let short: String = if cmd.chars().count() > 400 { cmd.chars().take(400).chain("…".chars()).collect() } else { cmd.to_string() };
    let short = short.replace(['\r', '\n'], " ");
    let ms = took.as_millis();
    if code != Some(0) && already_detached(cmd, stderr) {
        tracing::info!("già scollegato ({ms} ms): {short}");
        return;
    }
    if code != Some(0) {
        let e: String = stderr.trim().chars().take(600).collect();
        tracing::warn!("comando non riuscito ({}, {ms} ms): {short} · {e}", code.map_or("interrotto".to_string(), |c| format!("codice {c}")));
        return;
    }
    let l = cmd.to_ascii_lowercase();
    let read_only = [" list", " state", "get-", " query", "dpkg-query", " show", "--version", " version"].iter().any(|k| l.contains(k));
    if read_only {
        tracing::debug!("comando ({ms} ms): {short}");
    } else {
        tracing::info!("comando ({ms} ms): {short}");
    }
}

/// Esegue un comando esterno e ne restituisce lo standard output.
pub fn run(program: &str, args: &[&str]) -> Result<String> {
    let cmd = format!("{program} {}", args.join(" "));
    let mut c = Command::new(program);
    c.args(ps_args(program, args));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    clean_env(&mut c, program);
    let start = std::time::Instant::now();
    let out = c.output().map_err(|source| {
        tracing::warn!("comando non avviato: {cmd}: {source}");
        BackendError::Spawn { cmd: cmd.clone(), source }
    })?;
    log_cmd(&cmd, start.elapsed(), out.status.code(), &crate::text::decode(&out.stderr));
    if !out.status.success() {
        return Err(BackendError::Failed {
            cmd,
            code: out.status.code(),
            stderr: crate::text::decode(&out.stderr).trim().to_string(),
        });
    }
    Ok(crate::text::decode(&out.stdout).into_owned())
}

#[cfg(test)]
mod ps_tests {
    use super::{ps_args, PS_UTF8};

    #[test]
    fn failures_say_why_and_harmless_ones_are_fine() {
        use super::{already_detached, detached, failure_text, BackendError};
        assert_eq!(failure_text("a\n\nb\n", " no \n"), "no");
        assert_eq!(failure_text("1\n2\n\n3\n4\n5\n", ""), "2 · 3 · 4 · 5");
        assert_eq!(failure_text("", ""), "");
        assert!(already_detached("usbipd detach --busid 3-5", "usbipd: error: There is no device with busid '3-5'."));
        assert!(already_detached(r"C:\Program Files\USBip\usbip.exe detach -p 1", "error: Dispositivo non connesso."));
        assert!(!already_detached("usbipd bind --busid 3-5", "usbipd: error: There is no device with busid '3-5'."));
        let e = |s: &str| Err(BackendError::Failed { cmd: "usbip detach -p 1".into(), code: Some(1), stderr: s.into() });
        assert!(detached(e("error: The device is not connected.")).is_ok());
        assert!(detached(e("error: access denied")).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn some_exit_codes_are_fine() {
        use super::run_limited_codes;
        let sh = |c: &str, fine: &[i32]| run_limited_codes("sh", &["-c", c], &[], 10, fine);
        assert_eq!(sh("echo fatto; exit 3", &[3]).unwrap().trim(), "fatto");
        assert!(sh("echo perche; exit 4", &[3]).unwrap_err().to_string().contains("perche"));
    }

    #[test]
    fn utf8_prefix_only_on_powershell_script() {
        let a = ps_args("powershell.exe", &["-NoProfile", "-Command", "Get-Printer"]);
        assert_eq!(a, vec!["-NoProfile".to_string(), "-Command".into(), format!("{PS_UTF8}Get-Printer")]);
        assert_eq!(ps_args("pnputil", &["-Command", "x"]), vec!["-Command".to_string(), "x".into()]);
    }
}
