//! AutoShare Wi‑Fi / internet: la connessione del server (di solito il
//! Wi‑Fi, USB o interno) per tutte le postazioni collegate via LAN, anche se
//! la LAN non ha internet. I client possono anche scegliere la rete Wi‑Fi
//! del server.
//!
//! Come: un proxy HTTP/SOCKS5 sul server (porta 7345, solo postazioni
//! abbinate) e, sulle postazioni, il proxy di sistema impostato con un
//! clic. Non cambia indirizzi né instradamento della LAN, quindi non
//! disturba la rete esistente; i programmi che ignorano il proxy di sistema
//! possono usare a mano lo stesso indirizzo (HTTP o SOCKS5).

pub mod proxy;
pub mod sysproxy;
pub mod wifi;

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PORT: u16 = lanusb_core::INTERNET_PORT;

static CUR_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(PORT);

/// Porta del proxy (scelta nelle impostazioni del server).
pub fn port() -> u16 {
    CUR_PORT.load(Ordering::Relaxed)
}

pub fn set_port(p: u16) {
    CUR_PORT.store(p, Ordering::Relaxed);
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Settings {
    /// Condividi la connessione anche senza una scheda Wi‑Fi USB in
    /// AutoShare (Wi‑Fi interno o cavo del server).
    share_internal: bool,
}

pub struct Sharing {
    path: PathBuf,
    share_internal: AtomicBool,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub stats: Arc<proxy::Stats>,
    error: Mutex<Option<String>>,
    online: Mutex<Option<(Instant, bool)>>,
    networks: Mutex<Vec<wifi::Network>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Sharing {
    pub fn new(data_dir: &Path) -> Arc<Self> {
        let path = data_dir.join("rete.json");
        let s: Settings = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Arc::new(Sharing {
            path,
            share_internal: AtomicBool::new(s.share_internal),
            task: Mutex::new(None),
            stats: Arc::default(),
            error: Mutex::new(None),
            online: Mutex::new(None),
            networks: Mutex::new(Vec::new()),
        })
    }

    pub fn share_internal(&self) -> bool {
        self.share_internal.load(Ordering::Relaxed)
    }

    pub fn set_share_internal(&self, on: bool) -> std::io::Result<()> {
        self.share_internal.store(on, Ordering::Relaxed);
        std::fs::write(&self.path, serde_json::to_vec_pretty(&Settings { share_internal: on }).unwrap_or_default())
    }

    pub fn running(&self) -> bool {
        lock(&self.task).as_ref().is_some_and(|t| !t.is_finished())
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.error).clone()
    }

    /// Accende o spegne il proxy.
    pub async fn set_active(&self, on: bool, allowed: proxy::Allowed) {
        if !on {
            if let Some(t) = lock(&self.task).take() {
                t.abort();
                tracing::info!("internet condiviso: spento");
            }
            return;
        }
        if self.running() {
            return;
        }
        let port = port();
        match tokio::net::TcpListener::bind(("0.0.0.0", port)).await {
            Ok(l) => {
                *lock(&self.error) = None;
                tracing::info!("internet condiviso: proxy sulla porta {port}");
                *lock(&self.task) = Some(tokio::spawn(proxy::serve(l, allowed, self.stats.clone())));
            }
            Err(e) => {
                let msg = lanusb_core::tr!(format!("porta {port} non disponibile: {e}"), format!("port {port} not available: {e}"));
                if lock(&self.error).as_deref() != Some(msg.as_str()) {
                    tracing::warn!("internet condiviso: {msg}");
                }
                *lock(&self.error) = Some(msg);
            }
        }
    }

    /// Il server raggiunge internet? (risposta ricordata per 15 s)
    pub fn online(&self) -> bool {
        if let Some((t, v)) = *lock(&self.online) {
            if t.elapsed() < Duration::from_secs(15) {
                return v;
            }
        }
        let v = internet_reachable();
        *lock(&self.online) = Some((Instant::now(), v));
        v
    }

    pub fn networks(&self, rescan: bool) -> Result<Vec<wifi::Network>, String> {
        let cached = lock(&self.networks).clone();
        if !rescan && !cached.is_empty() {
            return Ok(cached);
        }
        let v = wifi::networks(rescan)?;
        *lock(&self.networks) = v.clone();
        Ok(v)
    }

    pub fn forget_networks(&self) {
        lock(&self.networks).clear();
        *lock(&self.online) = None;
    }
}

/// Uscita verso internet dal server (due indirizzi pubblici noti).
pub fn internet_reachable() -> bool {
    let t = Duration::from_secs(2);
    ["1.1.1.1:443", "8.8.8.8:53", "9.9.9.9:443"].iter().filter_map(|a| a.parse::<std::net::SocketAddr>().ok()).any(|a| std::net::TcpStream::connect_timeout(&a, t).is_ok())
}

/// Indirizzo con cui le postazioni raggiungono il server su questa rete.
pub fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_link_local() || v.is_loopback(),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80,
    }
}
