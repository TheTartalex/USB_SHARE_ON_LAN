//! **Un mouse e una tastiera per più PC** (dalla 0.4.4): il puntatore esce
//! dal bordo dello schermo e continua sul PC accanto, con la tastiera
//! dietro. Come fanno Synergy, ShareMouse e Mouse Without Borders, ma nel
//! canale cifrato che LanUSB ha già tra i PC abbinati.
//!
//! * Spento finché non lo si accende. Un PC si lascia comandare solo dai
//!   nomi scelti lì: lo controllano sia il server sia il PC stesso.
//! * **Ctrl+Alt+Home** riporta sempre mouse e tastiera su questo PC.
//! * Se la rete cade si torna subito qui, e di là i tasti si rilasciano.
//! * Quello che si scrive non finisce mai nei log né su disco.

pub mod hub;
pub mod keys;

#[cfg_attr(target_os = "linux", path = "os_x11.rs")]
#[cfg_attr(windows, path = "os_windows.rs")]
#[cfg_attr(not(any(target_os = "linux", windows)), path = "os_none.rs")]
mod os;

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Nome nel canale al posto del dispositivo.
pub const BUSID: &str = "mouse";
/// Lo stesso, dall'agente del server.
pub const BUSID_LOCAL: &str = "mouse:";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left,
    Right,
    Up,
    Down,
}

impl Side {
    pub const ALL: [Side; 4] = [Side::Left, Side::Right, Side::Up, Side::Down];
    pub fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
            Side::Up => Side::Down,
            Side::Down => Side::Up,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    /// Chi sta accanto a questo PC.
    pub sides: HashMap<Side, String>,
    /// Chi può comandare questo PC.
    pub allow: Vec<String>,
}

/// Quello che si vede nella finestra.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct State {
    pub connected: bool,
    /// PC accesi che si lasciano comandare da questo.
    pub ready: Vec<String>,
    /// Adesso mouse e tastiera sono lì.
    pub driving: String,
    /// Adesso questo PC lo comanda lui.
    pub driven_by: String,
    pub error: String,
}

/// Quello che passa da un PC all'altro.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Ev {
    /// Entra dal lato `side` di chi comanda, a quest'altezza (0–1).
    Enter { side: Side, at: f32 },
    /// Un telefono prende il comando: il puntatore resta dov'è.
    Take,
    /// Testo da scrivere com'è, qualunque sia la tastiera.
    Text { s: String },
    Move { x: i32, y: i32 },
    /// 1 sinistro, 2 centrale, 3 destro, 8 indietro, 9 avanti.
    Button { b: u8, down: bool },
    /// In 120esimi di scatto; `y` positivo = verso l'alto.
    Wheel { x: i32, y: i32 },
    /// Codice del tasto fisico (vedi [`keys`]), non la lettera: vale la
    /// disposizione di tastiera del PC comandato.
    Key { k: u16, down: bool },
    /// Il puntatore è tornato indietro a quest'altezza.
    Leave { at: f32 },
    /// Chi comanda ha smesso, o non c'è più.
    Quit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "m", rename_all = "snake_case")]
pub enum Msg {
    /// PC → server: da chi mi lascio comandare.
    Hello { allow: Vec<String> },
    /// Server → PC: chi si lascia comandare da me, adesso.
    Ready { names: Vec<String> },
    To { to: String, e: Ev },
    From { from: String, e: Ev },
    Ping,
}

pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Dal sistema: cosa fa l'utente con mouse e tastiera di questo PC.
#[derive(Debug, Clone, PartialEq)]
pub enum Seen {
    /// Il puntatore spinge contro un bordo con un vicino.
    Edge { side: Side, at: f32 },
    /// Solo mentre si comanda un altro PC.
    Input(Ev),
    /// Il puntatore di chi ci comanda è tornato dalla parte da cui era venuto.
    Left { at: f32 },
    /// Ctrl+Alt+Home.
    Home,
    /// Mouse e tastiera non si possono seguire: motivo.
    Broken(String),
}

/// Al sistema.
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// Bordi con un vicino pronto.
    Edges(Vec<Side>),
    /// Da adesso mouse e tastiera vanno all'altro PC, non ai programmi qui.
    Grab,
    /// Tornano qui; il puntatore ricompare su quel bordo.
    Free(Option<(Side, f32)>),
    /// Comandato da un altro: esegue.
    Play(Ev),
    Stop,
}

/// Rettangolo dello schermo intero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    /// Punto sul bordo `side` all'altezza `at`, un poco dentro.
    pub fn on(&self, side: Side, at: f32) -> (i32, i32) {
        const IN: i32 = 2;
        let at = if at.is_finite() { at.clamp(0.0, 1.0) } else { 0.5 };
        let along = |from: i32, len: i32| from + ((len - 1) as f32 * at) as i32;
        match side {
            Side::Left => (self.x + IN, along(self.y, self.h)),
            Side::Right => (self.x + self.w - 1 - IN, along(self.y, self.h)),
            Side::Up => (along(self.x, self.w), self.y + IN),
            Side::Down => (along(self.x, self.w), self.y + self.h - 1 - IN),
        }
    }

    /// Quanto in là lungo il bordo sta un punto.
    pub fn along(&self, side: Side, x: i32, y: i32) -> f32 {
        let f = match side {
            Side::Left | Side::Right => (y - self.y) as f32 / (self.h - 1).max(1) as f32,
            Side::Up | Side::Down => (x - self.x) as f32 / (self.w - 1).max(1) as f32,
        };
        f.clamp(0.0, 1.0)
    }

    pub fn clamp(&self, x: i32, y: i32) -> (i32, i32) {
        (x.clamp(self.x, self.x + self.w - 1), y.clamp(self.y, self.y + self.h - 1))
    }

    /// Il punto è sul bordo e il movimento spinge fuori.
    fn pushing(&self, side: Side, x: i32, y: i32, dx: i32, dy: i32) -> i32 {
        let (there, push) = match side {
            Side::Left => (x <= self.x, -dx),
            Side::Right => (x >= self.x + self.w - 1, dx),
            Side::Up => (y <= self.y, -dy),
            Side::Down => (y >= self.y + self.h - 1, dy),
        };
        if there { push } else { 0 }
    }
}

/// Decide quando il puntatore vuole davvero uscire: si passa spingendo un
/// poco, non sfiorando il bordo mentre si chiude una finestra.
#[derive(Debug, Default)]
pub struct Push {
    side: Option<Side>,
    sum: i32,
    last: Option<Instant>,
}

/// Pixel da spingere oltre il bordo.
const PUSH: i32 = 24;

impl Push {
    pub fn step(&mut self, area: &Area, sides: &[Side], x: i32, y: i32, dx: i32, dy: i32) -> Option<Side> {
        let now = Instant::now();
        if self.last.is_some_and(|t| now - t > Duration::from_millis(400)) {
            self.sum = 0;
        }
        let hit = sides.iter().map(|s| (*s, area.pushing(*s, x, y, dx, dy))).filter(|(_, p)| *p > 0).max_by_key(|(_, p)| *p);
        let Some((side, p)) = hit else {
            // Via dal bordo, o solo di striscio lungo il bordo.
            if !sides.iter().any(|s| area.pushing(*s, x, y, if matches!(s, Side::Left) { -1 } else { 1 }, if matches!(s, Side::Up) { -1 } else { 1 }) > 0) {
                *self = Self::default();
            }
            return None;
        };
        if self.side != Some(side) {
            (self.side, self.sum) = (Some(side), 0);
        }
        self.sum += p;
        self.last = Some(now);
        (self.sum >= PUSH).then(|| {
            *self = Self::default();
            side
        })
    }
}

// ------------------------------------------------------------ impostazioni

fn file() -> PathBuf {
    crate::gui::user_dir().join("mouse.json")
}

fn state_file() -> PathBuf {
    crate::gui::user_dir().join("mouse-stato.json")
}

pub fn load() -> Settings {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(mut s: Settings) -> Result<(), String> {
    s.sides.retain(|_, n| !n.trim().is_empty());
    s.allow.retain(|n| !n.trim().is_empty());
    s.allow.truncate(100);
    let mut seen = HashSet::new();
    if !s.sides.values().all(|n| seen.insert(n.to_lowercase())) {
        return Err(lanusb_core::tr!("lo stesso PC non può stare da due parti", "the same PC cannot be on two sides").into());
    }
    if let Some(d) = file().parent() {
        let _ = std::fs::create_dir_all(d);
    }
    lanusb_core::fsutil::write_atomic(&file(), &serde_json::to_vec_pretty(&s).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn state() -> State {
    std::fs::read(state_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Perché su questo PC non si può, se non si può.
pub fn unsupported() -> Option<String> {
    os::unsupported()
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
            if st.on {
                active = Some((st.clone(), servers.clone(), tokio::spawn(session(st, servers))));
            } else if state() != State::default() {
                write_state(&State::default());
            }
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn write_state(s: &State) {
    let _ = std::fs::write(state_file(), serde_json::to_vec(s).unwrap_or_default());
}

/// Ferma il filo del sistema comunque finisca la sessione.
struct Os(std::sync::mpsc::Sender<Do>);

impl Os {
    fn tell(&self, d: Do) {
        let _ = self.0.send(d);
        os::wake();
    }
}

impl Drop for Os {
    fn drop(&mut self) {
        self.tell(Do::Stop);
    }
}

type Links = Arc<Mutex<HashMap<String, (mpsc::Sender<Msg>, Vec<String>)>>>;

async fn session(st: Settings, servers: Vec<String>) {
    let (os_tx, os_rx) = std::sync::mpsc::channel();
    let (seen_tx, seen) = mpsc::unbounded_channel();
    let os = Os(os_tx);
    let spawned = std::thread::Builder::new().name("mouse".into()).spawn(move || {
        let out = seen_tx.clone();
        if let Err(e) = os::run(os_rx, move |s| out.send(s).is_ok()) {
            let _ = seen_tx.send(Seen::Broken(e));
        }
    });
    if let Err(e) = spawned {
        write_state(&State { error: e.to_string(), ..Default::default() });
        return;
    }
    let links: Links = Arc::default();
    let (in_tx, inbox) = mpsc::channel(256);
    let mut set = tokio::task::JoinSet::new();
    for id in servers {
        let (links, tx, allow) = (links.clone(), in_tx.clone(), st.allow.clone());
        set.spawn(async move {
            loop {
                if let Err(e) = link(&id, &allow, &links, &tx).await {
                    tracing::debug!("mouse condiviso: {e}");
                }
                lock(&links).remove(&id);
                let _ = tx.send(None).await;
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
    drive(&st, &os, seen, inbox, &links, write_state).await;
    // Senza più nessuno che esegue, questo PC non deve risultare pronto.
    set.shutdown().await;
    // Il motivo resta scritto; si riprova tra un po' (sessione grafica non
    // ancora pronta, schermo bloccato).
    tokio::time::sleep(Duration::from_secs(20)).await;
}

/// Il canale con un server. Nella posta, `None`: è cambiato chi c'è.
async fn link(id: &str, allow: &[String], links: &Links, inbox: &mpsc::Sender<Option<(String, Ev)>>) -> anyhow::Result<()> {
    let ch = if id.is_empty() {
        crate::tunnel::connect_service(None, &crate::client::ApiClient::new("127.0.0.1")?.clip_addr().await?, BUSID).await?
    } else {
        let api = crate::net::Connector::system().connect(Some(id)).await?;
        anyhow::ensure!(api.has("desk").await, "server senza mouse condiviso");
        let peer = api.tunnel_peer().ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("server non abbinato", "server not paired")))?;
        crate::tunnel::connect_service(Some(&peer), &api.clip_addr().await?, BUSID).await?
    };
    let (mut rx, mut tx) = ch.messages();
    let (out, mut queue) = mpsc::channel::<Msg>(256);
    let enc = |m: &Msg| serde_json::to_vec(m).unwrap_or_default();
    tx.send(&enc(&Msg::Hello { allow: allow.to_vec() })).await?;
    lock(links).insert(id.into(), (out, Vec::new()));
    let write = async {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), queue.recv()).await {
                Ok(Some(m)) => tx.send(&enc(&m)).await?,
                Ok(None) => return anyhow::Ok(()),
                Err(_) => tx.send(&enc(&Msg::Ping)).await?,
            }
        }
    };
    let read = async {
        loop {
            // Il server risponde a ogni segno: 12 secondi di silenzio = caduto.
            let Some(b) = tokio::time::timeout(Duration::from_secs(12), rx.recv()).await?? else { return anyhow::Ok(()) };
            match serde_json::from_slice(&b) {
                Ok(Msg::Ready { names }) => {
                    if let Some(l) = lock(links).get_mut(id) {
                        l.1 = names;
                    }
                    let _ = inbox.send(None).await;
                }
                Ok(Msg::From { from, e }) => {
                    let _ = inbox.send(Some((from, e))).await;
                }
                _ => {}
            }
        }
    };
    tokio::select! { r = write => r, r = read => r }
}

fn ready(links: &Links) -> Vec<String> {
    let mut v: Vec<String> = lock(links).values().flat_map(|l| l.1.iter().cloned()).collect();
    v.sort();
    v.dedup();
    v
}

fn send(links: &Links, to: &str, e: Ev) -> bool {
    let q = lock(links).values().find(|l| l.1.iter().any(|n| same(n, to))).map(|l| l.0.clone());
    q.is_some_and(|q| q.try_send(Msg::To { to: to.into(), e }).is_ok())
}

/// A chi comanda si risponde anche se non è tra quelli che comando io.
fn reply(links: &Links, to: &str, e: &Ev) {
    for q in lock(links).values().map(|l| l.0.clone()).collect::<Vec<_>>() {
        let _ = q.try_send(Msg::To { to: to.into(), e: e.clone() });
    }
}

/// Il cuore: chi comanda chi, in questo momento.
async fn drive(st: &Settings, os: &Os, mut seen: mpsc::UnboundedReceiver<Seen>, mut inbox: mpsc::Receiver<Option<(String, Ev)>>, links: &Links, tell: impl Fn(&State)) {
    let mut s = State::default();
    let mut shown = State::default();
    // Lato da cui si è usciti, e tasti premuti di là.
    let mut out: Option<(String, Side)> = None;
    let mut down: HashSet<u16> = HashSet::new();
    tell(&s);
    loop {
        tokio::select! {
            x = seen.recv() => {
                let Some(mut x) = x else { return };
                // I movimenti in coda diventano uno solo: niente ritardo che
                // si accumula se la rete rallenta.
                while let Seen::Input(Ev::Move { x: a, y: b }) = &mut x {
                    match seen.try_recv() {
                        Ok(Seen::Input(Ev::Move { x: c, y: d })) => (*a, *b) = (*a + c, *b + d),
                        Ok(other) => {
                            let first = std::mem::replace(&mut x, other);
                            if let (Some((to, _)), Seen::Input(e)) = (&out, first) {
                                send(links, to, e);
                            }
                        }
                        Err(_) => break,
                    }
                }
                match x {
                    Seen::Edge { side, at } if out.is_none() && s.driven_by.is_empty() => {
                        if let Some(to) = st.sides.get(&side) {
                            if send(links, to, Ev::Enter { side, at }) {
                                os.tell(Do::Grab);
                                s.driving = to.clone();
                                out = Some((to.clone(), side));
                                down.clear();
                            }
                        }
                    }
                    Seen::Input(e) => {
                        if let Some((to, side)) = &out {
                            // Le ripetizioni le fa il PC di là.
                            let again = matches!(e, Ev::Key { k, down: true } if !down.insert(k));
                            if let Ev::Key { k, down: false } = e {
                                down.remove(&k);
                            }
                            if !again && !send(links, to, e) {
                                os.tell(Do::Free(Some((*side, 0.5))));
                                out = None;
                                s.driving.clear();
                            }
                        }
                    }
                    Seen::Home => {
                        if let Some((to, side)) = out.take() {
                            send(links, &to, Ev::Quit);
                            os.tell(Do::Free(Some((side, 0.5))));
                            s.driving.clear();
                        }
                    }
                    Seen::Broken(e) => {
                        s = State { error: e, ..Default::default() };
                        tell(&s);
                        return;
                    }
                    Seen::Left { at } => {
                        let who = std::mem::take(&mut s.driven_by);
                        if !who.is_empty() {
                            reply(links, &who, &Ev::Leave { at });
                        }
                    }
                    Seen::Edge { .. } => {}
                }
            }
            m = inbox.recv() => match m {
                None => return,
                Some(None) => {
                    s.ready = ready(links);
                    s.connected = !lock(links).is_empty();
                    os.tell(Do::Edges(st.sides.iter().filter(|(_, n)| s.ready.iter().any(|r| same(r, n))).map(|(k, _)| *k).collect()));
                    // Chi stavo comandando si è spento.
                    if let Some((_, side)) = out.take_if(|(to, _)| !s.ready.iter().any(|r| same(r, to))) {
                        os.tell(Do::Free(Some((side, 0.5))));
                        s.driving.clear();
                    }
                    if !s.connected && !s.driven_by.is_empty() {
                        os.tell(Do::Play(Ev::Quit));
                        s.driven_by.clear();
                    }
                }
                Some(Some((from, Ev::Leave { at }))) => {
                    if let Some((_, side)) = out.take_if(|(to, _)| same(to, &from)) {
                        os.tell(Do::Free(Some((side, at))));
                        s.driving.clear();
                    }
                }
                Some(Some((from, e))) => {
                    if !st.allow.iter().any(|n| same(n, &from)) {
                        continue;
                    }
                    match &e {
                        Ev::Enter { .. } | Ev::Take => {
                            // Un ospite per volta, e mai mentre comando io un altro.
                            if out.is_some() || (!s.driven_by.is_empty() && !same(&s.driven_by, &from)) {
                                reply(links, &from, &Ev::Leave { at: 0.5 });
                                continue;
                            }
                            s.driven_by = from;
                            os.tell(Do::Play(e));
                        }
                        Ev::Quit if same(&s.driven_by, &from) => {
                            os.tell(Do::Play(e));
                            s.driven_by.clear();
                        }
                        _ if same(&s.driven_by, &from) => os.tell(Do::Play(e)),
                        _ => {}
                    }
                }
            },
        }
        if s != shown {
            tell(&s);
            shown = s.clone();
        }
    }
}

#[cfg(test)]
mod tests;
