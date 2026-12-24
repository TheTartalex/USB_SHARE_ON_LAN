//! **Invia a un PC** (dalla 0.4.4): file, testi e messaggi da un PC abbinato
//! a un altro, passando dal server.
//!
//! Chi manda carica il file sul server a blocchi (se la rete cade si
//! riprende), chi riceve lo scarica da solo appena è acceso e lo trova in
//! `Download/LanUSB`, con una notifica. Il server tiene tutto finché
//! l'ultimo destinatario non l'ha preso, al massimo una settimana.
//!
//! Ogni PC vede solo quello che ha mandato e quello che è per lui.

use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Testo più lungo: si manda come file.
pub const MAX_TEXT: usize = 20_000;
/// Un blocco caricato.
pub const MAX_CHUNK: usize = 64 << 20;
/// Chi ha chiesto la posta da meno di così è acceso.
const ONLINE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Parcel {
    pub id: String,
    pub from: String,
    pub to: Vec<String>,
    /// Chi l'ha già ricevuto.
    #[serde(default)]
    pub got: Vec<String>,
    /// Nome del file; vuoto per un testo.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub text: String,
    /// Secondi dal 1970.
    pub at: u64,
    /// Il file è arrivato tutto sul server.
    #[serde(default)]
    pub ready: bool,
}

impl Parcel {
    fn is_for(&self, who: &str) -> bool {
        self.to.iter().any(|t| t.eq_ignore_ascii_case(who))
    }
    fn waits(&self, who: &str) -> bool {
        self.ready && self.is_for(who) && !self.got.iter().any(|g| g.eq_ignore_ascii_case(who))
    }
    fn done(&self) -> bool {
        self.to.iter().all(|t| self.got.iter().any(|g| g.eq_ignore_ascii_case(t)))
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct NewParcel {
    #[serde(default)]
    pub client: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mail {
    /// Da ritirare.
    pub inbox: Vec<Parcel>,
    /// Mandati da chi chiede (negli ultimi giorni).
    pub sent: Vec<Parcel>,
}

pub struct PostOffice {
    dir: PathBuf,
    list: Mutex<Vec<Parcel>>,
    seen: Mutex<HashMap<String, Instant>>,
    changed: tokio::sync::Notify,
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl PostOffice {
    pub fn new(data_dir: &Path) -> Self {
        let dir = data_dir.join("posta");
        let mut list: Vec<Parcel> = std::fs::read(dir.join("elenco.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // Caricamenti rimasti a metà quando il server si è spento.
        list.retain(|p| p.ready);
        let o = Self { dir, list: Mutex::new(list), seen: Mutex::default(), changed: tokio::sync::Notify::new() };
        o.tidy();
        o
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(id)
    }

    fn save(&self, l: &[Parcel]) {
        let ready: Vec<&Parcel> = l.iter().filter(|p| p.ready).collect();
        let tmp = self.dir.join("elenco.tmp");
        let r = std::fs::create_dir_all(&self.dir).and_then(|()| std::fs::write(&tmp, serde_json::to_vec(&ready).unwrap_or_default())).and_then(|()| std::fs::rename(&tmp, self.dir.join("elenco.json")));
        if let Err(e) = r {
            tracing::warn!("posta tra i PC: elenco non salvato ({e})");
        }
    }

    /// Toglie le consegne scadute e i file che nessuno aspetta più.
    pub fn tidy(&self) {
        let mut l = lock(&self.list);
        let before = l.len();
        l.retain(|p| now().saturating_sub(p.at) < KEEP.as_secs());
        if l.len() != before {
            self.save(&l);
        }
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if uuid::Uuid::parse_str(&name).is_ok() && !l.iter().any(|p| p.id == name && !p.done()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// `who` ha la pagina aperta (telefoni: chiedono senza aspettare).
    pub fn touch(&self, who: &str) {
        lock(&self.seen).insert(who.to_lowercase(), Instant::now());
    }

    /// Non è più autorizzato: via quello che lo aspettava, così non lo
    /// riceve un altro con lo stesso nome.
    pub fn drop_person(&self, who: &str) {
        let mut l = lock(&self.list);
        for p in l.iter_mut().filter(|p| p.waits(who) || !p.ready && p.is_for(who)) {
            p.to.retain(|t| !t.eq_ignore_ascii_case(who));
        }
        l.retain(|p| {
            let keep = !p.to.is_empty() && !p.from.eq_ignore_ascii_case(who);
            if !keep {
                let _ = std::fs::remove_file(self.file(&p.id));
            }
            keep
        });
        self.save(&l);
    }

    pub fn is_online(&self, who: &str) -> bool {
        lock(&self.seen).get(&who.to_lowercase()).is_some_and(|t| t.elapsed() < ONLINE)
    }

    pub fn create(&self, from: &str, n: NewParcel) -> Result<Parcel, String> {
        let to: Vec<String> = n.to.into_iter().filter(|t| !t.trim().is_empty() && !t.eq_ignore_ascii_case(from)).collect();
        if to.is_empty() {
            return Err(tr!("scegli a chi mandarlo", "choose who to send it to").into());
        }
        let text = n.name.is_empty();
        if text && (n.text.trim().is_empty() || n.text.len() > MAX_TEXT) {
            return Err(if n.text.trim().is_empty() { tr!("scrivi il messaggio", "write the message").into() } else { tr!("testo troppo lungo: mandalo come file", "text too long: send it as a file").into() });
        }
        if !text {
            if let Some(free) = crate::portal::free_space(self.dir.parent().unwrap_or(&self.dir)) {
                if free < n.size + (1 << 30) {
                    return Err(tr!("spazio finito sul server", "server disk is full").into());
                }
            }
        }
        let p = Parcel {
            id: uuid::Uuid::new_v4().to_string(),
            from: from.into(),
            to,
            got: vec![],
            name: if text { String::new() } else { crate::exchange::fix_file_name(&n.name) },
            size: if text { n.text.len() as u64 } else { n.size },
            text: if text { n.text } else { String::new() },
            at: now(),
            ready: text,
        };
        let mut l = lock(&self.list);
        l.push(p.clone());
        if text {
            self.save(&l);
            drop(l);
            self.changed.notify_waiters();
        } else {
            std::fs::create_dir_all(&self.dir).and_then(|()| std::fs::File::create(self.file(&p.id))).map_err(|e| e.to_string())?;
        }
        tracing::info!("posta: {} manda {} a {}", p.from, if text { "un testo".into() } else { format!("un file di {} byte", p.size) }, p.to.join(", "));
        Ok(p)
    }

    /// Un blocco del file. `Err(Some(n))`: il blocco non è al posto giusto,
    /// sul server ci sono `n` byte.
    pub fn put(&self, id: &str, from: &str, offset: u64, data: &[u8]) -> Result<u64, Result<u64, String>> {
        use std::io::Write;
        let size = {
            let l = lock(&self.list);
            l.iter().find(|p| p.id == id && p.from == from && !p.ready).ok_or_else(|| Err(tr!("invio sconosciuto o già finito", "unknown or finished transfer").to_string()))?.size
        };
        let path = self.file(id);
        let have = std::fs::metadata(&path).map(|m| m.len()).map_err(|e| Err(e.to_string()))?;
        if have != offset {
            return Err(Ok(have));
        }
        if offset + data.len() as u64 > size {
            return Err(Err(tr!("il blocco va oltre la fine del file", "chunk goes past the end of the file").into()));
        }
        std::fs::OpenOptions::new().append(true).open(&path).and_then(|mut f| f.write_all(data)).map_err(|e| Err(e.to_string()))?;
        let have = offset + data.len() as u64;
        if have == size {
            let mut l = lock(&self.list);
            if let Some(p) = l.iter_mut().find(|p| p.id == id) {
                p.ready = true;
                p.at = now();
            }
            self.save(&l);
            drop(l);
            self.changed.notify_waiters();
        }
        Ok(have)
    }

    fn mail(&self, me: &str) -> Mail {
        let l = lock(&self.list);
        let mut sent: Vec<Parcel> = l.iter().filter(|p| p.from == me).cloned().collect();
        sent.reverse();
        sent.truncate(50);
        Mail { inbox: l.iter().filter(|p| p.waits(me)).cloned().collect(), sent }
    }

    /// Posta di `me`; con `wait` aspetta che ci sia qualcosa da ritirare.
    pub async fn get(&self, me: &str, wait: Duration) -> Mail {
        let end = tokio::time::Instant::now() + wait;
        loop {
            let changed = self.changed.notified();
            // Solo chi aspetta è un PC acceso (la finestra chiede e basta).
            if !wait.is_zero() {
                lock(&self.seen).insert(me.to_lowercase(), Instant::now());
            }
            let m = self.mail(me);
            if !m.inbox.is_empty() || wait.is_zero() || tokio::time::timeout_at(end, changed).await.is_err() {
                return m;
            }
        }
    }

    /// File da ritirare.
    pub fn open(&self, id: &str, me: &str) -> Option<(PathBuf, String)> {
        let l = lock(&self.list);
        l.iter().find(|p| p.id == id && p.waits(me) && !p.name.is_empty()).map(|p| (self.file(id), p.name.clone()))
    }

    pub fn received(&self, id: &str, me: &str) -> bool {
        let mut l = lock(&self.list);
        let Some(p) = l.iter_mut().find(|p| p.id == id && p.waits(me)) else { return false };
        p.got.push(me.into());
        if p.done() {
            let _ = std::fs::remove_file(self.file(id));
            // Consegnato a tutti: il testo non serve più a nessuno.
            p.text.clear();
        }
        self.save(&l);
        true
    }

    /// Chi l'ha mandato lo ritira.
    pub fn cancel(&self, id: &str, me: &str) -> bool {
        let mut l = lock(&self.list);
        let n = l.len();
        l.retain(|p| !(p.id == id && p.from == me));
        if l.len() == n {
            return false;
        }
        let _ = std::fs::remove_file(self.file(id));
        self.save(&l);
        true
    }
}

// ------------------------------------------------------------ chi riceve

/// Quello che è arrivato su questo PC (ultimi 100), per la finestra e per i
/// pulsanti delle notifiche.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Received {
    pub id: String,
    pub from: String,
    pub at: u64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub path: Option<PathBuf>,
    #[serde(default)]
    pub size: u64,
}

fn log_file() -> PathBuf {
    crate::gui::user_dir().join("ricevuti.json")
}

pub fn history() -> Vec<Received> {
    std::fs::read(log_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn remember(r: Received) {
    static ONE: Mutex<()> = Mutex::new(());
    let _g = lock(&ONE);
    let mut h = history();
    h.insert(0, r);
    h.truncate(100);
    let p = log_file();
    let _ = p.parent().map(std::fs::create_dir_all);
    let _ = std::fs::write(p, serde_json::to_vec(&h).unwrap_or_default());
}

pub fn forget(id: &str) {
    let mut h = history();
    h.retain(|r| r.id != id);
    let _ = std::fs::write(log_file(), serde_json::to_vec(&h).unwrap_or_default());
}

/// `Download/LanUSB` dell'utente.
pub fn inbox_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LANUSB_INBOX") {
        return d.into();
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
    // Linux: la cartella ha il nome nella lingua del desktop.
    let named = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("XDG_DOWNLOAD_DIR=\"$HOME/").map(|v| v.trim_end_matches('"').to_string())));
    let d = ["Downloads", "Download", "Scaricati"].iter().map(|n| home.join(n)).find(|p| p.is_dir());
    named.map(|n| home.join(n)).or(d).unwrap_or_else(|| home.join("Downloads")).join("LanUSB")
}

/// Tipi che si aprono con un clic dalla notifica; gli altri (programmi,
/// script, archivi) si mostrano nella cartella.
pub fn opens_directly(p: &Path) -> bool {
    let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    ["jpg", "jpeg", "png", "gif", "webp", "tif", "tiff", "bmp", "heic", "pdf", "txt", "csv", "mp4", "mkv", "mov", "webm", "mp3", "wav", "docx", "xlsx", "pptx", "odt", "ods"].contains(&e.as_str())
}

fn free_name(dir: &Path, name: &str) -> PathBuf {
    let p = Path::new(name);
    let stem = p.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default();
    (1..).map(|n| if n == 1 { dir.join(name) } else { dir.join(format!("{stem} ({n}){ext}")) }).find(|p| !p.exists()).expect("nome libero")
}

/// Ritira la posta da un server finché il collegamento regge.
async fn follow(api: &crate::client::ApiClient, me: &str) -> anyhow::Result<()> {
    use crate::notify::{show, url, Note, NoteAction};
    // Lo stesso server raggiunto per due strade: una consegna si prende una
    // volta sola.
    static BUSY: Mutex<Vec<String>> = Mutex::new(Vec::new());
    struct Mine(String);
    impl Drop for Mine {
        fn drop(&mut self) {
            lock(&BUSY).retain(|x| *x != self.0);
        }
    }
    loop {
        let mail = api.post_get(me, 25).await?;
        for p in mail.inbox {
            let first = {
                let mut b = lock(&BUSY);
                let first = !b.contains(&p.id);
                if first {
                    b.push(p.id.clone());
                }
                first
            };
            if !first {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            }
            let _mine = Mine(p.id.clone());
            // Appena ritirata per l'altra strada.
            if history().iter().any(|r| r.id == p.id) {
                api.post_done(&p.id, me).await?;
                continue;
            }
            let act = |label: &str, what: &str| NoteAction { label: label.into(), url: url("received", &[("id", &p.id), ("do", what)]) };
            if p.name.is_empty() {
                remember(Received { id: p.id.clone(), from: p.from.clone(), at: p.at, text: p.text.clone(), path: None, size: p.size });
                api.post_done(&p.id, me).await?;
                let mut body: String = p.text.chars().take(220).collect();
                if body.len() < p.text.len() {
                    body.push('…');
                }
                show(Note { title: tr!(format!("Messaggio da {}", p.from), format!("Message from {}", p.from)), body, actions: vec![act(tr!("Copia", "Copy"), "copy"), act(tr!("Apri", "Open"), "page")] });
                continue;
            }
            let dir = inbox_dir();
            tokio::fs::create_dir_all(&dir).await?;
            let tmp = dir.join(format!(".{}.parte", p.id));
            api.post_download(&p.id, me, &tmp, p.size).await?;
            let to = free_name(&dir, &crate::exchange::fix_file_name(&p.name));
            tokio::fs::rename(&tmp, &to).await?;
            remember(Received { id: p.id.clone(), from: p.from.clone(), at: p.at, text: String::new(), path: Some(to.clone()), size: p.size });
            api.post_done(&p.id, me).await?;
            tracing::info!("posta: ricevuto un file di {} byte da {}", p.size, p.from);
            let mut actions = vec![];
            if opens_directly(&to) {
                actions.push(act(tr!("Apri", "Open"), "open"));
            }
            actions.push(act(tr!("Mostra nella cartella", "Show in folder"), "folder"));
            show(Note { title: tr!(format!("{} ti ha mandato un file", p.from), format!("{} sent you a file", p.from)), body: to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), actions });
        }
    }
}

/// Schede di rete dei server abbinati.
pub fn server_macs() -> crate::lan::MacBook {
    crate::lan::MacBook::open(&crate::gui::user_dir().join("schede-server.json"))
}

/// Posta da tutti i server abbinati e da quello di questo PC (`local`).
pub async fn run(me: String, local: bool) {
    let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    loop {
        let mut known: Vec<String> = crate::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
        if local {
            known.push(String::new());
        }
        running.retain(|id, t| {
            let keep = known.contains(id) && !t.is_finished();
            if !keep {
                t.abort();
            }
            keep
        });
        for id in known {
            let me = me.clone();
            running.entry(id.clone()).or_insert_with(|| {
                tokio::spawn(async move {
                    loop {
                        let api = if id.is_empty() { crate::client::ApiClient::new("127.0.0.1") } else { crate::net::Connector::system().connect(Some(&id)).await };
                        let old = match api {
                            Ok(api) => {
                                // Per poterlo accendere quando è spento.
                                if let (false, Ok(m)) = (id.is_empty(), api.wake_info().await) {
                                    server_macs().learn(&id, &m);
                                }
                                match follow(&api, &me).await {
                                Err(e) => {
                                    let m = e.to_string();
                                    tracing::debug!("posta: {m}");
                                    // Server prima della 0.4.4: non ha la posta.
                                    m.contains("404")
                                }
                                Ok(()) => false,
                                }
                            }
                            Err(_) => false,
                        };
                        tokio::time::sleep(Duration::from_secs(if old { 600 } else { 20 })).await;
                    }
                })
            });
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Azione su qualcosa che è arrivato: `open`, `folder`, `copy`.
pub fn act(id: &str, what: &str) -> anyhow::Result<()> {
    use anyhow::Context;
    let r = history().into_iter().find(|r| r.id == id).with_context(|| tr!("non è più nell'elenco dei ricevuti", "it is no longer in the received list"))?;
    if what == "copy" {
        return copy_text(&r.text);
    }
    let p = r.path.context("file")?;
    anyhow::ensure!(p.exists(), "{}", tr!("il file è stato spostato o eliminato", "the file was moved or deleted"));
    let mut c = if what == "open" && opens_directly(&p) {
        if cfg!(windows) {
            let mut c = std::process::Command::new("explorer.exe");
            c.arg(&p);
            c
        } else {
            let mut c = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
            c.arg(&p);
            c
        }
    } else if cfg!(windows) {
        #[allow(unused_mut)]
        let mut c = std::process::Command::new("explorer.exe");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // `explorer` vuole le virgolette solo attorno al percorso.
            c.raw_arg(format!("/select,\"{}\"", p.display()));
        }
        c
    } else if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(&p);
        c
    } else {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(p.parent().unwrap_or(&p));
        c
    };
    c.spawn().map(drop).with_context(|| tr!(format!("non riesco ad aprire {}", p.display()), format!("cannot open {}", p.display())))
}

fn copy_text(text: &str) -> anyhow::Result<()> {
    use std::io::Write;
    let tools: &[(&str, &[&str])] = if cfg!(windows) {
        &[("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", "[Console]::InputEncoding=[Text.Encoding]::UTF8; Set-Clipboard -Value ([Console]::In.ReadToEnd())"])]
    } else if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["-ib"])]
    };
    for (t, a) in tools {
        let mut c = std::process::Command::new(t);
        c.args(*a).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let Ok(mut p) = c.spawn() else { continue };
        if let Some(mut i) = p.stdin.take() {
            i.write_all(text.as_bytes())?;
        }
        if p.wait()?.success() {
            return Ok(());
        }
    }
    anyhow::bail!("{}", tr!("appunti non disponibili", "clipboard not available"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new(to: &[&str], name: &str, size: u64, text: &str) -> NewParcel {
        NewParcel { client: String::new(), to: to.iter().map(|s| s.to_string()).collect(), name: name.into(), size, text: text.into() }
    }

    #[tokio::test]
    async fn text_goes_only_to_the_addressee() {
        let d = tempfile::tempdir().unwrap();
        let o = std::sync::Arc::new(PostOffice::new(d.path()));
        assert!(o.create("A", new(&["A"], "", 0, "a me")).is_err());
        assert!(o.create("A", new(&["B"], "", 0, "  ")).is_err());
        let o2 = o.clone();
        let wait = tokio::spawn(async move { o2.get("b", Duration::from_secs(5)).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(o.is_online("B") && !o.is_online("C"));
        let p = o.create("A", new(&["B", "C"], "", 0, "vieni in reception")).unwrap();
        let m = wait.await.unwrap();
        assert_eq!(m.inbox[0].text, "vieni in reception");
        assert!(o.get("D", Duration::ZERO).await.inbox.is_empty());
        assert!(!o.received(&p.id, "D"));
        assert!(o.received(&p.id, "b") && !o.received(&p.id, "B"));
        // C è spento: resta anche dopo un riavvio del server.
        let o = PostOffice::new(d.path());
        assert_eq!(o.get("C", Duration::ZERO).await.inbox.len(), 1);
        assert_eq!(o.get("A", Duration::ZERO).await.sent[0].got, ["b"]);
        assert!(o.received(&p.id, "C"));
        assert_eq!(o.get("A", Duration::ZERO).await.sent[0].text, "");
    }

    #[tokio::test]
    async fn removed_person_leaves_nothing_behind() {
        let d = tempfile::tempdir().unwrap();
        let o = PostOffice::new(d.path());
        o.create("A", new(&["iPhone 📱"], "", 0, "solo a te")).unwrap();
        o.create("A", new(&["iPhone 📱", "B"], "", 0, "a due")).unwrap();
        o.create("iPhone 📱", new(&["B"], "", 0, "dal telefono")).unwrap();
        o.drop_person("iphone 📱");
        assert!(o.get("iPhone 📱", Duration::ZERO).await.inbox.is_empty());
        let b = o.get("B", Duration::ZERO).await.inbox;
        assert_eq!(b.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["a due"]);
    }

    #[test]
    fn file_in_chunks_resumes_and_is_removed_after_delivery() {
        let d = tempfile::tempdir().unwrap();
        let o = PostOffice::new(d.path());
        let p = o.create("A", new(&["B"], "../fo:to.jpg", 6, "")).unwrap();
        assert_eq!(p.name, "fo_to.jpg");
        assert_eq!(o.put(&p.id, "A", 0, b"abc").unwrap(), 3);
        assert_eq!(o.put(&p.id, "A", 0, b"abc"), Err(Ok(3)));
        assert!(matches!(o.put(&p.id, "X", 3, b"def"), Err(Err(_))));
        assert!(o.open(&p.id, "B").is_none(), "non ancora completo");
        assert!(matches!(o.put(&p.id, "A", 3, b"defg"), Err(Err(_))));
        assert_eq!(o.put(&p.id, "A", 3, b"def").unwrap(), 6);
        let (path, name) = o.open(&p.id, "B").unwrap();
        assert_eq!((std::fs::read(&path).unwrap(), name.as_str()), (b"abcdef".to_vec(), "fo_to.jpg"));
        assert!(o.open(&p.id, "C").is_none());
        assert!(o.received(&p.id, "B"));
        assert!(!path.exists());
        // File vuoto: pronto col primo blocco vuoto. Ritirato da chi l'ha mandato.
        let p = o.create("A", new(&["B"], "x.txt", 0, "")).unwrap();
        assert_eq!(o.put(&p.id, "A", 0, b"").unwrap(), 0);
        assert!(!o.cancel(&p.id, "B") && o.cancel(&p.id, "A"));
        assert!(o.open(&p.id, "B").is_none());
    }

    #[test]
    fn programs_do_not_open_with_a_click() {
        assert!(opens_directly(Path::new("a/B.JPG")) && opens_directly(Path::new("x.pdf")));
        for n in ["x.exe", "x.bat", "x.lnk", "x.js", "x", "x.docm", "x.hta"] {
            assert!(!opens_directly(Path::new(n)), "{n}");
        }
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.jpg"), b"").unwrap();
        assert_eq!(free_name(d.path(), "a.jpg"), d.path().join("a (2).jpg"));
    }
}
