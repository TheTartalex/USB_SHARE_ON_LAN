//! Supervisore del servizio: il lavoro vero lo fa un processo figlio
//! (`LANUSB_WORKER=1`). Se il figlio si chiude per un errore, un crash o
//! smette di rispondere, il supervisore lo riavvia da solo dopo pochi
//! secondi, e scrive il motivo nel log.
//!
//! I dispositivi già collegati via USB/IP non dipendono dal processo di
//! LanUSB (li tiene usbipd / il kernel): un riavvio non stacca una stampa in
//! corso fatta in USB fisico.

use std::ffi::OsString;
use std::time::{Duration, Instant};

/// Uscita del servizio quando l'utente lo ferma: non si riapre.
pub const STOP_CODE: i32 = 86;
pub const WORKER_ENV: &str = "LANUSB_WORKER";

/// Siamo il processo che lavora (e non il supervisore)?
pub fn is_worker() -> bool {
    std::env::var_os(WORKER_ENV).is_some()
}

const FIRST_BACKOFF: Duration = Duration::from_secs(2);
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Dopo tanto tempo senza problemi si riparte dall'attesa breve.
const STABLE: Duration = Duration::from_secs(300);
const CHECK_EVERY: Duration = Duration::from_secs(20);
/// Controlli falliti di fila prima di riavviare un server bloccato (~80 s).
const MAX_FAILED_CHECKS: u32 = 4;
/// Tempo concesso all'avvio prima di controllare.
const WARMUP: Duration = Duration::from_secs(60);

/// Esegue il servizio come figlio e lo tiene in vita. `health` dà l'indirizzo
/// da controllare quando il server deve rispondere (None = non serve, ad
/// esempio con l'avvio automatico del server spento).
pub async fn run<F, S>(health: impl Fn() -> Option<String>, stop: F) -> anyhow::Result<()>
where
    F: std::future::Future<Output = S>,
{
    let exe = std::env::current_exe()?;
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let jobs = KillTogether::new();
    let mut backoff = FIRST_BACKOFF;
    tokio::pin!(stop);
    tracing::info!("supervisore del servizio avviato (PID {})", std::process::id());
    loop {
        let started = Instant::now();
        let mut cmd = tokio::process::Command::new(&exe);
        cmd.args(&args).env(WORKER_ENV, "1").stdin(std::process::Stdio::null()).kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg(target_os = "linux")]
        // SAFETY: prctl nel figlio prima di exec; nessuna allocazione.
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::error!("avvio del servizio non riuscito: {e}; nuovo tentativo tra {} s", backoff.as_secs());
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        jobs.add(&child);
        let pid = child.id().unwrap_or(0);
        tracing::info!("servizio avviato (PID {pid})");
        let reason = tokio::select! {
            st = child.wait() => match st {
                Ok(s) if s.code() == Some(STOP_CODE) => {
                    tracing::info!("servizio fermato dall'utente");
                    return Ok(());
                }
                Ok(s) => describe_exit(s),
                Err(e) => format!("stato sconosciuto ({e})"),
            },
            r = hung(&health, started) => {
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_secs(10), child.wait()).await;
                r
            }
            _ = &mut stop => {
                // Arresto richiesto (systemd lo manda anche al figlio).
                if tokio::time::timeout(Duration::from_secs(10), child.wait()).await.is_err() {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                }
                tracing::info!("servizio fermato");
                return Ok(());
            }
        };
        if started.elapsed() >= STABLE {
            backoff = FIRST_BACKOFF;
        }
        tracing::warn!("il servizio (PID {pid}) si è chiuso: {reason}. Riavvio tra {} s", backoff.as_secs());
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn describe_exit(s: std::process::ExitStatus) -> String {
    match s.code() {
        Some(0) => "uscita normale".into(),
        Some(c) => {
            let u = c as u32;
            let what = match u {
                0xC000_0005 => " (accesso alla memoria non valido)",
                0xC000_00FD => " (pila esaurita)",
                0xC000_0409 => " (errore interno, interrotto)",
                0xC000_013A => " (interrotto con CTRL+C)",
                0xC000_0017 | 0xC000_009A => " (memoria esaurita)",
                1 => " (errore: vedi le righe precedenti)",
                101 => " (errore interno)",
                _ => "",
            };
            if u > 0xFFFF { format!("codice 0x{u:08X}{what}") } else { format!("codice {c}{what}") }
        }
        None => {
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                if let Some(sig) = s.signal() {
                    return format!("segnale {sig}");
                }
            }
            "interrotto".into()
        }
    }
}

/// Finisce quando il server, che dovrebbe rispondere, non risponde più.
async fn hung(health: &impl Fn() -> Option<String>, started: Instant) -> String {
    let http = reqwest::Client::builder().timeout(Duration::from_secs(10)).no_proxy().build().unwrap_or_default();
    let mut failed = 0u32;
    let mut last = String::new();
    loop {
        tokio::time::sleep(CHECK_EVERY).await;
        if started.elapsed() < WARMUP {
            continue;
        }
        let Some(url) = health() else {
            failed = 0;
            continue;
        };
        match http.get(&url).send().await {
            Ok(r) if !r.status().is_server_error() => failed = 0,
            Ok(r) => {
                failed += 1;
                last = format!("risposta {}", r.status());
            }
            Err(e) => {
                failed += 1;
                last = e.to_string();
            }
        }
        if failed >= MAX_FAILED_CHECKS {
            return format!("non risponde da {} s ({last})", (CHECK_EVERY * failed).as_secs());
        }
    }
}

/// Su Windows: i figli muoiono con il supervisore (anche se l'attività
/// pianificata lo termina di colpo), ma i loro figli (installer,
/// PowerShell, programmi remoti) restano liberi.
struct KillTogether {
    #[cfg(windows)]
    job: isize,
}

impl KillTogether {
    #[cfg(windows)]
    fn new() -> Self {
        use windows_sys::Win32::System::JobObjects::*;
        // SAFETY: chiamate Win32 con strutture locali inizializzate a zero.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if !job.is_null() {
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
            }
            job as isize
        };
        Self { job }
    }

    #[cfg(not(windows))]
    fn new() -> Self {
        Self {}
    }

    #[cfg(windows)]
    fn add(&self, child: &tokio::process::Child) {
        if self.job == 0 {
            return;
        }
        if let Some(h) = child.raw_handle() {
            // SAFETY: maniglie valide (lavoro creato sopra, processo vivo).
            unsafe {
                windows_sys::Win32::System::JobObjects::AssignProcessToJobObject(self.job as _, h as _);
            }
        }
    }

    #[cfg(not(windows))]
    fn add(&self, _child: &tokio::process::Child) {}
}

/// Programmi di servizio (ffmpeg della webcam…) che devono morire con chi li
/// ha avviati: se il servizio cade, una cattura rimasta orfana terrebbe la
/// webcam occupata e la successiva non partirebbe. Da chiamare prima di
/// `spawn` (Linux) e con il figlio avviato (Windows).
pub fn die_with_me(cmd: &mut tokio::process::Command) {
    #[cfg(target_os = "linux")]
    // SAFETY: prctl nel figlio prima di exec; nessuna allocazione.
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = cmd;
}

/// Vedi [`die_with_me`]: su Windows il figlio entra in un lavoro che si
/// chiude (e lo termina) quando questo processo finisce, in qualunque modo.
pub fn tie_child(child: &tokio::process::Child) {
    static JOB: std::sync::OnceLock<KillTogether> = std::sync::OnceLock::new();
    JOB.get_or_init(KillTogether::new).add(child);
}

#[cfg(test)]
mod tests {
    #[test]
    fn exit_descriptions() {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(super::describe_exit(std::process::ExitStatus::from_raw(0)), "uscita normale");
            assert!(super::describe_exit(std::process::ExitStatus::from_raw(1 << 8)).starts_with("codice 1"));
            assert_eq!(super::describe_exit(std::process::ExitStatus::from_raw(9)), "segnale 9");
        }
    }
}
