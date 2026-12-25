//! **Programmi da guardare dai telefoni** (dalla 0.4.9): su un PC si scelgono
//! dei programmi e i telefoni autorizzati ne vedono la finestra, dal vivo.
//!
//! * Si trasmette **solo la finestra** dei programmi scelti: mai lo schermo,
//!   mai gli altri programmi, nemmeno se ci passano davanti (Windows).
//! * Solo da guardare: dal telefono non esiste una strada per comandarli.
//! * Spento finché non lo si accende, e la cattura gira solo mentre qualcuno
//!   guarda.
//! * Il PC manda le immagini al server nel canale cifrato che ha già; dal
//!   server escono come quelle di una webcam. Titoli delle finestre e
//!   immagini non finiscono nei log né su disco.

use crate::remote::Pixels;
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc};

/// Nome nel canale al posto del dispositivo.
pub const BUSID: &str = "finestre";
/// Lo stesso, dall'agente del server.
pub const BUSID_LOCAL: &str = "finestre:";
/// Prefisso delle sorgenti video che il telefono può guardare.
const KEY: &str = "cast:";

const FPS: u64 = 12;
/// Oltre questa larghezza si riduce: su un telefono non si vedrebbe.
const MAX_W: u32 = 1920;
/// Un'immagine uguale si rimanda ogni tanto, per chi arriva dopo.
const AGAIN: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Nomi dei programmi (senza cartella né «.exe», minuscoli).
    pub programs: Vec<String>,
}

/// Quello che si vede nella finestra di LanUSB.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct State {
    pub connected: bool,
    /// Programmi che qualcuno sta guardando adesso.
    pub watched: Vec<String>,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "snake_case")]
pub enum Msg {
    /// PC → server: programmi scelti che adesso sono aperti.
    Open { programs: Vec<String> },
    /// Server → PC: quali guarda qualcuno.
    Watch { programs: Vec<String> },
    /// PC → server: perché un programma guardato non dà immagini.
    Quiet { program: String, minimized: bool },
    Ping,
}

/// Un'immagine: 1, lunghezza del nome, nome, JPEG.
fn pack(program: &str, jpeg: &[u8]) -> Vec<u8> {
    let n = &program.as_bytes()[..program.len().min(255)];
    let mut v = Vec::with_capacity(2 + n.len() + jpeg.len());
    v.extend_from_slice(&[1, n.len() as u8]);
    v.extend_from_slice(n);
    v.extend_from_slice(jpeg);
    v
}

fn unpack(b: &Bytes) -> Option<(&str, Bytes)> {
    let n = *b.get(1)? as usize;
    (b[0] == 1 && b.len() > 2 + n).then_some(())?;
    Some((std::str::from_utf8(&b[2..2 + n]).ok()?, b.slice(2 + n..)))
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

// ------------------------------------------------------------ impostazioni

fn file() -> PathBuf {
    crate::gui::user_dir().join("trasmetti.json")
}

fn state_file() -> PathBuf {
    crate::gui::user_dir().join("trasmetti-stato.json")
}

pub fn load() -> Settings {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(mut s: Settings) -> Result<(), String> {
    let names: BTreeSet<String> = s.programs.iter().map(|p| crate::favorites::program_name(p)).filter(|p| !p.is_empty() && p.len() <= 120).collect();
    s.programs = names.into_iter().take(20).collect();
    if let Some(d) = file().parent() {
        let _ = std::fs::create_dir_all(d);
    }
    lanusb_core::fsutil::write_atomic(&file(), &serde_json::to_vec_pretty(&s).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn state() -> State {
    std::fs::read(state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_state(s: &State) {
    if *s != state() {
        let _ = std::fs::write(state_file(), serde_json::to_vec(s).unwrap_or_default());
    }
}

// ------------------------------------------------------------ cattura

/// Cosa si vede di un programma in questo momento.
pub enum Shot {
    Pixels(Pixels),
    Jpeg(Bytes),
    /// Niente di nuovo.
    Same,
    Minimized,
    Closed,
}

/// Perché su questo PC non si può, se non si può.
pub fn unsupported() -> Option<String> {
    if cfg!(target_os = "macos") {
        return Some(lanusb_core::tr!("Su Mac non è ancora disponibile.", "Not available on Mac yet.").into());
    }
    if cfg!(target_os = "linux") && std::env::var_os("DISPLAY").is_none() {
        return Some(lanusb_core::tr!("Su Linux serve una sessione grafica X11.", "On Linux an X11 graphical session is needed.").into());
    }
    None
}

/// Programmi con una finestra sullo schermo, da scegliere.
pub fn open_programs() -> BTreeSet<String> {
    #[cfg(windows)]
    let pids: std::collections::HashSet<u32> = crate::remote::win::window_pids().into_iter().collect();
    #[cfg(not(windows))]
    let pids = x11_pids();
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
    s.processes().iter().filter(|(p, _)| pids.contains(&p.as_u32())).map(|(_, p)| name_of(p)).filter(|n| !n.is_empty() && !n.starts_with("lanusb") && !HIDE.contains(&n.as_str())).collect()
}

/// Finestre del sistema che nessuno vorrebbe trasmettere.
const HIDE: &[&str] = &["textinputhost", "applicationframehost", "shellexperiencehost", "searchhost", "startmenuexperiencehost", "systemsettings", "lockapp"];

fn name_of(p: &sysinfo::Process) -> String {
    let n = p.exe().and_then(|e| e.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.name().to_string_lossy().into_owned());
    crate::favorites::program_name(&n)
}

#[cfg(windows)]
fn pids_of(program: &str) -> Vec<u32> {
    let mut s = sysinfo::System::new();
    s.refresh_processes_specifics(sysinfo::ProcessesToUpdate::All, true, sysinfo::ProcessRefreshKind::nothing().with_exe(sysinfo::UpdateKind::OnlyIfNotSet));
    s.processes().iter().filter(|(_, p)| name_of(p) == program).map(|(p, _)| p.as_u32()).collect()
}

#[cfg(not(windows))]
fn x11_pids() -> std::collections::HashSet<u32> {
    let run = |a: &[&str]| std::process::Command::new("xdotool").args(a).stderr(std::process::Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    run(&["search", "--onlyvisible", "--name", ".", "getwindowpid", "%@"]).split_whitespace().filter_map(|x| x.parse().ok()).collect()
}

/// Riduce alla larghezza massima facendo la media dei punti.
fn shrink(p: Pixels) -> Pixels {
    if p.w <= MAX_W || p.bgra.len() < (p.w * p.h * 4) as usize {
        return p;
    }
    let (w, h) = (MAX_W, (u64::from(p.h) * u64::from(MAX_W) / u64::from(p.w)).max(1) as u32);
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    let span = |i: u32, n: u32, of: u32| (u64::from(i) * u64::from(of) / u64::from(n)) as usize..((u64::from(i + 1) * u64::from(of)).div_ceil(u64::from(n)) as usize).min(of as usize);
    for y in 0..h {
        let rows = span(y, h, p.h);
        for x in 0..w {
            let (mut sum, mut n) = ([0u32; 3], 0u32);
            for r in rows.clone() {
                for c in span(x, w, p.w) {
                    let i = (r * p.w as usize + c) * 4;
                    for (s, v) in sum.iter_mut().zip(&p.bgra[i..i + 3]) {
                        *s += u32::from(*v);
                    }
                    n += 1;
                }
            }
            let n = n.max(1);
            out.extend_from_slice(&[(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255]);
        }
    }
    Pixels { w, h, bgra: out }
}

/// Un filo per programma guardato, finché `stop` non scatta.
fn shoot(program: &str, stop: &AtomicBool, out: &mpsc::Sender<Vec<u8>>) {
    #[cfg(windows)]
    let mut eye = {
        let (mut pids, mut at) = (pids_of(program), Instant::now());
        let mut main = 0isize;
        let name = program.to_string();
        move || {
            if at.elapsed() > Duration::from_secs(2) {
                (pids, at) = (pids_of(&name), Instant::now());
            }
            Ok::<_, String>(crate::remote::win::look(&pids, &mut main))
        }
    };
    #[cfg(not(windows))]
    let mut eye = {
        use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
        let app: Result<RemoteAppConfig, _> = serde_json::from_value(serde_json::json!({ "name": program, "exe": program }));
        let mut s = app.map_err(|e| e.to_string()).and_then(|a| crate::remote::surface_for(&a, None, FPS as u32));
        let mut at = None::<Instant>;
        let mut there = false;
        move || {
            let s = s.as_mut().map_err(|e| e.clone())?;
            if at.is_none_or(|t| t.elapsed() > Duration::from_millis(700)) {
                there = s.locate()?.is_some();
                at = Some(Instant::now());
            }
            if !there {
                return Ok::<_, String>(Shot::Closed);
            }
            Ok(s.grab()?.map_or(Shot::Same, Shot::Jpeg))
        }
    };
    // Un'immagine uguale all'ultima non riparte subito.
    let (mut last, mut at) = (0u64, Instant::now());
    let mut fresh = |b: &[u8]| {
        use std::hash::Hasher;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        h.write(b);
        let h = h.finish();
        let new = h != last || at.elapsed() >= AGAIN;
        if new {
            (last, at) = (h, Instant::now());
        }
        new
    };
    let mut quiet = None::<bool>;
    let mut say = |q: Option<bool>| {
        if let (Some(minimized), true) = (q, quiet != q) {
            let _ = out.blocking_send(serde_json::to_vec(&Msg::Quiet { program: program.into(), minimized }).unwrap_or_default());
        }
        quiet = q;
    };
    while !stop.load(Ordering::Relaxed) {
        let t = Instant::now();
        let jpeg = match eye() {
            Ok(Shot::Pixels(p)) => {
                say(None);
                fresh(&p.bgra).then(|| shrink(p)).and_then(|p| crate::remote::jpeg(&p.bgra, p.w, p.h, 72)).map(Bytes::from)
            }
            Ok(Shot::Jpeg(j)) => {
                say(None);
                fresh(&j).then_some(j)
            }
            Ok(Shot::Same) => None,
            Ok(Shot::Minimized) => {
                say(Some(true));
                None
            }
            Ok(Shot::Closed) => {
                say(Some(false));
                None
            }
            Err(e) => {
                tracing::debug!("finestra di {program}: {e}");
                std::thread::sleep(Duration::from_secs(1));
                None
            }
        };
        if let Some(j) = jpeg.filter(|j| j.len() < 7 << 20) {
            // Aspetta che la rete ritiri quella di prima: niente ritardo accumulato.
            if out.blocking_send(pack(program, &j)).is_err() {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(1000 / FPS).saturating_sub(t.elapsed()).max(Duration::from_millis(5)));
    }
}

// ------------------------------------------------------------ agente

/// Agente: segue le impostazioni finché il processo vive.
pub async fn run() {
    let mut active: Option<(Settings, Vec<String>, tokio::task::JoinHandle<()>)> = None;
    loop {
        let st = load();
        let mut servers: Vec<String> = crate::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
        servers.push(String::new());
        if !active.as_ref().is_some_and(|(s, v, t)| *s == st && *v == servers && !t.is_finished()) {
            if let Some((_, _, t)) = active.take() {
                t.abort();
                let _ = t.await;
            }
            write_state(&State::default());
            if st.on && !st.programs.is_empty() && unsupported().is_none() {
                active = Some((st.clone(), servers.clone(), tokio::spawn(session(st, servers))));
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

type Seen = Arc<Mutex<HashMap<String, (bool, BTreeSet<String>)>>>;

async fn session(st: Settings, servers: Vec<String>) {
    let mut set = tokio::task::JoinSet::new();
    let seen: Seen = Arc::default();
    for id in servers {
        let (st, seen) = (st.clone(), seen.clone());
        set.spawn(async move {
            loop {
                if let Err(e) = link(&id, &st, &seen).await {
                    tracing::debug!("programmi ai telefoni: {e}");
                }
                note(&seen, &id, None);
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
    while set.join_next().await.is_some() {}
}

fn note(seen: &Seen, id: &str, now: Option<BTreeSet<String>>) {
    let mut g = lock(seen);
    g.insert(id.into(), (now.is_some(), now.unwrap_or_default()));
    let watched: BTreeSet<String> = g.values().flat_map(|x| x.1.iter().cloned()).collect();
    write_state(&State { connected: g.values().any(|x| x.0), watched: watched.into_iter().collect(), error: String::new() });
}

/// Ferma le catture comunque finisca il collegamento.
#[derive(Default)]
struct Eyes(BTreeMap<String, Arc<AtomicBool>>);

impl Eyes {
    fn follow(&mut self, want: &BTreeSet<String>, out: &mpsc::Sender<Vec<u8>>) {
        self.0.retain(|p, stop| {
            let keep = want.contains(p);
            stop.fetch_or(!keep, Ordering::Relaxed);
            keep
        });
        for p in want {
            if !self.0.contains_key(p) {
                let stop = Arc::new(AtomicBool::new(false));
                let (p2, s2, out) = (p.clone(), stop.clone(), out.clone());
                if std::thread::Builder::new().name("finestra".into()).spawn(move || shoot(&p2, &s2, &out)).is_ok() {
                    self.0.insert(p.clone(), stop);
                }
            }
        }
    }
}

impl Drop for Eyes {
    fn drop(&mut self) {
        self.0.values().for_each(|s| s.store(true, Ordering::Relaxed));
    }
}

async fn link(id: &str, st: &Settings, seen: &Seen) -> anyhow::Result<()> {
    let ch = if id.is_empty() {
        let api = crate::client::ApiClient::new("127.0.0.1")?;
        anyhow::ensure!(api.has("cast").await, lanusb_core::tr!("nessun server qui", "no server here"));
        crate::tunnel::connect_service(None, &api.clip_addr().await?, BUSID).await?
    } else {
        let api = crate::net::Connector::system().connect(Some(id)).await?;
        anyhow::ensure!(api.has("cast").await, lanusb_core::tr!("server senza questa funzione", "the server does not have this function"));
        let peer = api.tunnel_peer().ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("server non abbinato", "server not paired")))?;
        crate::tunnel::connect_service(Some(&peer), &api.clip_addr().await?, BUSID).await?
    };
    let (mut rx, mut tx) = ch.messages();
    let (out, mut queue) = mpsc::channel::<Vec<u8>>(1);
    note(seen, id, Some(BTreeSet::new()));
    let chosen: BTreeSet<String> = st.programs.iter().cloned().collect();
    let feed = out.clone();
    // Quali dei programmi scelti sono aperti: solo quelli si offrono.
    let tell = async {
        let mut before = None;
        loop {
            let c = chosen.clone();
            let open: Vec<String> = tokio::task::spawn_blocking(move || open_programs().intersection(&c).cloned().collect()).await?;
            let m = if before.as_ref() == Some(&open) { Msg::Ping } else { Msg::Open { programs: open.clone() } };
            before = Some(open);
            feed.send(serde_json::to_vec(&m).unwrap_or_default()).await?;
            tokio::time::sleep(Duration::from_secs(4)).await;
        }
    };
    let write = async {
        while let Some(b) = queue.recv().await {
            tokio::time::timeout(Duration::from_secs(20), tx.send(&b)).await??;
        }
        anyhow::Ok(())
    };
    let read = async {
        let mut eyes = Eyes::default();
        loop {
            let Some(b) = tokio::time::timeout(Duration::from_secs(20), rx.recv()).await?? else { return anyhow::Ok(()) };
            if let Ok(Msg::Watch { programs }) = serde_json::from_slice(&b) {
                // Solo quelli scelti qui, qualunque cosa chieda il server.
                let want: BTreeSet<String> = programs.into_iter().filter(|p| chosen.contains(p)).collect();
                eyes.follow(&want, &out);
                note(seen, id, Some(want));
            }
        }
    };
    tokio::select! { r = write => r, r = read => r, r = tell => r }
}

// ------------------------------------------------------------ server

struct Peer {
    conn: u64,
    id: String,
    name: String,
    open: Vec<String>,
    feeds: HashMap<String, Arc<broadcast::Sender<Bytes>>>,
    quiet: HashMap<String, bool>,
    stop: tokio_util::sync::CancellationToken,
}

/// Lo smistamento sul server: chi offre cosa, e chi guarda.
#[derive(Default)]
pub struct Hub {
    peers: Mutex<Vec<Peer>>,
    next: AtomicU64,
}

pub fn is_key(key: &str) -> bool {
    key.starts_with(KEY)
}

fn key_of(pc: &str, program: &str) -> String {
    format!("{KEY}{pc}:{program}")
}

impl Hub {
    pub fn kick(&self, id: &str) {
        lock(&self.peers).iter().filter(|p| p.id == id && !id.is_empty()).for_each(|p| p.stop.cancel());
    }

    /// Programmi da guardare, per la pagina del telefono.
    pub fn sources(&self) -> Vec<serde_json::Value> {
        let mut seen = BTreeSet::new();
        let mut v = Vec::new();
        for p in lock(&self.peers).iter() {
            for n in &p.open {
                let key = key_of(&p.name, n);
                if seen.insert(key.clone()) {
                    v.push(serde_json::json!({ "key": key, "name": n, "pc": p.name, "min": p.quiet.get(n) == Some(&true) }));
                }
            }
        }
        v
    }

    /// Il flusso di un programma (comincia quando qualcuno lo segue).
    pub fn feed(&self, key: &str) -> Result<crate::video::Feed, String> {
        let mut g = lock(&self.peers);
        let hit = g.iter_mut().find_map(|p| p.open.iter().find(|n| key_of(&p.name, n) == key).cloned().map(|n| (p, n)));
        let Some((p, n)) = hit else {
            return Err(lanusb_core::tr!("il programma non è aperto, o quel PC non lo mostra più", "the program is not open, or that PC no longer shows it").into());
        };
        if p.quiet.get(&n) == Some(&true) {
            return Err(lanusb_core::tr!(format!("{n} è ridotto a icona su {}: quando torna sullo schermo lo rivedi", p.name), format!("{n} is minimized on {}: you will see it when it is back on the screen", p.name)));
        }
        let tx = p.feeds.entry(n).or_insert_with(|| Arc::new(broadcast::channel(4).0));
        Ok(crate::video::Feed(Arc::downgrade(tx)))
    }

    fn watched(&self, conn: u64) -> Vec<String> {
        let mut g = lock(&self.peers);
        let Some(p) = g.iter_mut().find(|p| p.conn == conn) else { return Vec::new() };
        let mut v: Vec<String> = p.feeds.iter().filter(|(_, t)| t.receiver_count() > 0).map(|(n, _)| n.clone()).collect();
        v.sort();
        v
    }

    /// Segue un PC finché resta collegato.
    pub async fn serve(self: &Arc<Self>, ch: crate::tunnel::Channel, id: String, name: String) -> anyhow::Result<()> {
        let (mut rx, mut tx) = ch.messages();
        let conn = self.next.fetch_add(1, Ordering::Relaxed);
        let stop = tokio_util::sync::CancellationToken::new();
        struct Bye(Arc<Hub>, u64);
        impl Drop for Bye {
            fn drop(&mut self) {
                lock(&self.0.peers).retain(|p| p.conn != self.1);
            }
        }
        let _bye = Bye(self.clone(), conn);
        lock(&self.peers).push(Peer { conn, id, name, open: vec![], feeds: HashMap::new(), quiet: HashMap::new(), stop: stop.clone() });
        let write = async {
            let (mut before, mut at) = (Vec::new(), Instant::now());
            loop {
                let now = self.watched(conn);
                let m = if now != before {
                    before = now.clone();
                    // Una cattura nuova riparte senza sapere di prima.
                    if let Some(p) = lock(&self.peers).iter_mut().find(|p| p.conn == conn) {
                        p.quiet.retain(|n, _| now.contains(n));
                    }
                    Some(Msg::Watch { programs: now })
                } else {
                    (at.elapsed() > Duration::from_secs(6)).then_some(Msg::Ping)
                };
                if let Some(m) = m {
                    at = Instant::now();
                    tokio::time::timeout(Duration::from_secs(10), tx.send(&serde_json::to_vec(&m).unwrap_or_default())).await??;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
        };
        let read = async {
            loop {
                let Some(b) = tokio::time::timeout(Duration::from_secs(25), rx.recv()).await?? else { return anyhow::Ok(()) };
                if b.first() == Some(&1) {
                    if let Some((n, jpeg)) = unpack(&b).filter(|(_, j)| j.starts_with(&[0xff, 0xd8])) {
                        if let Some(p) = lock(&self.peers).iter_mut().find(|p| p.conn == conn) {
                            p.quiet.remove(n);
                            if let Some(t) = p.feeds.get(n) {
                                let _ = t.send(jpeg);
                            }
                        }
                    }
                    continue;
                }
                let mut g = lock(&self.peers);
                let Some(p) = g.iter_mut().find(|p| p.conn == conn) else { return Ok(()) };
                match serde_json::from_slice(&b) {
                    Ok(Msg::Open { programs }) => {
                        p.open = programs.into_iter().filter(|n| !n.is_empty() && n.len() <= 120).take(20).collect();
                        let open = p.open.clone();
                        // Chiuso: chi lo guardava vede finire il flusso.
                        p.feeds.retain(|n, _| open.contains(n));
                        p.quiet.retain(|n, _| open.contains(n));
                    }
                    Ok(Msg::Quiet { program, minimized }) if p.open.contains(&program) => {
                        p.quiet.insert(program, minimized);
                    }
                    _ => {}
                }
            }
        };
        tokio::select! {
            r = write => r,
            r = read => r,
            _ = stop.cancelled() => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_carry_the_program() {
        let b = Bytes::from(pack("photoshop", &[0xff, 0xd8, 9]));
        let (n, j) = unpack(&b).unwrap();
        assert_eq!((n, &j[..]), ("photoshop", &[0xff, 0xd8, 9][..]));
        assert!(unpack(&Bytes::from_static(&[1, 200, 1])).is_none());
        assert!(unpack(&Bytes::from_static(&[1])).is_none());
    }

    /// Con un programma vero (anche sotto Wine): si vede anche coperto, non lo
    /// si riporta mai sullo schermo e si dice quando è ridotto a icona.
    #[cfg(windows)]
    #[test]
    #[ignore = "apre il Blocco note"]
    fn a_real_window_is_seen_and_left_alone() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, ShowWindow, SW_MINIMIZE};
        let mut app = std::process::Command::new("notepad.exe").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(4));
        assert!(open_programs().contains("notepad"), "{:?}", open_programs());
        let pids = pids_of("notepad");
        let mut main = 0isize;
        match crate::remote::win::look(&pids, &mut main) {
            Shot::Pixels(p) => {
                println!("{}x{}", p.w, p.h);
                assert!(p.w > 100 && p.h > 100 && p.bgra.chunks(4).any(|c| c[0] > 200), "immagine vuota");
                std::fs::write("notepad.jpg", crate::remote::jpeg(&p.bgra, p.w, p.h, 80).unwrap()).unwrap();
            }
            _ => panic!("nessuna immagine"),
        }
        // Coperto da un altro: quell'altro non si vede mai.
        let w = main;
        let mut over = std::process::Command::new("winecfg.exe").spawn().unwrap();
        std::thread::sleep(Duration::from_secs(3));
        if let Shot::Pixels(p) = crate::remote::win::look(&pids, &mut main) {
            std::fs::write("coperto.jpg", crate::remote::jpeg(&p.bgra, p.w, p.h, 80).unwrap()).unwrap();
        }
        let _ = over.kill();
        // SAFETY: finestra del programma appena aperto.
        unsafe { ShowWindow(w as _, SW_MINIMIZE) };
        std::thread::sleep(Duration::from_millis(800));
        assert!(matches!(crate::remote::win::look(&pids, &mut main), Shot::Minimized));
        assert!(unsafe { IsIconic(w as _) } != 0, "non va riportato sullo schermo");
        let _ = app.kill();
        std::thread::sleep(Duration::from_millis(800));
        assert!(matches!(crate::remote::win::look(&pids_of("notepad"), &mut main), Shot::Closed));
    }

    #[test]
    fn wide_windows_get_smaller() {
        let (w, h) = (3840u32, 1080u32);
        let mut px = vec![255u8; (w * h * 4) as usize];
        // Metà sinistra nera.
        for y in 0..h {
            for x in 0..w / 2 {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 3].fill(0);
            }
        }
        let s = shrink(Pixels { w, h, bgra: px });
        assert_eq!((s.w, s.h, s.bgra.len()), (1920, 540, 1920 * 540 * 4));
        assert_eq!((s.bgra[0], s.bgra[(1919 * 4) as usize]), (0, 255));
        let small = shrink(Pixels { w: 10, h: 10, bgra: vec![1; 400] });
        assert_eq!((small.w, small.h), (10, 10));
    }
}
