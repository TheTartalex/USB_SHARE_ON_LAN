//! **Pacchetto dei log**: un solo ZIP con i log del server e di tutti i
//! client accesi, chiesto dalle Impostazioni di uno qualunque dei PC.
//!
//! Il server lo annuncia con un avvenimento ([`EventKind::LogRequest`]);
//! l'agente di ogni client risponde con i suoi log. Se è impostata una
//! destinazione (un repository **privato** di GitHub scelto da chi gestisce
//! il server) il pacchetto ci viene caricato, a richiesta o da solo.
//!
//! Nei log restano nomi dei PC e indirizzi della rete (servono a capire i
//! problemi): per questo non si carica mai su un repository pubblico. Nomi
//! utente nei percorsi, e-mail e token si tolgono prima ([`scrub`]).

use crate::events::{EventKind, EventLog};
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const DEST_FILE: &str = "log-invio.json";
const DIR: &str = "log-pacchetti";
/// Pacchetti tenuti sul server.
const KEEP: usize = 5;
/// Quanto si aspettano i client.
const WAIT: Duration = Duration::from_secs(30);
/// Un agente è in ascolto se ha chiesto gli avvenimenti da meno di così
/// (l'attesa lunga dura 25-30 secondi).
const LISTENING: Duration = Duration::from_secs(45);
/// Testo dei log di un PC, al massimo (si tiene la fine).
const MAX_TEXT: usize = 12 << 20;
/// Corpo della richiesta con i log di un PC.
pub const MAX_UPLOAD: usize = 40 << 20;
/// Oltre, l'API di GitHub rifiuta.
const MAX_SEND: u64 = 30 << 20;

const GITHUB: &str = "https://api.github.com";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

// ------------------------------------------------------------ log di un PC

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PcFile {
    pub name: String,
    pub text: String,
}

/// Quello che un PC mette nel pacchetto.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PcLogs {
    pub version: String,
    pub os: String,
    pub files: Vec<PcFile>,
}

/// Fine del testo, da un inizio di riga.
fn tail(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut at = s.len() - max;
    while !s.is_char_boundary(at) {
        at += 1;
    }
    let t = &s[at..];
    t.find('\n').map_or(t, |n| &t[n + 1..])
}

/// Log e diagnostica di questo PC, già ripuliti.
pub async fn collect_here(diagnosis: bool) -> PcLogs {
    let logs = tokio::task::spawn_blocking(|| scrub(tail(&crate::logfile::collect(4 << 20), MAX_TEXT))).await.unwrap_or_default();
    let mut files = vec![PcFile { name: "log.txt".into(), text: logs }];
    if diagnosis {
        let text = match tokio::time::timeout(Duration::from_secs(15), crate::doctor::run_all()).await {
            Ok(list) => list.iter().fold(String::new(), |mut t, c| {
                let mark = match serde_json::to_value(c.status).ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() {
                    Some("ok") => "✓",
                    Some("fail") => "✗",
                    _ => "!",
                };
                t.push_str(&format!("{mark} {} · {}: {}\n", c.area, c.name, c.detail));
                if let Some(h) = &c.hint {
                    t.push_str(&format!("    → {h}\n"));
                }
                t
            }),
            Err(_) => tr!("Diagnostica non finita in 15 secondi.\n", "Diagnostics not finished within 15 seconds.\n").to_string(),
        };
        files.push(PcFile { name: "diagnosi.txt".into(), text: scrub(&text) });
    }
    PcLogs { version: lanusb_core::update::Version::current().to_string(), os: std::env::consts::OS.into(), files }
}

// ------------------------------------------------------------ pulizia

/// Toglie dai log ciò che non serve a capire un problema: nomi utente nei
/// percorsi, indirizzi e-mail, token.
pub fn scrub(text: &str) -> String {
    scrub_tokens(&scrub_mail(&scrub_users(text)))
}

fn scrub_users(text: &str) -> String {
    const MARKS: &[&str] = &["\\Users\\", "\\\\Users\\\\", "/Users/", "/home/"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Il segno più vicino, ogni volta.
    while let Some((at, m)) = MARKS.iter().filter_map(|m| rest.find(m).map(|i| (i, *m))).min() {
        let start = at + m.len();
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let stop = rest.find(['\\', '/', '"', '\'', '<', '>', '|', ':', '*', '\r', '\n']).unwrap_or(rest.len());
        // Un nome può avere spazi solo se dopo il percorso continua.
        let ends_path = rest[stop..].starts_with(['\\', '/', '"', '\'']) && stop <= 64;
        let stop = if ends_path { stop } else { rest[..stop].find(char::is_whitespace).unwrap_or(stop) };
        let name = &rest[..stop];
        out.push_str(if name.is_empty() || ["public", "default", "all users"].contains(&name.to_ascii_lowercase().as_str()) { name } else { "UTENTE" });
        rest = &rest[stop..];
    }
    out.push_str(rest);
    out
}

fn scrub_mail(text: &str) -> String {
    let local = |c: char| c.is_ascii_alphanumeric() || "._%+-".contains(c);
    let domain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let (before, after) = (&rest[..at], &rest[at + 1..]);
        let user = before.len() - before.trim_end_matches(local).len();
        let len = after.find(|c| !domain(c)).unwrap_or(after.len());
        let host = after[..len].trim_end_matches(['.', '-']);
        // «1920x1080@29.97» non è un indirizzo: l'ultima parte è di lettere.
        let mail = user > 0 && host.rsplit_once('.').is_some_and(|(h, tld)| !h.is_empty() && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
        if mail {
            out.push_str(&before[..before.len() - user]);
            out.push_str("EMAIL");
            rest = &after[host.len()..];
        } else {
            out.push_str(before);
            out.push('@');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn scrub_tokens(text: &str) -> String {
    const MARKS: &[&str] = &["github_pat_", "ghp_", "gho_", "ghs_", "ghu_", "ghr_", "Bearer "];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((at, m)) = MARKS.iter().filter_map(|m| rest.find(m).map(|i| (i, *m))).min() {
        let start = at + m.len();
        let len = rest[start..].find(|c: char| !(c.is_ascii_alphanumeric() || "_-.=+/".contains(c))).unwrap_or(rest.len() - start);
        if len >= 16 {
            out.push_str(&rest[..at]);
            out.push_str("TOKEN");
        } else {
            out.push_str(&rest[..start + len]);
        }
        rest = &rest[start + len..];
    }
    out.push_str(rest);
    out
}

// ------------------------------------------------------------ destinazione

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auto {
    #[default]
    Off,
    Daily,
    Weekly,
}

/// Dove si inviano i pacchetti. Il token resta solo sul server: nessuna API
/// lo restituisce, non finisce nei backup né nei pacchetti.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dest {
    /// "proprietario/repository" su GitHub (privato).
    pub repo: String,
    pub token: String,
    pub auto: Auto,
    /// Ultimo invio riuscito (ora locale).
    pub last_sent: Option<String>,
    /// Ultimo invio automatico (secondi Unix).
    pub last_auto: Option<u64>,
}

impl Dest {
    pub fn ready(&self) -> bool {
        !self.repo.is_empty() && !self.token.is_empty()
    }
}

/// `proprietario/nome`, anche incollando l'indirizzo della pagina.
pub fn repo_name(s: &str) -> Option<String> {
    let s = s.trim().trim_end_matches('/');
    let s = s.strip_prefix("https://github.com/").or_else(|| s.strip_prefix("github.com/")).unwrap_or(s);
    let s = s.strip_suffix(".git").unwrap_or(s);
    let (o, r) = s.split_once('/')?;
    let ok = |p: &str| !p.is_empty() && p.len() <= 100 && !p.starts_with('.') && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(o) && ok(r)).then(|| format!("{o}/{r}"))
}

// ------------------------------------------------------------ pacchetti

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackState {
    Collecting,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SendState {
    /// Nessuna destinazione, o non chiesto.
    No,
    Sending,
    Sent,
    Failed,
}

/// Stato di un pacchetto, per la finestra.
#[derive(Debug, Clone, Serialize)]
pub struct Pack {
    pub id: String,
    pub at: String,
    pub by: String,
    pub state: PackState,
    /// PC che hanno risposto (oltre al server).
    pub got: Vec<String>,
    /// PC in ascolto che non hanno ancora risposto.
    pub waiting: Vec<String>,
    /// Client abbinati che non hanno risposto: nome e ultimo contatto.
    pub missing: Vec<(String, String)>,
    pub file: Option<String>,
    pub size: u64,
    pub send: SendState,
    pub error: Option<String>,
}

/// Chi chiede un pacchetto e come.
pub struct Ask<'a> {
    pub by: &'a str,
    /// Chi lo chiede manda anche i log della sua finestra.
    pub by_uploads: bool,
    /// Inviarlo, se c'è una destinazione.
    pub send: bool,
    /// Client abbinati: nome e ultimo contatto.
    pub known: Vec<(String, String)>,
}

pub struct LogPacks {
    data: PathBuf,
    api: String,
    http: reqwest::Client,
    dest: Mutex<Dest>,
    cur: Mutex<Option<Pack>>,
    /// Agenti dei client in ascolto degli avvenimenti: nome → ultima volta.
    agents: Mutex<HashMap<String, Instant>>,
    changed: tokio::sync::Notify,
}

fn local_name(s: &str) -> String {
    let n: String = s.trim().chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(60).collect();
    let n = n.trim_start_matches('.').to_string();
    if n.is_empty() { "pc".into() } else { n }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

impl LogPacks {
    pub fn new(data: &Path) -> Arc<Self> {
        Self::with_api(data, GITHUB)
    }

    /// Con un'altra API al posto di GitHub (prove).
    pub fn with_api(data: &Path, api: &str) -> Arc<Self> {
        let dest = std::fs::read(data.join(DEST_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Self {
            data: data.to_path_buf(),
            api: api.into(),
            http: reqwest::Client::builder().user_agent("LanUSB-log").timeout(Duration::from_secs(300)).build().unwrap_or_default(),
            dest: Mutex::new(dest),
            cur: Mutex::new(None),
            agents: Mutex::default(),
            changed: tokio::sync::Notify::new(),
        })
    }

    pub fn dest(&self) -> Dest {
        lock(&self.dest).clone()
    }

    pub fn current(&self) -> Option<Pack> {
        lock(&self.cur).clone()
    }

    /// Un agente è in ascolto: gli si potranno chiedere i log.
    pub fn listening(&self, client: &str) {
        let mut g = lock(&self.agents);
        g.retain(|_, t| t.elapsed() < LISTENING);
        g.insert(client.to_string(), Instant::now());
    }

    fn save_dest(&self, d: &Dest) -> std::io::Result<()> {
        crate::updater::save_secret(&self.data.join(DEST_FILE), &serde_json::to_vec_pretty(d)?)
    }

    /// Nuova destinazione, dopo averla provata. `token` vuoto = quello che
    /// c'è già; `repo` vuoto = nessun invio.
    pub async fn set_dest(&self, repo: &str, token: &str, auto: Auto) -> Result<(), String> {
        let mut d = self.dest();
        if repo.trim().is_empty() {
            d = Dest::default();
        } else {
            let repo = repo_name(repo).ok_or_else(|| tr!("scrivi il repository come proprietario/nome", "write the repository as owner/name").to_string())?;
            if !token.trim().is_empty() {
                d.token = token.trim().into();
            }
            if d.token.is_empty() {
                return Err(tr!("serve un token di GitHub che possa scrivere in quel repository", "a GitHub token that can write to that repository is needed").into());
            }
            d.repo = repo;
            d.auto = auto;
            self.check_private(&d).await?;
            self.check_write(&d).await?;
        }
        self.save_dest(&d).map_err(|e| e.to_string())?;
        *lock(&self.dest) = d;
        Ok(())
    }

    fn github(&self, m: reqwest::Method, d: &Dest, path: &str) -> reqwest::RequestBuilder {
        self.http
            .request(m, format!("{}/repos/{}{path}", self.api, d.repo))
            .bearer_auth(&d.token)
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    /// Mai su un repository pubblico: i log contengono nomi e indirizzi.
    async fn check_private(&self, d: &Dest) -> Result<(), String> {
        let r = self.github(reqwest::Method::GET, d, "").send().await.map_err(no_net)?;
        match r.status().as_u16() {
            200 => {}
            401 => return Err(tr!("GitHub non accetta il token: è scaduto o copiato male", "GitHub does not accept the token: it expired or was copied wrong").into()),
            404 | 403 => return Err(tr!(format!("il repository {} non esiste o il token non lo comprende", d.repo), format!("the repository {} does not exist or the token does not cover it", d.repo))),
            c => return Err(format!("GitHub: HTTP {c}")),
        }
        let v: serde_json::Value = r.json().await.map_err(no_net)?;
        if v["private"].as_bool() != Some(true) {
            return Err(tr!(format!("{} è pubblico: i log contengono nomi dei PC e indirizzi. Serve un repository privato", d.repo), format!("{} is public: the logs contain PC names and addresses. A private repository is needed", d.repo)));
        }
        Ok(())
    }

    /// Prova di scrittura: un file che spiega cosa c'è nel repository.
    async fn check_write(&self, d: &Dest) -> Result<(), String> {
        let text = tr!(
            "# Log di LanUSB\n\nQui il server LanUSB carica i pacchetti dei log dei PC. Tieni questo repository privato.\n",
            "# LanUSB logs\n\nThe LanUSB server uploads the log packages of the PCs here. Keep this repository private.\n"
        );
        match self.put_file(d, "LEGGIMI.md", text.as_bytes(), "LanUSB").await? {
            // 422 (o 409): c'è già, quindi il token può scrivere.
            200 | 201 | 409 | 422 => Ok(()),
            401 | 403 | 404 => Err(tr!("il token non può scrivere nel repository: serve il permesso «Contents: Read and write»", "the token cannot write to the repository: it needs the “Contents: Read and write” permission").into()),
            c => Err(format!("GitHub: HTTP {c}")),
        }
    }

    async fn put_file(&self, d: &Dest, path: &str, bytes: &[u8], message: &str) -> Result<u16, String> {
        use base64::Engine;
        let body = serde_json::json!({ "message": message, "content": base64::engine::general_purpose::STANDARD.encode(bytes) });
        let r = self.github(reqwest::Method::PUT, d, &format!("/contents/{path}")).json(&body).send().await.map_err(no_net)?;
        Ok(r.status().as_u16())
    }

    /// Carica il pacchetto. Restituisce il percorso nel repository.
    async fn send(&self, server: &str, zip: &Path) -> Result<String, String> {
        let d = self.dest();
        let size = zip.metadata().map(|m| m.len()).unwrap_or(0);
        if size > MAX_SEND {
            return Err(tr!("pacchetto troppo grande per GitHub: scaricalo da qui", "package too large for GitHub: download it from here").into());
        }
        // Di nuovo a ogni invio: nel frattempo può essere diventato pubblico.
        self.check_private(&d).await?;
        let bytes = tokio::fs::read(zip).await.map_err(|e| e.to_string())?;
        let name = zip.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let path = format!("{}/{name}", local_name(server));
        match self.put_file(&d, &path, &bytes, &format!("Log {name}")).await? {
            200 | 201 => {}
            401 | 403 | 404 => return Err(tr!("GitHub ha rifiutato il token: controllalo sul server", "GitHub refused the token: check it on the server").into()),
            c => return Err(format!("GitHub: HTTP {c}")),
        }
        let mut g = lock(&self.dest);
        // Cambiata nel frattempo: non si tocca.
        if g.repo == d.repo {
            g.last_sent = Some(crate::logfile::local_now()[..16].to_string());
            if let Err(e) = self.save_dest(&g) {
                tracing::warn!("{DEST_FILE}: {e}");
            }
        }
        Ok(path)
    }

    fn dir(&self) -> PathBuf {
        self.data.join(DIR)
    }

    /// Comincia un pacchetto (o segue quello già in corso). `own`: log del
    /// server.
    pub fn start(self: &Arc<Self>, server: &str, ask: Ask<'_>, own: impl Future<Output = PcLogs> + Send + 'static, events: &EventLog) -> Result<String, String> {
        let Ask { by, by_uploads, send, known } = ask;
        let id = new_id();
        {
            let mut g = lock(&self.cur);
            if let Some(p) = g.as_mut().filter(|p| p.state == PackState::Collecting) {
                if by_uploads && !p.waiting.iter().chain(&p.got).any(|n| n.eq_ignore_ascii_case(by)) {
                    p.waiting.push(by.into());
                }
                if send && self.dest().ready() {
                    p.send = SendState::Sending;
                }
                return Ok(p.id.clone());
            }
            let mut waiting: Vec<String> = lock(&self.agents).iter().filter(|(_, t)| t.elapsed() < LISTENING).map(|(n, _)| n.clone()).collect();
            if by_uploads && !waiting.iter().any(|n| n.eq_ignore_ascii_case(by)) {
                waiting.push(by.into());
            }
            waiting.sort();
            self.clean();
            std::fs::create_dir_all(self.dir().join(&id)).map_err(|e| e.to_string())?;
            *g = Some(Pack {
                id: id.clone(),
                at: crate::logfile::local_now()[..19].to_string(),
                by: by.into(),
                state: PackState::Collecting,
                got: vec![],
                waiting,
                missing: vec![],
                file: None,
                size: 0,
                send: if send && self.dest().ready() { SendState::Sending } else { SendState::No },
                error: None,
            });
        }
        tracing::info!("pacchetto dei log chiesto da {by}");
        events.push("", "", EventKind::LogRequest { pack: id.clone() });
        let me = self.clone();
        let (server, id2) = (server.to_string(), id.clone());
        tokio::spawn(async move { me.run(&server, &id2, known, own).await });
        Ok(id)
    }

    async fn run(self: Arc<Self>, server: &str, id: &str, known: Vec<(String, String)>, own: impl Future<Output = PcLogs>) {
        let deadline = tokio::time::Instant::now() + WAIT;
        let own = own.await;
        loop {
            let n = self.changed.notified();
            if lock(&self.cur).as_ref().is_none_or(|p| p.waiting.is_empty()) || tokio::time::timeout_at(deadline, n).await.is_err() {
                break;
            }
        }
        // Da qui non si accettano altri log.
        let pack = {
            let mut g = lock(&self.cur);
            let Some(p) = g.as_mut() else { return };
            p.missing = known.into_iter().filter(|(n, _)| !p.got.iter().any(|x| x.eq_ignore_ascii_case(n))).collect();
            p.waiting.clear();
            p.clone()
        };
        let me = self.clone();
        let (server2, id2) = (server.to_string(), id.to_string());
        let built = tokio::task::spawn_blocking(move || me.build(&server2, &id2, &pack, &own)).await.unwrap_or_else(|e| Err(e.to_string()));
        let send = {
            let mut g = lock(&self.cur);
            let Some(p) = g.as_mut() else { return };
            match &built {
                Ok(f) => {
                    p.state = PackState::Ready;
                    p.size = f.metadata().map(|m| m.len()).unwrap_or(0);
                    p.file = f.file_name().map(|n| n.to_string_lossy().into_owned());
                }
                Err(e) => {
                    p.state = PackState::Failed;
                    p.error = Some(e.clone());
                    p.send = SendState::No;
                }
            }
            p.send == SendState::Sending
        };
        self.changed.notify_waiters();
        match &built {
            Ok(_) => tracing::info!("pacchetto dei log pronto"),
            Err(e) => tracing::warn!("pacchetto dei log non riuscito: {e}"),
        }
        let Some(f) = built.ok().filter(|_| send) else { return };
        let r = self.send(server, &f).await;
        if let Some(p) = lock(&self.cur).as_mut() {
            match r {
                Ok(_) => {
                    tracing::info!("pacchetto dei log inviato");
                    p.send = SendState::Sent;
                }
                Err(e) => {
                    tracing::warn!("pacchetto dei log non inviato: {e}");
                    p.send = SendState::Failed;
                    p.error = Some(e);
                }
            }
        }
        self.changed.notify_waiters();
    }

    /// Log arrivati da un PC. Falso se il pacchetto non li aspetta più.
    pub fn put(&self, id: &str, client: &str, logs: &PcLogs) -> Result<bool, String> {
        let mut g = lock(&self.cur);
        let Some(p) = g.as_mut().filter(|p| p.id == id && p.state == PackState::Collecting) else { return Ok(false) };
        write_pc(&self.dir().join(id).join(format!("pc-{}", local_name(client))), logs).map_err(|e| e.to_string())?;
        p.waiting.retain(|n| !n.eq_ignore_ascii_case(client));
        if !p.got.iter().any(|n| n.eq_ignore_ascii_case(client)) {
            p.got.push(client.into());
        }
        drop(g);
        self.changed.notify_waiters();
        Ok(true)
    }

    fn build(&self, server: &str, id: &str, p: &Pack, own: &PcLogs) -> Result<PathBuf, String> {
        let dir = self.dir();
        let tmp = dir.join(id);
        let go = || -> std::io::Result<PathBuf> {
            write_pc(&tmp.join("server"), own)?;
            // Impostazioni dei dispositivi: spiegano code, tempi e rilasci.
            if let Ok(t) = std::fs::read_to_string(self.data.join("devices.json")) {
                std::fs::write(tmp.join("server").join("dispositivi.json"), scrub(&t))?;
            }
            std::fs::write(tmp.join("LEGGIMI.txt"), summary(server, p, own))?;
            let mut list = Vec::new();
            crate::transfer::collect(&tmp, &tmp, &mut list, 1000)?;
            let stamp: String = p.at.chars().map(|c| if c == ' ' { '_' } else { c }).filter(|c| *c != ':').collect();
            let zip = dir.join(format!("LanUSB-log-{stamp}.zip"));
            let mut f = std::io::BufWriter::new(std::fs::File::create(&zip)?);
            crate::transfer::write_zip(&mut f, &list)?;
            std::io::Write::flush(&mut f)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&zip, std::fs::Permissions::from_mode(0o600))?;
            }
            Ok(zip)
        };
        let r = go().map_err(|e| e.to_string());
        let _ = std::fs::remove_dir_all(&tmp);
        r
    }

    /// Resti di raccolte interrotte e pacchetti più vecchi.
    fn clean(&self) {
        let Ok(rd) = std::fs::read_dir(self.dir()) else { return };
        let mut zips = Vec::new();
        for e in rd.flatten() {
            let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
            if p.is_dir() && name.len() == 32 && name.chars().all(|c| c.is_ascii_hexdigit()) {
                let _ = std::fs::remove_dir_all(&p);
            } else if name.starts_with("LanUSB-log-") && name.ends_with(".zip") {
                zips.push(p);
            }
        }
        // Il nome comincia con la data.
        zips.sort();
        for p in zips.iter().rev().skip(KEEP - 1) {
            let _ = std::fs::remove_file(p);
        }
    }

    /// ZIP del pacchetto `id`, se è pronto.
    pub fn file(&self, id: &str) -> Option<PathBuf> {
        let g = lock(&self.cur);
        let p = g.as_ref().filter(|p| p.id == id)?;
        Some(self.dir().join(p.file.as_ref()?))
    }

    /// È ora dell'invio automatico?
    pub fn auto_due(&self, now: u64) -> bool {
        let d = self.dest();
        // Un'ora di margine: il controllo è ogni ora.
        let every = match d.auto {
            Auto::Off => return false,
            Auto::Daily => 23 * 3600,
            Auto::Weekly => 7 * 24 * 3600 - 3600,
        };
        d.ready() && d.last_auto.is_none_or(|t| now.saturating_sub(t) >= every)
    }

    /// Aspetta la fine del pacchetto `id` (invio compreso): vero se inviato.
    pub async fn finished(&self, id: &str) -> bool {
        let end = tokio::time::Instant::now() + WAIT + Duration::from_secs(360);
        loop {
            let n = self.changed.notified();
            match self.current().filter(|p| p.id == id) {
                Some(p) if p.state == PackState::Collecting || p.send == SendState::Sending => {}
                p => return p.is_some_and(|p| p.send == SendState::Sent),
            }
            if tokio::time::timeout_at(end, n).await.is_err() {
                return false;
            }
        }
    }

    pub fn auto_done(&self, now: u64) {
        let mut g = lock(&self.dest);
        g.last_auto = Some(now);
        if let Err(e) = self.save_dest(&g) {
            tracing::warn!("{DEST_FILE}: {e}");
        }
    }
}

fn no_net(e: reqwest::Error) -> String {
    // Senza indirizzo: l'errore finisce nei log.
    let e = e.without_url();
    tr!(format!("GitHub non risponde: {e}"), format!("GitHub does not answer: {e}"))
}

fn write_pc(dir: &Path, l: &PcLogs) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("versione.txt"), format!("LanUSB {} · {}\n", l.version, l.os))?;
    for f in l.files.iter().take(8) {
        std::fs::write(dir.join(local_name(&f.name)), &f.text)?;
    }
    Ok(())
}

fn summary(server: &str, p: &Pack, own: &PcLogs) -> String {
    let mut t = tr!(
        format!("Pacchetto dei log di LanUSB\n\nServer: {server} · LanUSB {} · {}\nCreato: {} da {}\n\nLog raccolti:\n  {server} (server)\n", own.version, own.os, p.at, p.by),
        format!("LanUSB log package\n\nServer: {server} · LanUSB {} · {}\nCreated: {} by {}\n\nLogs collected:\n  {server} (server)\n", own.version, own.os, p.at, p.by)
    );
    for n in &p.got {
        t.push_str(&format!("  {n}\n"));
    }
    if !p.missing.is_empty() {
        t.push_str(tr!("\nNon hanno risposto (spenti, o con una versione prima della 0.4.3):\n", "\nNo answer (switched off, or with a version before 0.4.3):\n"));
        for (n, seen) in &p.missing {
            t.push_str(&tr!(format!("  {n} · ultimo contatto {seen}\n"), format!("  {n} · last seen {seen}\n")));
        }
    }
    t.push_str(tr!(
        "\nContiene nomi dei PC, indirizzi della rete locale e nomi dei lavori di stampa:\nnon pubblicarlo. Nomi utente nei percorsi, e-mail e token sono stati tolti.\n",
        "\nIt contains PC names, local network addresses and print job names:\ndo not publish it. User names in paths, e-mails and tokens have been removed.\n"
    ));
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_details_are_removed() {
        let t = scrub("a C:\\Users\\Mario Rossi\\AppData\\x.log b\n\"C:\\\\Users\\\\mario\\\\x\" /home/anna/.config e /home/luca\nC:\\Users\\Public\\y\nvideo 1920x1080@29.97 e 60@60\nscrivi a mario.rossi+x@example.com, grazie\nghp_abcdefghijklmnopqrstuvwxyz0123 github_pat_11AAAAAAA0aaaaaaaaaaaa_bbbb Bearer abcdefabcdefabcdef.xyz\nC:\\Users\\anna non trovato: ghp_x\n");
        assert_eq!(
            t,
            "a C:\\Users\\UTENTE\\AppData\\x.log b\n\"C:\\\\Users\\\\UTENTE\\\\x\" /home/UTENTE/.config e /home/UTENTE\nC:\\Users\\Public\\y\nvideo 1920x1080@29.97 e 60@60\nscrivi a EMAIL, grazie\nTOKEN TOKEN TOKEN\nC:\\Users\\UTENTE non trovato: ghp_x\n"
        );
    }

    #[test]
    fn repository_names() {
        assert_eq!(repo_name("https://github.com/tizio/LanUSB-log/").as_deref(), Some("tizio/LanUSB-log"));
        assert_eq!(repo_name(" tizio/log.git ").as_deref(), Some("tizio/log"));
        for bad in ["", "tizio", "a/b/c", "../x", "a/b?c", "https://altro.it/a/b"] {
            assert_eq!(repo_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn tail_starts_on_a_line() {
        assert_eq!(tail("uno\ndue\ntre\n", 6), "tre\n");
        assert_eq!(tail("uno\n", 100), "uno\n");
    }

    #[test]
    fn automatic_sending_times() {
        let d = tempfile::tempdir().unwrap();
        let l = LogPacks::new(d.path());
        assert!(!l.auto_due(1_000_000));
        *lock(&l.dest) = Dest { repo: "a/b".into(), token: "t".into(), auto: Auto::Daily, ..Default::default() };
        assert!(l.auto_due(1_000_000));
        l.auto_done(1_000_000);
        assert!(!l.auto_due(1_000_000 + 3600));
        assert!(l.auto_due(1_000_000 + 24 * 3600));
        assert_eq!(LogPacks::new(d.path()).dest().last_auto, Some(1_000_000));
    }
}
