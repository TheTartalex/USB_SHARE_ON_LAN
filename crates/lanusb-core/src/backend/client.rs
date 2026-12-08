//! Lato postazione: collega/scollega un dispositivo remoto.
//!
//! Windows: usbip-win2 (`usbip.exe`). Linux/Debian: `usbip` del pacchetto
//! omonimo (modulo `vhci-hcd`). La riga di comando è la stessa.

use super::{run, BackendError, Result};

/// Collegamento attivo di un dispositivo remoto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPort {
    pub port: u32,
    pub host: String,
    pub busid: String,
}

pub trait ClientBackend: Send + Sync {
    fn attach(&self, host: &str, busid: &str) -> Result<ImportedPort>;
    fn detach(&self, port: u32) -> Result<()>;
    fn ports(&self) -> Result<Vec<ImportedPort>>;
}

pub struct UsbipClient {
    exe: String,
}

impl Default for UsbipClient {
    fn default() -> Self {
        Self { exe: if cfg!(windows) { "usbip.exe".into() } else { "usbip".into() } }
    }
}

impl UsbipClient {
    pub fn with_exe(exe: impl Into<String>) -> Self {
        Self { exe: exe.into() }
    }
}

impl ClientBackend for UsbipClient {
    fn attach(&self, host: &str, busid: &str) -> Result<ImportedPort> {
        // Già collegato (es. dopo un riavvio del programma): riusa la porta.
        if let Some(p) = self.ports()?.into_iter().find(|p| p.host == host && p.busid == busid) {
            return Ok(p);
        }
        run(&self.exe, &["attach", "-r", host, "-b", busid])?;
        self.ports()?
            .into_iter()
            .find(|p| p.host == host && p.busid == busid)
            .ok_or_else(|| BackendError::Parse { cmd: "usbip port".into(), detail: crate::tr!(format!("collegamento a {host}/{busid} non trovato dopo attach"), format!("connection to {host}/{busid} not found after attach")) })
    }

    fn detach(&self, port: u32) -> Result<()> {
        run(&self.exe, &["detach", "-p", &port.to_string()]).map(drop)
    }

    fn ports(&self) -> Result<Vec<ImportedPort>> {
        Ok(parse_ports(&run(&self.exe, &["port"])?))
    }
}

/// Interpreta `usbip port`: righe `Port NN: ...` seguite da una riga che
/// contiene `usbip://host:3240/busid`.
pub fn parse_ports(out: &str) -> Vec<ImportedPort> {
    let mut res = Vec::new();
    let mut current: Option<u32> = None;
    for line in out.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("Port ") {
            current = rest.split(':').next().and_then(|n| n.trim().parse().ok());
            continue;
        }
        if let (Some(port), Some(idx)) = (current, l.find("usbip://")) {
            let url = l[idx + "usbip://".len()..].split_whitespace().next().unwrap_or("");
            if let Some((hostport, busid)) = url.split_once('/') {
                let host = match hostport.rsplit_once(':') {
                    Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => h,
                    _ => hostport,
                };
                let host = host.trim_start_matches('[').trim_end_matches(']');
                res.push(ImportedPort { port, host: host.to_string(), busid: busid.to_string() });
                current = None;
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_linux_usbip_port() {
        let out = "Imported USB devices\n====================\nPort 00: <Port in Use> at High Speed(480Mbps)\n       Seiko Epson Corp. : unknown product (04b8:012c)\n       3-1 -> usbip://192.168.1.10:3240/1-4\n           -> remote bus/dev 001/004\nPort 08: <Port in Use> at Super Speed(5000Mbps)\n       unknown vendor : unknown product (046d:085e)\n       4-1 -> usbip://pc-stampa:3240/2-1.3\n           -> remote bus/dev 002/005\n";
        let p = parse_ports(out);
        assert_eq!(
            p,
            vec![
                ImportedPort { port: 0, host: "192.168.1.10".into(), busid: "1-4".into() },
                ImportedPort { port: 8, host: "pc-stampa".into(), busid: "2-1.3".into() },
            ]
        );
    }

    #[test]
    fn parses_ipv6_and_empty() {
        assert!(parse_ports("Imported USB devices\n====================\n").is_empty());
        let p = parse_ports("Port 01: device in use\n  1-1 -> usbip://[fe80::1]:3240/1-4\n");
        assert_eq!(p[0].host, "fe80::1");
    }
}
