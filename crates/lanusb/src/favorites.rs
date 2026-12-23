//! Preferiti: dispositivi che questo utente vuole sempre in USB fisico.
//! L'agente li collega all'accesso e li ricollega se cadono (rete, server
//! riavviato, passaggio a un altro client): tre tentativi ravvicinati, poi
//! un nuovo giro ogni cinque minuti. «Scollega tutto» (menu dell'icona,
//! combinazione di tasti scelta, `lanusb disconnect-all`, pulsante della finestra) li
//! mette in pausa fino al prossimo accesso o a «Riprendi i preferiti».
//!
//! Un preferito «solo durante lo streaming» (volante, controller) si
//! collega soltanto mentre è in corso una sessione di Sunshine, Apollo o di
//! un altro programma di streaming (vedi [`crate::stream`]). Dalla 0.4.4 un
//! preferito può collegarsi anche solo mentre è aperto un certo programma
//! (il plotter con il suo programma di taglio) o in certi orari.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Favorite {
    /// Server (indirizzo, nome o identificativo, come per `--server`).
    pub server: String,
    /// Chiave del dispositivo sul server.
    pub key: String,
    #[serde(default)]
    pub name: String,
    /// Quando collegarlo.
    #[serde(default, skip_serializing_if = "When::is_always")]
    pub when: When,
    /// Con [`When::Program`]: nome del programma ("lightburn.exe").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub program: String,
    /// Con [`When::Hours`]: orario in cui tenerlo collegato.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<Hours>,
}

/// Dalle… alle… (minuti dalla mezzanotte), nei giorni scelti.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hours {
    pub from: u16,
    pub to: u16,
    /// Un bit per giorno, lunedì = 1.
    pub days: u8,
}

impl Hours {
    /// `day`: 0 = lunedì. Un orario che passa la mezzanotte (22–6) vale per
    /// la sera del giorno scelto e la mattina dopo.
    pub fn contains(&self, day: u8, minute: u16) -> bool {
        let on = |d: u8| self.days & (1 << (d % 7)) != 0;
        if self.from <= self.to {
            on(day) && (self.from..self.to).contains(&minute)
        } else {
            (on(day) && minute >= self.from) || (on(day + 6) && minute < self.to)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Solo mentre è in corso una sessione di streaming.
    Stream,
    /// Solo mentre è aperto il programma scelto.
    Program,
    /// Solo negli orari scelti.
    Hours,
    /// Sempre, dall'accesso (anche i valori di versioni più nuove).
    #[default]
    #[serde(other)]
    Always,
}

impl When {
    fn is_always(&self) -> bool {
        *self == When::Always
    }
}

/// Che cosa succede adesso su questo PC, per i preferiti a condizione.
#[derive(Debug, Clone, Default)]
pub struct Now {
    pub streaming: bool,
    /// Programmi aperti, minuscoli ("lightburn.exe").
    pub programs: std::collections::BTreeSet<String>,
    /// Giorno (0 = lunedì) e minuto.
    pub clock: (u8, u16),
}

/// I preferiti da tenere collegati adesso.
pub fn wanted(all: Vec<Favorite>, paused: bool, now: &Now) -> Vec<Favorite> {
    if paused {
        return Vec::new();
    }
    all.into_iter()
        .filter(|f| match f.when {
            When::Always => true,
            When::Stream => now.streaming,
            When::Program => now.programs.contains(&program_name(&f.program)),
            When::Hours => f.hours.is_some_and(|h| h.contains(now.clock.0, now.clock.1)),
        })
        .collect()
}

/// Nome con cui si confrontano i programmi: solo il file, minuscolo, senza
/// `.exe` (così vale lo stesso su ogni sistema).
pub fn program_name(p: &str) -> String {
    let n = p.trim().trim_matches('"').rsplit(['/', '\\']).next().unwrap_or_default().to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

/// Programmi aperti da scegliere: niente parti del sistema né LanUSB.
pub fn running_programs(all: bool) -> std::collections::BTreeSet<String> {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
    s.processes()
        .values()
        .filter(|p| {
            let Some(e) = p.exe() else { return all };
            let e = e.to_string_lossy().to_lowercase();
            all || !(e.starts_with("c:\\windows\\") || e.contains("\\windowsapps\\microsoft.") || e.starts_with("/usr/lib/") || e.starts_with("/usr/libexec/") || e.starts_with("/usr/sbin/") || e.starts_with("/system/") || e.starts_with("/usr/bin/"))
        })
        .filter_map(|p| {
            // Su Linux il nome del processo è tagliato a 15 caratteri.
            let n = p.exe().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.name().to_string_lossy().into_owned());
            let n = program_name(&n);
            (!n.is_empty() && (all || !n.starts_with("lanusb"))).then_some(n)
        })
        .collect()
}

/// Giorno (0 = lunedì) e minuto dal testo «2026-12-23 22:40:…».
fn clock_of(t: &str) -> Option<(u8, u16)> {
    let n = |a: usize, b: usize| t.get(a..b)?.parse::<u32>().ok();
    let (y, m, d, h, min) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?);
    let date = time::Date::from_calendar_date(y as i32, time::Month::try_from(m as u8).ok()?, d as u8).ok()?;
    Some((date.weekday().number_days_from_monday(), (h * 60 + min) as u16))
}

fn clock() -> (u8, u16) {
    clock_of(&crate::logfile::local_now()).unwrap_or_default()
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("favorites.json")
}

fn pause_file() -> PathBuf {
    crate::gui::user_dir().join("favorites-paused")
}

pub fn load() -> Vec<Favorite> {
    load_from(&file())
}

fn load_from(p: &Path) -> Vec<Favorite> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_to(p: &Path, v: &[Favorite]) -> std::io::Result<()> {
    lanusb_core::fsutil::write_atomic(p, &serde_json::to_vec_pretty(v).unwrap_or_default())
}

/// Aggiunge (`on`) o toglie un preferito.
pub fn set(f: Favorite, on: bool) -> std::io::Result<()> {
    set_in(&file(), f, on)
}

fn set_in(p: &Path, f: Favorite, on: bool) -> std::io::Result<()> {
    let mut v = load_from(p);
    v.retain(|x| !(x.key == f.key && x.server == f.server));
    if on {
        v.push(f);
    }
    save_to(p, &v)
}

pub fn paused() -> bool {
    pause_file().exists()
}

pub fn set_paused(on: bool) {
    let p = pause_file();
    if on {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&p, b"");
    } else {
        let _ = std::fs::remove_file(&p);
    }
}

/// «Scollega tutto»: preferiti in pausa e dispositivi presi dalla finestra
/// rilasciati. Restituisce quanti ne ha rilasciati la finestra.
pub async fn disconnect_all() -> usize {
    set_paused(true);
    crate::gui::stop_all_in_running_instance().await
}

/// Quando ritentare dopo che il comando di un preferito è finito.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Retry {
    pub failures: u32,
}

impl Retry {
    /// `ran`: quanto è durato. Più di un minuto = era collegato (caduto per
    /// rete o passaggio): si riparte subito. Altrimenti tre tentativi
    /// ravvicinati, poi ogni cinque minuti.
    pub fn after(&mut self, ran: Duration) -> Duration {
        if ran >= Duration::from_secs(60) {
            self.failures = 0;
            return Duration::from_secs(10);
        }
        self.failures += 1;
        if self.failures >= 3 {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(5 * u64::from(self.failures))
        }
    }
}

struct Held {
    child: tokio::process::Child,
    stdin: Option<tokio::process::ChildStdin>,
    started: Instant,
}

/// Avvia `lanusb use` senza finestra; chiudendo il suo ingresso il
/// dispositivo viene rilasciato.
pub fn spawn_use(exe: &Path, server: &str, key: &str, client_name: &str) -> std::io::Result<(tokio::process::Child, Option<tokio::process::ChildStdin>)> {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.args(["use", key, "--server", server, "--name", client_name, "--release-on-stdin-close"]);
    cmd.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn()?;
    let stdin = child.stdin.take();
    Ok((child, stdin))
}

/// Rilascia un dispositivo preso con [`spawn_use`].
pub async fn stop_use(mut child: tokio::process::Child, stdin: Option<tokio::process::ChildStdin>) {
    drop(stdin);
    if tokio::time::timeout(Duration::from_secs(10), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// Preferiti collegati adesso (server, chiave), per lo stato dell'API.
static CONNECTED: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

pub fn connected() -> Vec<(String, String)> {
    CONNECTED.lock().map(|v| v.clone()).unwrap_or_default()
}

/// Agente: tiene collegati i preferiti finché il processo vive.
pub async fn run(exe: PathBuf, client_name: String) {
    // Nuovo accesso: la pausa di «Scollega tutto» finisce.
    set_paused(false);
    let mut held: HashMap<(String, String), Held> = HashMap::new();
    let mut retry: HashMap<(String, String), (Retry, Instant)> = HashMap::new();
    let mut was_streaming = false;
    // Programma chiuso da poco: si aspetta, qualcuno lo riapre subito.
    let mut last_seen: HashMap<String, Instant> = HashMap::new();
    loop {
        let all = load();
        // Lo stato dello streaming serve solo se c'è un preferito che lo aspetta.
        let streaming = all.iter().any(|f| f.when == When::Stream) && tokio::task::spawn_blocking(|| crate::stream::status().active).await.unwrap_or(false);
        if streaming != was_streaming {
            tracing::info!("streaming {}", if streaming { "iniziato: collego i preferiti dello streaming" } else { "finito: rilascio i preferiti dello streaming" });
            was_streaming = streaming;
        }
        let mut now = Now { streaming, clock: clock(), ..Now::default() };
        if all.iter().any(|f| f.when == When::Program) {
            for p in tokio::task::spawn_blocking(|| running_programs(true)).await.unwrap_or_default() {
                last_seen.insert(p, Instant::now());
            }
            last_seen.retain(|_, t| t.elapsed() < Duration::from_secs(15));
            now.programs = last_seen.keys().cloned().collect();
        }
        let want = wanted(all, paused(), &now);
        let wanted = |k: &(String, String)| want.iter().any(|f| f.server == k.0 && f.key == k.1);
        // Tolti dai preferiti o in pausa: si rilasciano.
        let drop_keys: Vec<_> = held.keys().filter(|k| !wanted(k)).cloned().collect();
        for k in drop_keys {
            if let Some(h) = held.remove(&k) {
                stop_use(h.child, h.stdin).await;
            }
            retry.remove(&k);
        }
        // Finiti da soli: si ritenta più tardi.
        let ended: Vec<_> = held.iter_mut().filter_map(|(k, h)| h.child.try_wait().ok().flatten().map(|_| k.clone())).collect();
        for k in ended {
            if let Some(h) = held.remove(&k) {
                let e = retry.entry(k.clone()).or_insert((Retry::default(), Instant::now()));
                let wait = e.0.after(h.started.elapsed());
                e.1 = Instant::now() + wait;
                tracing::info!("preferito {} sul server {}: di nuovo tra {} s", k.1, k.0, wait.as_secs());
            }
        }
        for f in &want {
            let k = (f.server.clone(), f.key.clone());
            if held.contains_key(&k) || retry.get(&k).is_some_and(|(_, at)| *at > Instant::now()) {
                continue;
            }
            match spawn_use(&exe, &f.server, &f.key, &client_name) {
                Ok((child, stdin)) => {
                    tracing::info!("preferito {} sul server {}: collegamento", f.key, f.server);
                    held.insert(k, Held { child, stdin, started: Instant::now() });
                }
                Err(e) => {
                    tracing::warn!("preferito {}: {e}", f.key);
                    retry.insert(k, (Retry { failures: 3 }, Instant::now() + Duration::from_secs(300)));
                }
            }
        }
        if let Ok(mut c) = CONNECTED.lock() {
            *c = held.keys().cloned().collect();
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_remove_and_retry() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("f.json");
        let f = |k: &str| Favorite { server: "10.0.0.1".into(), key: k.into(), name: k.into(), when: When::Always, program: String::new(), hours: None };
        set_in(&p, f("a"), true).unwrap();
        set_in(&p, f("b"), true).unwrap();
        set_in(&p, f("a"), true).unwrap();
        assert_eq!(load_from(&p).len(), 2);
        set_in(&p, f("a"), false).unwrap();
        assert_eq!(load_from(&p), vec![f("b")]);

        let mut r = Retry::default();
        assert_eq!(r.after(Duration::from_secs(1)), Duration::from_secs(5));
        assert_eq!(r.after(Duration::from_secs(1)), Duration::from_secs(10));
        assert_eq!(r.after(Duration::from_secs(1)), Duration::from_secs(300));
        assert_eq!(r.after(Duration::from_secs(600)), Duration::from_secs(10));
        assert_eq!(r.failures, 0);
    }

    #[test]
    fn stream_only_favorites() {
        let pad = Favorite { server: "s".into(), key: "pad".into(), name: String::new(), when: When::Stream, program: String::new(), hours: None };
        let disk = Favorite { server: "s".into(), key: "disk".into(), name: String::new(), when: When::Always, program: String::new(), hours: None };
        let all = vec![pad.clone(), disk.clone()];
        let on = Now { streaming: true, ..Now::default() };
        assert_eq!(wanted(all.clone(), false, &Now::default()), vec![disk.clone()]);
        assert_eq!(wanted(all.clone(), false, &on), all);
        assert!(wanted(all, true, &on).is_empty());
        // File di prima: senza «when» vale «sempre».
        let old: Favorite = serde_json::from_str(r#"{"server":"s","key":"k"}"#).unwrap();
        assert_eq!(old.when, When::Always);
        assert!(!serde_json::to_string(&old).unwrap().contains("when"));
    }

    #[test]
    fn program_and_hours() {
        assert_eq!(program_name(r#""C:\Program Files\LightBurn\LightBurn.exe""#), "lightburn");
        assert_eq!(program_name("/opt/Orca/orca-slicer"), "orca-slicer");
        let base = Favorite { server: "s".into(), key: "laser".into(), name: String::new(), when: When::Program, program: "LightBurn.exe".into(), hours: None };
        let now = Now { programs: ["lightburn".to_string()].into(), ..Now::default() };
        assert_eq!(wanted(vec![base.clone()], false, &now).len(), 1);
        assert!(wanted(vec![base.clone()], false, &Now::default()).is_empty());
        // Lunedì–venerdì 8:30–18:00.
        let h = Hours { from: 510, to: 1080, days: 0b1_1111 };
        assert!(h.contains(0, 510) && h.contains(4, 1079) && !h.contains(0, 1080) && !h.contains(5, 600));
        // Notte di venerdì: continua sabato mattina.
        let n = Hours { from: 1320, to: 360, days: 0b1_0000 };
        assert!(n.contains(4, 1400) && n.contains(5, 100) && !n.contains(4, 100) && !n.contains(5, 1400));
        let f = Favorite { when: When::Hours, hours: Some(h), ..base };
        assert_eq!(wanted(vec![f.clone()], false, &Now { clock: (2, 600), ..Now::default() }).len(), 1);
        assert_eq!(serde_json::from_str::<Favorite>(&serde_json::to_string(&f).unwrap()).unwrap(), f);
        assert_eq!(clock_of("2026-12-23 22:40:01.000"), Some((2, 1360)));
        // Questo stesso programma di prova si trova.
        assert!(!running_programs(true).is_empty());
    }
}
