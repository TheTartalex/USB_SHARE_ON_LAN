//! File di log testuali: comandi, richieste, dispositivi, avvisi, errori e
//! crash, sul server e sui client.
//!
//! Un file per tipo di processo (`servizio.log`, `interfaccia.log`,
//! `agente.log`, `comandi.log`) nella cartella `logs`: quella di sistema
//! per il servizio, quella dell'utente per il resto. Ogni file arriva a
//! 1 MB, poi diventa `.1.log` (fino a `.3.log`): circa 4 MB per tipo. I file
//! più vecchi di 10 giorni si cancellano.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Dimensione di un file prima di passare al successivo.
pub const MAX_FILE: u64 = 1 << 20;
/// File vecchi tenuti oltre a quello in uso (4 in tutto, ~4 MB).
pub const KEEP: usize = 3;
/// Età massima dei file.
pub const MAX_AGE: Duration = Duration::from_secs(10 * 24 * 3600);

static MAX_AGE_SECS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(MAX_AGE.as_secs());

/// Età massima in uso (giorni scelti nelle impostazioni del server).
fn max_age() -> Duration {
    Duration::from_secs(MAX_AGE_SECS.load(std::sync::atomic::Ordering::Relaxed))
}

pub fn set_max_age_days(days: u32) {
    MAX_AGE_SECS.store(u64::from(days.clamp(1, 365)) * 24 * 3600, std::sync::atomic::Ordering::Relaxed);
}

/// Tipo di processo: dà il nome al file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Servizio di sistema (server e aggiornamenti).
    Service,
    /// Finestra di LanUSB.
    Gui,
    /// Agente nella sessione dell'utente (preferiti, API, icone).
    Agent,
    /// Riga di comando e comandi avviati dalla finestra («use», «webcam»…).
    Cli,
}

impl Kind {
    pub fn file_stem(self) -> &'static str {
        match self {
            Kind::Service => "servizio",
            Kind::Gui => "interfaccia",
            Kind::Agent => "agente",
            Kind::Cli => "comandi",
        }
    }

    /// Il servizio scrive nella cartella di sistema, gli altri in quella
    /// dell'utente (così un utente normale può sempre scrivere).
    pub fn dir(self) -> PathBuf {
        match self {
            Kind::Service => crate::config::data_dir().join("logs"),
            _ => crate::gui::user_dir().join("logs"),
        }
    }
}

/// Cartelle con i log di questo PC (sistema e utente).
pub fn dirs() -> Vec<PathBuf> {
    let mut v = vec![Kind::Service.dir(), Kind::Gui.dir()];
    v.dedup();
    v
}

/// File di log con passaggio al successivo per dimensione ed età.
pub struct Rotating {
    state: Mutex<State>,
    tag: String,
}

struct State {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    /// Ultima riga senza ora, quante volte ripetuta e da quando.
    last: String,
    repeats: u32,
    since: Option<std::time::Instant>,
}

/// Righe uguali di fila (un errore che si ripete a ogni controllo) si
/// scrivono una volta sola, con il conto, per non riempire il file.
const REPEAT_WINDOW: Duration = Duration::from_secs(600);

impl Rotating {
    pub fn open(dir: &Path, stem: &str, tag: &str) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(format!("{stem}.log"));
        prune(dir, stem, SystemTime::now());
        let (file, size) = open_append(&path);
        Self { state: Mutex::new(State { path, file, size, last: String::new(), repeats: 0, since: None }), tag: tag.to_string() }
    }

    pub fn path(&self) -> PathBuf {
        self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner).path.clone()
    }

    /// Scrive righe già complete (una sola scrittura: i processi che
    /// condividono il file non si mescolano a metà riga).
    pub fn write_lines(&self, text: &[u8]) {
        let mut s = self.state.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Chiave: la riga senza data e ora (fino alla prima «]»).
        let t = String::from_utf8_lossy(text);
        let key = t.split_once(']').map(|(_, r)| r).unwrap_or(&t).to_string();
        let fresh = s.since.is_some_and(|t0| t0.elapsed() < REPEAT_WINDOW);
        if key == s.last && fresh {
            s.repeats += 1;
            return;
        }
        if s.repeats > 0 {
            let n = s.repeats;
            s.repeats = 0;
            let note = format!("{} [{}]  (riga precedente ripetuta altre {n} volte)\n", local_now(), self.tag);
            s.write_raw(note.as_bytes());
        }
        s.last = key;
        s.since = Some(std::time::Instant::now());
        s.write_raw(text);
    }
}

impl State {
    fn write_raw(&mut self, text: &[u8]) {
        let s = self;
        if s.size >= MAX_FILE {
            s.rotate();
        }
        if s.file.is_none() {
            let (f, n) = open_append(&s.path);
            s.file = f;
            s.size = n;
        }
        if let Some(f) = s.file.as_mut() {
            if f.write_all(text).is_ok() {
                s.size += text.len() as u64;
            }
        }
    }

    fn rotate(&mut self) {
        self.file = None;
        // Un altro processo può averlo già fatto: allora basta riaprire.
        let now = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        if now >= MAX_FILE {
            let dir = self.path.parent().map(Path::to_path_buf).unwrap_or_default();
            let stem = self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = std::fs::remove_file(dir.join(format!("{stem}.{KEEP}.log")));
            for i in (1..KEEP).rev() {
                let _ = std::fs::rename(dir.join(format!("{stem}.{i}.log")), dir.join(format!("{stem}.{}.log", i + 1)));
            }
            let _ = std::fs::rename(&self.path, dir.join(format!("{stem}.1.log")));
            prune(&dir, &stem, SystemTime::now());
        }
        let (f, n) = open_append(&self.path);
        self.file = f;
        self.size = n;
    }
}

fn open_append(p: &Path) -> (Option<File>, u64) {
    match OpenOptions::new().create(true).append(true).open(p) {
        Ok(f) => {
            let n = f.metadata().map(|m| m.len()).unwrap_or(0);
            (Some(f), n)
        }
        Err(_) => (None, 0),
    }
}

/// Toglie i file vecchi (`stem.N.log` oltre KEEP o più vecchi di MAX_AGE).
fn prune(dir: &Path, stem: &str, now: SystemTime) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(&format!("{stem}.")) else { continue };
        let Some(n) = rest.strip_suffix(".log") else { continue };
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > max_age());
        let beyond = n.parse::<usize>().is_ok_and(|i| i > KEEP);
        if (old && n.parse::<usize>().is_ok()) || beyond {
            let _ = std::fs::remove_file(e.path());
        }
    }
    // Il file in uso fermo da troppo tempo.
    let cur = dir.join(format!("{stem}.log"));
    if std::fs::metadata(&cur).and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > max_age()) {
        let _ = std::fs::remove_file(cur);
    }
}

static LOG: OnceLock<Rotating> = OnceLock::new();

/// Il file di questo processo (dopo `init`).
pub fn current() -> Option<&'static Rotating> {
    LOG.get()
}

/// Scrive una riga anche senza tracing (crash, uscita).
pub fn line(level: &str, msg: &str) {
    if let Some(l) = LOG.get() {
        l.write_lines(format!("{} [{}] {level:>5} {msg}\n", local_now(), l.tag).as_bytes());
    }
}

/// Scrittore per tracing: mette insieme la riga e la scrive alla fine.
pub struct LineWriter {
    buf: Vec<u8>,
}

impl Write for LineWriter {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.buf.extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for LineWriter {
    fn drop(&mut self) {
        if let (Some(l), false) = (LOG.get(), self.buf.is_empty()) {
            l.write_lines(&self.buf);
        }
    }
}

#[derive(Clone, Copy)]
pub struct MakeFile;

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for MakeFile {
    type Writer = LineWriter;
    fn make_writer(&'a self) -> LineWriter {
        LineWriter { buf: Vec::with_capacity(256) }
    }
}

/// Ora locale con millisecondi e PID del processo.
struct Stamp;

impl tracing_subscriber::fmt::time::FormatTime for Stamp {
    fn format_time(&self, w: &mut tracing_subscriber::fmt::format::Writer<'_>) -> std::fmt::Result {
        let tag = LOG.get().map(|l| l.tag.as_str()).unwrap_or("");
        write!(w, "{} [{tag}]", local_now())
    }
}

/// Avvia il log: su console come prima e nel file del tipo di processo.
/// Registra anche i crash (panic) con il punto del codice.
pub fn init(kind: Kind, what: &str) {
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    use tracing_subscriber::Layer;
    let tag = format!("{} {what}", std::process::id());
    // Servizio: giorni e dettaglio scelti nella pagina «Server».
    let mut default_filter = "warn,lanusb=info,lanusb_core=info";
    if kind == Kind::Service {
        let st = crate::server_admin::ServerSettings::system();
        set_max_age_days(st.log_days);
        default_filter = st.log_filter();
    }
    let mut file = Rotating::open(&kind.dir(), kind.file_stem(), &tag);
    // Servizio avviato da utente (prove): cartella di sistema non scrivibile.
    if file.state.lock().map(|s| s.file.is_none()).unwrap_or(false) && kind == Kind::Service {
        file = Rotating::open(&Kind::Cli.dir(), Kind::Service.file_stem(), &tag);
    }
    let _ = LOG.set(file);
    let console_filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "lanusb=info,lanusb_core=info".into());
    let file_filter = tracing_subscriber::EnvFilter::try_from_env("LANUSB_LOG").unwrap_or_else(|_| default_filter.into());
    // Colori solo su un terminale vero: l'installer e chi legge da pipe
    // vedrebbero i codici di escape come caratteri strani.
    let colors = std::io::IsTerminal::is_terminal(&std::io::stdout()) && std::env::var_os("NO_COLOR").is_none();
    let console = tracing_subscriber::fmt::layer().with_target(false).with_ansi(colors).with_filter(console_filter);
    let to_file = tracing_subscriber::fmt::layer().with_target(false).with_ansi(false).with_timer(Stamp).with_writer(MakeFile).with_filter(file_filter);
    let _ = tracing_subscriber::registry().with(console).with(to_file).try_init();
    install_panic_hook();
    let args: Vec<String> = std::env::args().skip(1).collect();
    line("INFO", &format!("avvio LanUSB {} · {}", env!("CARGO_PKG_VERSION"), args.join(" ")));
}

/// Un panic in un thread o in un'attività non ferma più il programma
/// (le attività di tokio vengono isolate): qui resta la traccia nel log.
fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let msg = info.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| info.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
        let at = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let bt = std::backtrace::Backtrace::force_capture();
        line("CRASH", &format!("errore interno nel thread «{thread}» ({at}): {msg}\n{bt}"));
        prev(info);
    }));
}

/// Data e ora locali: "2026-12-09 18:45:12.123".
pub fn local_now() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::GetLocalTime;
        // SAFETY: GetLocalTime riempie la struttura passata.
        let t = unsafe {
            let mut t = std::mem::zeroed();
            GetLocalTime(&mut t);
            t
        };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
    }
    #[cfg(unix)]
    {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let secs = now.as_secs() as libc::time_t;
        // SAFETY: localtime_r scrive solo nella struttura passata.
        let tm = unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&secs, &mut tm);
            tm
        };
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec, now.subsec_millis())
    }
    #[cfg(not(any(windows, unix)))]
    {
        lanusb_core::time::now_rfc3339()
    }
}

/// Testo dei log di questo PC (dal più vecchio), per il pacchetto
/// diagnostico. `max` limita i byte per file (si tiene la fine).
pub fn collect(max: usize) -> String {
    let mut out = String::new();
    for dir in dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<(SystemTime, PathBuf)> = rd
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".log"))
            .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH), e.path()))
            .collect();
        files.sort();
        for (_, p) in files {
            let Ok(b) = std::fs::read(&p) else { continue };
            let start = b.len().saturating_sub(max);
            out.push_str(&format!("\n===== {} =====\n", p.display()));
            out.push_str(&String::from_utf8_lossy(&b[start..]));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_and_keeps_four_files() {
        let d = tempfile::tempdir().unwrap();
        let r = Rotating::open(d.path(), "prova", "1 test");
        for i in 0..(16 * 6) {
            let mut line = format!("{i} ").into_bytes();
            line.resize(64 * 1024, b'x');
            r.write_lines(&line);
        }
        let mut names: Vec<String> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["prova.1.log", "prova.2.log", "prova.3.log", "prova.log"]);
        let total: u64 = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().metadata().unwrap().len()).sum();
        assert!(total <= 4 * MAX_FILE + 64 * 1024, "{total}");
    }

    #[test]
    fn repeated_lines_are_collapsed() {
        let d = tempfile::tempdir().unwrap();
        let r = Rotating::open(d.path(), "prova", "1 test");
        for i in 0..5 {
            r.write_lines(format!("2026-12-09 10:00:0{i}.000 [1 test]  WARN uguale\n").as_bytes());
        }
        r.write_lines(b"2026-12-09 10:00:09.000 [1 test]  INFO altro\n");
        let s = std::fs::read_to_string(d.path().join("prova.log")).unwrap();
        assert_eq!(s.matches("uguale").count(), 1, "{s}");
        assert!(s.contains("ripetuta altre 4 volte"), "{s}");
        assert!(s.ends_with("INFO altro\n"));
    }

    #[test]
    fn old_files_are_removed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("prova.2.log"), "vecchio").unwrap();
        std::fs::write(d.path().join("prova.9.log"), "oltre").unwrap();
        std::fs::write(d.path().join("altro.log"), "non mio").unwrap();
        prune(d.path(), "prova", SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        let mut names: Vec<String> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["altro.log"]);
    }

    #[test]
    fn local_time_shape() {
        let t = local_now();
        assert_eq!(t.len(), 23, "{t}");
        assert_eq!(&t[10..11], " ");
    }
}

/// Riga per chi legge l'output come testo ANSI di Windows (l'installer:
/// nsExec la mostra nella finestra con la tabella codici del sistema, che
/// stravolge l'UTF-8 in «giÃ  a posto»). Con `LANUSB_LOG_ANSI` impostata
/// si scrive in Windows-1252, il resto delle volte in UTF-8 come sempre.
pub fn print_line(s: &str) {
    use std::io::Write;
    if std::env::var_os("LANUSB_LOG_ANSI").is_none() {
        println!("{s}");
        return;
    }
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&to_cp1252(s));
    let _ = out.write_all(b"\r\n");
    let _ = out.flush();
}

/// UTF-8 → Windows-1252; i segni che non ci sono diventano simili ASCII.
pub fn to_cp1252(s: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\0'..='\x7f' => v.push(c as u8),
            '\u{a0}'..='\u{ff}' => v.push(c as u32 as u8),
            '✓' | '✔' => v.push(b'+'),
            '✗' | '✘' => v.push(b'x'),
            '→' => v.extend_from_slice(b"->"),
            '…' => v.push(0x85),
            '‘' => v.push(0x91),
            '’' => v.push(0x92),
            '“' => v.push(0x93),
            '”' => v.push(0x94),
            '•' => v.push(0x95),
            '–' => v.push(0x96),
            '—' => v.push(0x97),
            '€' => v.push(0x80),
            '\u{2011}' => v.push(b'-'),
            _ => v.push(b'?'),
        }
    }
    v
}

#[cfg(test)]
mod cp1252_tests {
    #[test]
    fn italiano() {
        assert_eq!(super::to_cp1252("· già a posto ✓ «x»"), b"\xb7 gi\xe0 a posto + \xabx\xbb".to_vec());
        assert_eq!(super::to_cp1252("Wi‑Fi → ok…"), b"Wi-Fi -> ok\x85".to_vec());
    }
}
