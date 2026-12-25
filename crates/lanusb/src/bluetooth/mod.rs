//! AutoShare Bluetooth: l'adattatore resta al server e tutti i client lo
//! usano insieme per mandare file a telefoni e PC vicini (OBEX Object Push)
//! e per riceverli in una cartella comune.
//!
//! Gli invii vanno in coda (una radio, un trasferimento alla volta) ma
//! ogni client può accodarne quando vuole; i file ricevuti li vedono e li
//! scaricano tutti i client ammessi.

pub mod obex;
pub mod sdp;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod win;

use serde::Serialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// File più grande che si accetta in ricezione (resta in memoria finché arriva).
pub const MAX_RECEIVE: usize = 512 << 20;
/// File più grande che si invia.
pub const MAX_SEND: usize = 512 << 20;
/// Invii conclusi ricordati per la pagina.
const KEEP_JOBS: usize = 30;

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BtDevice {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SendJob {
    pub id: String,
    pub client: String,
    pub to: String,
    pub to_name: String,
    pub file: String,
    pub size: u64,
    pub sent: u64,
    /// "queued", "sending", "done", "failed".
    pub state: &'static str,
    pub error: Option<String>,
    pub at: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct InboxFile {
    pub name: String,
    pub size: u64,
    pub at: u64,
}

/// Esito di un invio, per le notifiche.
pub type OnDone = Arc<dyn Fn(&SendJob) + Send + Sync>;

enum Receiving {
    #[cfg(target_os = "linux")]
    Obexd(linux::Receiver),
    #[cfg(windows)]
    Win(#[allow(dead_code)] win::Receiver),
}

impl Receiving {
    fn alive(&mut self) -> bool {
        #[cfg(target_os = "linux")]
        let Receiving::Obexd(r) = self;
        #[cfg(target_os = "linux")]
        return r.alive();
        #[cfg(windows)]
        return matches!(self, Receiving::Win(_));
        // Altri sistemi: nessuna variante, il valore non può esistere.
        #[cfg(not(any(target_os = "linux", windows)))]
        match *self {}
    }
}

pub struct Bluetooth {
    inbox: PathBuf,
    receiver: Mutex<Option<Receiving>>,
    receive_error: Mutex<Option<String>>,
    jobs: Mutex<Vec<SendJob>>,
    next: AtomicU64,
    /// Un trasferimento alla volta sulla radio.
    radio_turn: Mutex<()>,
    known: Mutex<Vec<BtDevice>>,
    seen: Mutex<Option<HashSet<String>>>,
    on_done: Mutex<Option<OnDone>>,
}

impl Bluetooth {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        let inbox = data_dir.join("bluetooth").join("ricevuti");
        Arc::new(Bluetooth {
            inbox,
            receiver: Mutex::new(None),
            receive_error: Mutex::new(None),
            jobs: Mutex::new(Vec::new()),
            next: AtomicU64::new(1),
            radio_turn: Mutex::new(()),
            known: Mutex::new(Vec::new()),
            seen: Mutex::new(None),
            on_done: Mutex::new(None),
        })
    }

    pub fn set_on_done(&self, f: OnDone) {
        *lock(&self.on_done) = Some(f);
    }

    pub fn inbox_dir(&self) -> &Path {
        &self.inbox
    }

    /// Nome dell'adattatore del server (None: nessuno o non supportato).
    pub fn radio() -> Option<String> {
        #[cfg(target_os = "linux")]
        return linux::radio();
        #[cfg(windows)]
        return win::radio();
        #[cfg(not(any(target_os = "linux", windows)))]
        None
    }

    /// Dispositivi abbinati o visti; con `scan` cerca anche quelli vicini
    /// (una decina di secondi).
    pub fn devices(&self, scan: bool) -> Result<Vec<BtDevice>, String> {
        #[cfg(target_os = "linux")]
        let r = linux::devices(scan);
        #[cfg(windows)]
        let r = win::devices(scan);
        #[cfg(not(any(target_os = "linux", windows)))]
        let r: Result<Vec<BtDevice>, String> = {
            let _ = scan;
            Err(lanusb_core::tr!("Bluetooth non ancora supportato su questo sistema", "Bluetooth not yet supported on this system").into())
        };
        let mut list = r?;
        list.sort_by_key(|a| (!a.connected, !a.paired, a.name.to_lowercase()));
        *lock(&self.known) = list.clone();
        Ok(list)
    }

    pub fn known(&self) -> Vec<BtDevice> {
        lock(&self.known).clone()
    }

    /// Avvia o ferma la ricezione (adattatore condiviso e collegato o no).
    pub fn set_receiving(&self, on: bool) {
        let mut r = lock(&self.receiver);
        if !on {
            if r.take().is_some() {
                tracing::info!("Bluetooth: ricezione file fermata");
            }
            return;
        }
        if r.as_mut().is_some_and(|x| x.alive()) {
            return;
        }
        *r = None;
        if let Err(e) = std::fs::create_dir_all(&self.inbox) {
            *lock(&self.receive_error) = Some(e.to_string());
            return;
        }
        let started = self.start_receiver();
        match started {
            Ok(x) => {
                *r = Some(x);
                *lock(&self.receive_error) = None;
            }
            Err(e) => {
                let mut err = lock(&self.receive_error);
                if err.as_deref() != Some(e.as_str()) {
                    // 10050: radio spenta o scheda assente, non un guasto.
                    if e.contains("10050") {
                        tracing::info!("Bluetooth spento su questo PC: la ricezione parte quando si accende");
                    } else {
                        tracing::warn!("Bluetooth: ricezione non disponibile: {e}");
                    }
                }
                *err = Some(e);
            }
        }
    }

    fn start_receiver(&self) -> Result<Receiving, String> {
        #[cfg(target_os = "linux")]
        return linux::Receiver::start(&self.inbox).map(Receiving::Obexd);
        #[cfg(windows)]
        {
            let inbox = self.inbox.clone();
            win::Receiver::start(move |mut sock| {
                let r = obex::serve(&mut sock, MAX_RECEIVE, |name, data| save_received(&inbox, &name, &data).map(drop));
                if let Err(e) = r {
                    tracing::warn!("Bluetooth: ricezione interrotta: {e}");
                }
            })
            .map(Receiving::Win)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        Err(lanusb_core::tr!("ricezione Bluetooth non ancora supportata su questo sistema", "Bluetooth receiving not yet supported on this system").into())
    }

    pub fn receiving(&self) -> bool {
        lock(&self.receiver).is_some()
    }

    pub fn receive_error(&self) -> Option<String> {
        lock(&self.receive_error).clone()
    }

    /// File ricevuti, i più recenti prima.
    pub fn inbox(&self) -> Vec<InboxFile> {
        let mut v: Vec<InboxFile> = std::fs::read_dir(&self.inbox)
            .map(|rd| {
                rd.flatten()
                    .filter_map(|e| {
                        let m = e.metadata().ok().filter(|m| m.is_file())?;
                        let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                        Some(InboxFile { name: e.file_name().to_string_lossy().into_owned(), size: m.len(), at })
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.name.cmp(&b.name)));
        v
    }

    /// Percorso di un file ricevuto (solo nomi semplici, niente cartelle).
    pub fn inbox_file(&self, name: &str) -> Option<PathBuf> {
        (safe_name(name) == name && !name.is_empty()).then(|| self.inbox.join(name)).filter(|p| p.is_file())
    }

    /// File arrivati dall'ultima volta (per il registro).
    pub fn new_arrivals(&self) -> Vec<String> {
        let now: HashSet<String> = self.inbox().into_iter().map(|f| f.name).collect();
        let mut seen = lock(&self.seen);
        let fresh = match seen.as_ref() {
            Some(old) => now.difference(old).cloned().collect(),
            None => Vec::new(),
        };
        *seen = Some(now);
        fresh
    }

    pub fn jobs(&self) -> Vec<SendJob> {
        lock(&self.jobs).clone()
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut SendJob)) -> Option<SendJob> {
        let mut jobs = lock(&self.jobs);
        let j = jobs.iter_mut().find(|j| j.id == id)?;
        f(j);
        Some(j.clone())
    }

    /// Mette in coda l'invio di un file e restituisce subito.
    pub fn enqueue(self: &Arc<Self>, client: &str, to: &str, file: &str, data: Vec<u8>) -> Result<SendJob, String> {
        let addr = sdp::parse_address(to).ok_or_else(|| lanusb_core::tr!("indirizzo Bluetooth non valido", "invalid Bluetooth address").to_string())?;
        if data.len() > MAX_SEND {
            return Err(lanusb_core::tr!("file troppo grande per il Bluetooth (massimo 512 MB)", "file too large for Bluetooth (512 MB max)").into());
        }
        let file = safe_name(file);
        let file = if file.is_empty() { "file".to_string() } else { file };
        let to_name = lock(&self.known).iter().find(|d| sdp::parse_address(&d.address) == Some(addr)).map(|d| d.name.clone()).unwrap_or_else(|| sdp::format_address(addr));
        let job = SendJob {
            id: format!("bt-{}", self.next.fetch_add(1, Ordering::SeqCst)),
            client: client.to_string(),
            to: sdp::format_address(addr),
            to_name,
            file: file.clone(),
            size: data.len() as u64,
            sent: 0,
            state: "queued",
            error: None,
            at: now_secs(),
        };
        {
            let mut jobs = lock(&self.jobs);
            jobs.push(job.clone());
            // Si dimenticano i più vecchi già conclusi.
            while jobs.len() > KEEP_JOBS {
                match jobs.iter().position(|j| j.state == "done" || j.state == "failed") {
                    Some(i) => {
                        jobs.remove(i);
                    }
                    None => break,
                }
            }
        }
        tracing::info!("Bluetooth: {client} invia «{file}» ({} byte) a {}", data.len(), job.to);
        let me = self.clone();
        let id = job.id.clone();
        std::thread::Builder::new()
            .name("lanusb-bt-invio".into())
            .spawn(move || {
                let _turn = lock(&me.radio_turn);
                me.update(&id, |j| j.state = "sending");
                let mime = mime_of(&file);
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| send(addr, &file, mime, &data, &|n| {
                    me.update(&id, |j| j.sent = n);
                })))
                .unwrap_or_else(|_| Err(lanusb_core::tr!("errore interno durante l'invio", "internal error while sending").into()));
                let done = me.update(&id, |j| match &r {
                    Ok(()) => {
                        j.state = "done";
                        j.sent = j.size;
                    }
                    Err(e) => {
                        j.state = "failed";
                        j.error = Some(e.clone());
                    }
                });
                match &r {
                    Ok(()) => tracing::info!("Bluetooth: «{file}» inviato"),
                    Err(e) => tracing::warn!("Bluetooth: invio di «{file}» non riuscito: {e}"),
                }
                if let (Some(j), Some(f)) = (done, lock(&me.on_done).clone()) {
                    f(&j);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(job)
    }
}

fn send(addr: u64, name: &str, mime: Option<&str>, data: &[u8], progress: &dyn Fn(u64)) -> Result<(), String> {
    let link = |e: std::io::Error| lanusb_core::tr!(format!("collegamento Bluetooth non riuscito ({e}): il dispositivo è acceso, vicino e con il Bluetooth attivo?"), format!("Bluetooth connection failed ({e}): is the device on, nearby and with Bluetooth enabled?"));
    #[cfg(target_os = "linux")]
    {
        let mut s = linux::connect_opp(addr).map_err(link)?;
        obex::push(&mut s, name, mime, data, progress)
    }
    #[cfg(windows)]
    {
        let mut s = win::connect_opp(addr).map_err(link)?;
        obex::push(&mut s, name, mime, data, progress)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = (addr, name, mime, data, progress, link);
        Err(lanusb_core::tr!("Bluetooth non ancora supportato su questo sistema", "Bluetooth not yet supported on this system").into())
    }
}

/// Nome di file senza cartelle né caratteri vietati su Windows.
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let s: String = base.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    s.chars().take(200).collect()
}

/// Salva un file ricevuto senza sovrascrivere quelli che ci sono.
pub fn save_received(dir: &Path, name: &str, data: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let clean = safe_name(name);
    let clean = if clean.is_empty() { "file".to_string() } else { clean };
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (clean.clone(), String::new()),
    };
    let mut path = dir.join(&clean);
    let mut n = 1;
    while path.exists() {
        n += 1;
        path = dir.join(format!("{stem} ({n}){ext}"));
    }
    std::fs::write(&path, data)?;
    tracing::info!("Bluetooth: ricevuto «{}» ({} byte)", path.file_name().unwrap_or_default().to_string_lossy(), data.len());
    Ok(path)
}

fn mime_of(name: &str) -> Option<&'static str> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())?;
    Some(match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "heic" => "image/heic",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "vcf" => "text/x-vcard",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        "zip" => "application/zip",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_unique() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\x\\a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_name(".."), "");
        let d = tempfile::tempdir().unwrap();
        let a = save_received(d.path(), "foto.jpg", b"1").unwrap();
        let b = save_received(d.path(), "foto.jpg", b"2").unwrap();
        assert_eq!(a.file_name().unwrap(), "foto.jpg");
        assert_eq!(b.file_name().unwrap(), "foto (2).jpg");
        let bt = Bluetooth::new(d.path());
        assert!(bt.inbox_file("../x").is_none());
    }

    #[test]
    fn bad_address_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let bt = Bluetooth::new(d.path());
        assert!(bt.enqueue("pc1", "nope", "a.txt", vec![1]).is_err());
    }
}
