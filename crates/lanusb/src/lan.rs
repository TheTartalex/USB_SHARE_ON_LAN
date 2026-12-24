//! Rete locale: prova di velocità e ritardo verso il server, e accensione a
//! distanza (Wake on LAN) del server e degli altri PC. Dalla 0.4.4.

use crate::client::ApiClient;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ------------------------------------------------------------ accensione

/// Indirizzo fisico di una scheda di rete vera, con il suo indirizzo IPv4 e
/// la rete a cui parla (per il pacchetto di accensione).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub name: String,
    pub mac: String,
    pub ip: String,
    pub prefix: u8,
}

/// Schede che non servono ad accendere un PC: macchine virtuali, contenitori, VPN.
fn is_virtual(name: &str) -> bool {
    let n = name.to_lowercase();
    ["docker", "veth", "br-", "virbr", "vmnet", "vbox", "virtual", "vethernet", "hyper-v", "wg", "tun", "tap", "tailscale", "zerotier", "loopback", "bluetooth", "awdl", "utun", "llw"].iter().any(|v| n.contains(v))
}

pub fn cards() -> Vec<Card> {
    let nets = sysinfo::Networks::new_with_refreshed_list();
    let mut v: Vec<Card> = nets
        .iter()
        .filter(|(n, _)| !is_virtual(n))
        .filter_map(|(n, d)| {
            let mac = d.mac_address();
            if mac.is_unspecified() {
                return None;
            }
            let (ip, prefix) = d.ip_networks().iter().find_map(|i| match i.addr {
                IpAddr::V4(a) if !a.is_loopback() && !a.is_link_local() => Some((a, i.prefix)),
                _ => None,
            })?;
            Some(Card { name: n.clone(), mac: mac.to_string().to_uppercase(), ip: ip.to_string(), prefix })
        })
        .collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

pub fn macs() -> Vec<String> {
    let mut v: Vec<String> = cards().into_iter().map(|c| c.mac).collect();
    v.dedup();
    v.truncate(4);
    v
}

pub fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | '-' | '.' | ' ')).collect();
    if hex.len() != 12 || !hex.is_ascii() {
        return None;
    }
    let mut m = [0u8; 6];
    for (i, b) in m.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    (m != [0; 6] && m != [0xFF; 6]).then_some(m)
}

/// Sei FF e sedici volte l'indirizzo della scheda.
pub fn magic_packet(mac: [u8; 6]) -> Vec<u8> {
    let mut p = vec![0xFF; 6];
    for _ in 0..16 {
        p.extend(mac);
    }
    p
}

fn broadcast(ip: Ipv4Addr, prefix: u8) -> Ipv4Addr {
    let mask = u32::MAX.checked_shl(32 - u32::from(prefix.min(32))).unwrap_or(0);
    Ipv4Addr::from(u32::from(ip) | !mask)
}

/// Manda il pacchetto di accensione da ogni scheda di questo PC. Restituisce
/// quanti ne sono partiti.
pub fn wake(macs: &[String]) -> std::io::Result<usize> {
    let mut to: Vec<(Ipv4Addr, SocketAddr)> = vec![(Ipv4Addr::UNSPECIFIED, SocketAddr::from((Ipv4Addr::BROADCAST, 9)))];
    for c in cards() {
        if let Ok(ip) = c.ip.parse::<Ipv4Addr>() {
            to.push((ip, SocketAddr::from((broadcast(ip, c.prefix), 9))));
            to.push((ip, SocketAddr::from((broadcast(ip, c.prefix), 7))));
        }
    }
    let mut sent = 0;
    let mut last = None;
    for m in macs.iter().filter_map(|m| parse_mac(m)) {
        let p = magic_packet(m);
        for (from, dst) in &to {
            let r = UdpSocket::bind((*from, 0)).and_then(|s| {
                s.set_broadcast(true)?;
                // Due volte: è UDP, uno si può perdere.
                s.send_to(&p, dst)?;
                s.send_to(&p, dst)
            });
            match r {
                Ok(_) => sent += 1,
                Err(e) => last = Some(e),
            }
        }
    }
    match (sent, last) {
        (0, Some(e)) => Err(e),
        (0, None) => Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, lanusb_core::tr!("indirizzo della scheda di rete non conosciuto", "network card address not known"))),
        (n, _) => Ok(n),
    }
}

/// Indirizzi fisici conosciuti: nome (o identificativo) → schede.
pub struct MacBook {
    path: std::path::PathBuf,
    map: Mutex<BTreeMap<String, Vec<String>>>,
}

impl MacBook {
    pub fn open(path: &Path) -> Self {
        let map = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path: path.into(), map: Mutex::new(map) }
    }

    pub fn get(&self, who: &str) -> Vec<String> {
        self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&who.to_lowercase()).cloned().unwrap_or_default()
    }

    pub fn learn(&self, who: &str, macs: &[String]) {
        let macs: Vec<String> = macs.iter().filter(|m| parse_mac(m).is_some()).take(4).cloned().collect();
        if macs.is_empty() {
            return;
        }
        let mut g = self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // Un PC a cui si sposta il dispositivo di rete ricomincia da capo.
        if g.len() > 500 || g.insert(who.to_lowercase(), macs.clone()).as_ref() == Some(&macs) {
            return;
        }
        let _ = self.path.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(&self.path, serde_json::to_vec_pretty(&*g).unwrap_or_default());
    }
}

// ------------------------------------------------------------ prova della rete

/// Dati per la prova: non si comprimono (altrimenti la velocità è finta).
pub struct Noise(u64);

impl Default for Noise {
    fn default() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }
}

impl Noise {
    pub fn chunk(&mut self, len: usize) -> bytes::Bytes {
        let mut v = Vec::with_capacity(len + 8);
        while v.len() < len {
            // xorshift64: basta che non sia comprimibile.
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            v.extend_from_slice(&self.0.to_le_bytes());
        }
        v.truncate(len);
        v.into()
    }
}

/// Collegamento usato per arrivare al server.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    /// `wired`, `wifi` o vuoto se non si sa.
    pub kind: String,
    /// Velocità dichiarata dalla scheda, in Mbit/s.
    pub mbit: Option<u32>,
    /// Forza del segnale Wi‑Fi (0–100).
    pub signal: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ping {
    pub sent: u32,
    pub lost: u32,
    /// Millisecondi.
    pub min: f64,
    pub median: f64,
    /// Il 95% delle risposte arriva entro.
    pub p95: f64,
    pub jitter: f64,
}

pub fn ping_stats(sent: u32, mut ms: Vec<f64>) -> Ping {
    if ms.is_empty() {
        return Ping { sent, lost: sent, ..Ping::default() };
    }
    let jitter = if ms.len() > 1 { ms.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f64>() / (ms.len() - 1) as f64 } else { 0.0 };
    ms.sort_by(f64::total_cmp);
    let at = |f: f64| ms[((ms.len() - 1) as f64 * f).round() as usize];
    Ping { sent, lost: sent - ms.len() as u32, min: ms[0], median: at(0.5), p95: at(0.95), jitter }
}

/// Andata e ritorno verso il server, una ogni 20 ms.
pub async fn ping(api: &ApiClient, n: u32) -> Ping {
    // Le prime aprono il collegamento: non contano.
    for _ in 0..3 {
        let _ = api.probe_ping().await;
    }
    let mut ms = Vec::new();
    for _ in 0..n {
        let t = Instant::now();
        if api.probe_ping().await.is_ok() {
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    ping_stats(n, ms)
}

/// Mbit/s in ricezione, su 4 collegamenti insieme per `secs` secondi. Il
/// primo mezzo secondo (avvio di TCP) non conta.
pub async fn down(api: &ApiClient, secs: f64) -> anyhow::Result<f64> {
    use futures_util::StreamExt;
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let r = api.probe_down().await?;
        let c = count.clone();
        tasks.push(tokio::spawn(async move {
            let mut s = r.bytes_stream();
            while let Some(Ok(b)) = s.next().await {
                c.fetch_add(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
            }
        }));
    }
    let v = measure(&count, secs).await;
    tasks.iter().for_each(tokio::task::JoinHandle::abort);
    Ok(v)
}

/// Mbit/s in invio.
pub async fn up(api: &ApiClient, secs: f64) -> anyhow::Result<f64> {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut tasks = Vec::new();
    for _ in 0..4 {
        let (c, st) = (count.clone(), stop.clone());
        let body = futures_util::stream::unfold(Noise::default(), move |mut n| {
            let (c, st) = (c.clone(), st.clone());
            async move {
                if st.load(std::sync::atomic::Ordering::Relaxed) {
                    return None;
                }
                let b = n.chunk(256 << 10);
                c.fetch_add(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
                Some((Ok::<_, std::io::Error>(b), n))
            }
        });
        let api = api.clone();
        tasks.push(tokio::spawn(async move { api.probe_up(reqwest::Body::wrap_stream(body)).await }));
    }
    let v = measure(&count, secs).await;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut failed = None;
    for t in tasks {
        if let Ok(Ok(Err(e))) = tokio::time::timeout(Duration::from_secs(3), t).await {
            failed = Some(e);
        }
    }
    match failed {
        Some(e) if v < 0.1 => Err(e),
        _ => Ok(v),
    }
}

async fn measure(count: &std::sync::atomic::AtomicU64, secs: f64) -> f64 {
    let get = || count.load(std::sync::atomic::Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (a, t) = (get(), Instant::now());
    tokio::time::sleep(Duration::from_secs_f64(secs)).await;
    (get() - a) as f64 * 8.0 / 1e6 / t.elapsed().as_secs_f64()
}

/// Con che scheda si arriva a `host` e a che velocità è collegata.
pub fn link_to(host: IpAddr) -> Link {
    let Some(local) = UdpSocket::bind((if host.is_ipv4() { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V6(std::net::Ipv6Addr::UNSPECIFIED) }, 0)).and_then(|s| s.connect((host, 9)).and_then(|()| s.local_addr())).ok().map(|a| a.ip()) else { return Link::default() };
    if local.is_loopback() {
        return Link::default();
    }
    #[cfg(windows)]
    {
        let script = format!(
            "$ErrorActionPreference='Stop'; $a = Get-NetIPAddress -IPAddress '{local}' | Select-Object -First 1; $n = Get-NetAdapter -InterfaceIndex $a.InterfaceIndex; \"kind=$([int]$n.InterfaceType)\"; \"speed=$($n.ReceiveLinkSpeed)\"; $s = netsh wlan show interfaces | Select-String -Pattern ':\\s*(\\d+)%' | Select-Object -First 1; if ($s) {{ \"signal=$($s.Matches[0].Groups[1].Value)\" }}"
        );
        let out = lanusb_core::backend::run_limited("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script], 15).unwrap_or_default();
        parse_link(&out)
    }
    #[cfg(not(windows))]
    {
        let Some(name) = if_addrs::get_if_addrs().unwrap_or_default().into_iter().find(|i| i.ip() == local).map(|i| i.name) else { return Link::default() };
        let dir = Path::new("/sys/class/net").join(&name);
        if !dir.exists() {
            return Link::default();
        }
        let wifi = dir.join("wireless").exists() || dir.join("phy80211").exists();
        let mbit = std::fs::read_to_string(dir.join("speed")).ok().and_then(|s| s.trim().parse::<i64>().ok()).filter(|v| *v > 0).map(|v| v as u32);
        // /proc/net/wireless: qualità su 70.
        let signal = wifi
            .then(|| std::fs::read_to_string("/proc/net/wireless").ok())
            .flatten()
            .and_then(|t| t.lines().find_map(|l| l.trim().strip_prefix(&format!("{name}:")).and_then(|r| r.split_whitespace().nth(1)?.trim_end_matches('.').parse::<f64>().ok())))
            .map(|q| (q / 70.0 * 100.0).clamp(0.0, 100.0) as u8);
        // Una scheda virtuale non dice niente di utile.
        let real = wifi || dir.join("device").exists();
        Link { kind: if wifi { "wifi" } else if real { "wired" } else { "" }.into(), mbit, signal }
    }
}

/// Tipo 71 = Wi‑Fi, 6 = Ethernet; velocità in bit al secondo.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse_link(out: &str) -> Link {
    let get = |k: &str| out.lines().find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('=')).map(str::trim);
    let kind = match get("kind") {
        Some("71") => "wifi",
        Some("6") => "wired",
        _ => "",
    };
    Link { kind: kind.into(), mbit: get("speed").and_then(|v| v.parse::<u64>().ok()).filter(|v| *v > 0).map(|v| (v / 1_000_000) as u32), signal: if kind == "wifi" { get("signal").and_then(|v| v.parse().ok()) } else { None } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_packet() {
        let m = parse_mac("aa-BB:cc.01 02:03").unwrap();
        assert_eq!(m, [0xAA, 0xBB, 0xCC, 1, 2, 3]);
        assert!(parse_mac("00:00:00:00:00:00").is_none() && parse_mac("AA:BB").is_none() && parse_mac("é1234567890").is_none());
        let p = magic_packet(m);
        assert_eq!((p.len(), &p[..6], &p[96..]), (102, &[0xFF; 6][..], &m[..]));
        assert_eq!(broadcast(Ipv4Addr::new(192, 0, 2, 17), 24), Ipv4Addr::new(192, 0, 2, 255));
        assert_eq!(broadcast(Ipv4Addr::new(10, 1, 2, 3), 8), Ipv4Addr::new(10, 255, 255, 255));
        assert!(wake(&["niente".into()]).is_err());
    }

    #[test]
    fn remembers_macs() {
        let d = tempfile::tempdir().unwrap();
        let b = MacBook::open(&d.path().join("schede.json"));
        b.learn("BANCO-1", &["AA:BB:CC:00:11:22".into(), "rotto".into()]);
        b.learn("X", &["rotto".into()]);
        let b = MacBook::open(&d.path().join("schede.json"));
        assert_eq!(b.get("banco-1"), ["AA:BB:CC:00:11:22"]);
        assert!(b.get("x").is_empty());
    }

    #[test]
    fn numbers() {
        let p = ping_stats(5, vec![1.0, 3.0, 1.0, 2.0]);
        assert_eq!((p.lost, p.min, p.median, p.p95), (1, 1.0, 2.0, 3.0));
        assert!((p.jitter - 5.0 / 3.0).abs() < 1e-9);
        assert_eq!(ping_stats(4, vec![]).lost, 4);
        let l = parse_link("kind=71\r\nspeed=866700000\r\nsignal=87\r\n");
        assert_eq!((l.kind.as_str(), l.mbit, l.signal), ("wifi", Some(866), Some(87)));
        assert_eq!(parse_link("kind=6\nspeed=1000000000\nsignal=50").signal, None);
        assert_eq!(parse_link(""), Link::default());
        let (a, b) = { let mut n = Noise::default(); (n.chunk(1001), n.chunk(1001)) };
        assert!(a.len() == 1001 && a != b);
    }
}
