//! Streaming di giochi (Sunshine, Apollo, Parsec, Steam Remote Play...):
//! i preferiti segnati «solo durante lo streaming» si collegano quando
//! inizia una sessione e si rilasciano quando finisce, così il volante o
//! il controller restano liberi per gli altri il resto del tempo.
//!
//! Una sessione è attiva se:
//!
//! * l'utente (o il programma di streaming) l'ha segnalata con
//!   `lanusb stream on` (Sunshine e Apollo: «comandi di preparazione»
//!   dell'app, Playnite: script di avvio del gioco), fino a `lanusb stream
//!   off` o alla scadenza indicata;
//! * oppure Sunshine, Apollo o un loro derivato sta trasmettendo: aprono
//!   la porta UDP del video (porta base + 9, di solito 47998) solo per la
//!   durata delle sessioni.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Porta base predefinita di Sunshine e derivati (Apollo, Vibeshine...).
pub const SUNSHINE_BASE_PORT: u16 = 47989;
/// Il video viaggia sulla porta base + 9.
const VIDEO_OFFSET: u16 = 9;

/// Segnalazione manuale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manual {
    #[serde(default)]
    pub provider: String,
    /// Secondi dall'epoca Unix; `None` = fino a `lanusb stream off`.
    #[serde(default)]
    pub until: Option<u64>,
}

/// Stato attuale dello streaming.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    pub active: bool,
    /// Chi lo dice: "sunshine" (rilevato) o il programma indicato.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Rilevato da solo (non segnalato).
    pub detected: bool,
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("stream.json")
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// `lanusb stream on`: `minutes` = scadenza (contro le sessioni chiuse male).
pub fn set_manual(provider: &str, minutes: Option<u64>) -> std::io::Result<()> {
    set_manual_at(&file(), provider, minutes)
}

fn set_manual_at(p: &Path, provider: &str, minutes: Option<u64>) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let m = Manual { provider: provider.trim().to_string(), until: minutes.map(|m| now() + m * 60) };
    std::fs::write(p, serde_json::to_vec_pretty(&m).unwrap_or_default())
}

/// `lanusb stream off`.
pub fn clear_manual() {
    let _ = std::fs::remove_file(file());
}

fn manual_at(p: &Path) -> Option<Manual> {
    let m: Manual = serde_json::from_slice(&std::fs::read(p).ok()?).ok()?;
    if m.until.is_some_and(|u| u <= now()) {
        let _ = std::fs::remove_file(p);
        return None;
    }
    Some(m)
}

/// Sessione di streaming in corso, segnalata o rilevata.
pub fn status() -> Status {
    if let Some(m) = manual_at(&file()) {
        return Status { active: true, provider: Some(if m.provider.is_empty() { "manual".into() } else { m.provider }), detected: false };
    }
    if sunshine_streaming() {
        return Status { active: true, provider: Some("sunshine".into()), detected: true };
    }
    Status { active: false, provider: None, detected: false }
}

/// Porte del video di Sunshine e derivati: quella predefinita e quella
/// scritta nei loro file di configurazione (`port = ...`).
pub fn sunshine_video_ports() -> Vec<u16> {
    let mut ports = vec![SUNSHINE_BASE_PORT + VIDEO_OFFSET];
    for f in config_files() {
        if let Some(p) = std::fs::read_to_string(&f).ok().and_then(|t| base_port(&t)) {
            if let Some(v) = p.checked_add(VIDEO_OFFSET) {
                if !ports.contains(&v) {
                    ports.push(v);
                }
            }
        }
    }
    ports
}

fn config_files() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if cfg!(windows) {
        for base in [std::env::var_os("ProgramFiles"), std::env::var_os("ProgramFiles(x86)")].into_iter().flatten() {
            for app in ["Sunshine", "Apollo", "Vibeshine", "Vibepollo"] {
                v.push(PathBuf::from(&base).join(app).join("config").join("sunshine.conf"));
            }
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        for app in ["sunshine", "apollo"] {
            v.push(PathBuf::from(&home).join(".config").join(app).join("sunshine.conf"));
        }
    }
    v
}

/// `port = 48010` (spazi e commenti ammessi).
fn base_port(conf: &str) -> Option<u16> {
    conf.lines().find_map(|l| {
        let l = l.split('#').next()?.trim();
        let (k, v) = l.split_once('=')?;
        (k.trim() == "port").then(|| v.trim().parse().ok()).flatten()
    })
}

fn sunshine_streaming() -> bool {
    let ports = sunshine_video_ports();
    udp_ports_bound().iter().any(|p| ports.contains(p))
}

/// Porte UDP aperte su questo PC (IPv4 e IPv6).
#[cfg(target_os = "linux")]
fn udp_ports_bound() -> Vec<u16> {
    let mut v = Vec::new();
    for f in ["/proc/net/udp", "/proc/net/udp6"] {
        if let Ok(t) = std::fs::read_to_string(f) {
            v.extend(parse_proc_udp(&t));
        }
    }
    v
}

/// Righe di `/proc/net/udp`: `sl local_address rem_address ...`, la porta
/// locale in esadecimale dopo i due punti.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_proc_udp(t: &str) -> Vec<u16> {
    t.lines()
        .skip(1)
        .filter_map(|l| l.split_whitespace().nth(1))
        .filter_map(|a| a.rsplit_once(':'))
        .filter_map(|(_, p)| u16::from_str_radix(p, 16).ok())
        .collect()
}

#[cfg(windows)]
fn udp_ports_bound() -> Vec<u16> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{GetExtendedUdpTable, MIB_UDP6TABLE, MIB_UDPTABLE, UDP_TABLE_BASIC};
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    let mut out = Vec::new();
    for af in [AF_INET, AF_INET6] {
        let mut size: u32 = 0;
        // SAFETY: prima chiamata con buffer nullo per la dimensione, poi con
        // un buffer di quella dimensione; le righe si leggono entro il buffer.
        unsafe {
            GetExtendedUdpTable(std::ptr::null_mut(), &mut size, 0, af as u32, UDP_TABLE_BASIC, 0);
            if size == 0 {
                continue;
            }
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            if GetExtendedUdpTable(buf.as_mut_ptr().cast(), &mut size, 0, af as u32, UDP_TABLE_BASIC, 0) != 0 {
                continue;
            }
            let port = |raw: u32| u16::from_be(raw as u16);
            if af == AF_INET {
                let t = &*(buf.as_ptr() as *const MIB_UDPTABLE);
                let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
                out.extend(rows.iter().map(|r| port(r.dwLocalPort)));
            } else {
                let t = &*(buf.as_ptr() as *const MIB_UDP6TABLE);
                let rows = std::slice::from_raw_parts(t.table.as_ptr(), t.dwNumEntries as usize);
                out.extend(rows.iter().map(|r| port(r.dwLocalPort)));
            }
        }
    }
    out
}

#[cfg(not(any(windows, target_os = "linux")))]
fn udp_ports_bound() -> Vec<u16> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_signal_and_expiry() {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join("stream.json");
        assert_eq!(manual_at(&p), None);
        set_manual_at(&p, "apollo", None).unwrap();
        assert_eq!(manual_at(&p).unwrap().provider, "apollo");
        std::fs::write(&p, br#"{"provider":"parsec","until":1}"#).unwrap();
        assert_eq!(manual_at(&p), None, "scaduta");
        assert!(!p.exists());
    }

    #[test]
    fn config_port() {
        assert_eq!(base_port("# port = 1\nlog = x\n port = 48010 # nota\n"), Some(48010));
        assert_eq!(base_port("min_log_level = info"), None);
    }

    #[test]
    fn proc_udp_lines() {
        let t = "  sl  local_address rem_address   st tx_queue rx_queue\n  12: 00000000:BB7E 00000000:0000 07 00000000:00000000\n  13: 0100007F:14E9 00000000:0000 07 00000000:00000000\n";
        assert_eq!(parse_proc_udp(t), vec![47998, 5353]);
    }

    #[test]
    fn sees_a_bound_port() {
        // Una porta aperta da questa prova compare nell'elenco del sistema.
        let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let p = s.local_addr().unwrap().port();
        if cfg!(any(windows, target_os = "linux")) {
            assert!(udp_ports_bound().contains(&p));
        }
    }
}
