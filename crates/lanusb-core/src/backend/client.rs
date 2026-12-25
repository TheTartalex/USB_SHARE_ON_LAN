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
    /// Porta TCP del server USB/IP (3240, o la porta locale del tunnel).
    pub tcp_port: u16,
    pub busid: String,
}

pub trait ClientBackend: Send + Sync {
    /// `tcp_port`: 3240 per il collegamento diretto, la porta locale per il
    /// tunnel cifrato.
    fn attach(&self, host: &str, tcp_port: u16, busid: &str) -> Result<ImportedPort>;
    fn detach(&self, port: u32) -> Result<()>;
    fn ports(&self) -> Result<Vec<ImportedPort>>;
}

/// Con `exe` vuoto il programma si cerca a ogni comando (su Windows
/// usbip-win2 può essere installato mentre LanUSB è già avviato, e non è
/// nel PATH).
#[derive(Default)]
pub struct UsbipClient {
    exe: String,
}

impl UsbipClient {
    pub fn with_exe(exe: impl Into<String>) -> Self {
        Self { exe: exe.into() }
    }

    fn exe(&self) -> String {
        if !self.exe.is_empty() {
            return self.exe.clone();
        }
        if cfg!(windows) {
            crate::system_changes::usbip_win2_exe().to_string_lossy().into_owned()
        } else {
            "usbip".into()
        }
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let exe = self.exe();
        match run(&exe, args) {
            Err(BackendError::Spawn { .. }) if cfg!(windows) && self.exe.is_empty() => {
                // usbip-win2 manca: lo si reinstalla dall'installer incluso in
                // LanUSB (al massimo una volta ogni 10 minuti) e si riprova.
                match repair_usbip_win2() {
                    Ok(()) => run(&crate::system_changes::usbip_win2_exe().to_string_lossy(), args).map_err(|e| match e {
                        BackendError::Spawn { .. } => missing_usbip_win2(""),
                        e => e,
                    }),
                    Err(why) => Err(missing_usbip_win2(&why)),
                }
            }
            r => r,
        }
    }
}

impl UsbipClient {
    /// `usbip attach` senza i tentativi automatici del driver di Windows
    /// (`--once`): se il collegamento non riesce riprova già LanUSB, con un
    /// tunnel nuovo; quelli del driver, in parallelo, trovavano la porta
    /// chiusa o il dispositivo occupato. Le versioni che non conoscono
    /// l'opzione la rifiutano: si ripete senza.
    fn attach_once(&self, args: &[&str]) -> Result<()> {
        if cfg!(windows) || !self.exe.is_empty() {
            let once: Vec<&str> = args.iter().copied().chain(["--once"]).collect();
            match self.run(&once) {
                Err(BackendError::Failed { stderr, .. }) if stderr.contains("once") => {}
                r => return r.map(drop),
            }
        }
        self.run(args).map(drop)
    }
}

fn missing_usbip_win2(why: &str) -> BackendError {
    let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
    BackendError::Unavailable(crate::tr!(
        format!("usbip-win2 non è installato su questo PC{why}: apri Diagnostica e premi «Installa» accanto a usbip-win2, poi riavvia il PC"),
        format!("usbip-win2 is not installed on this PC{why}: open Diagnostics and press “Install” next to usbip-win2, then restart the PC")
    ))
}

/// Reinstalla usbip-win2 dall'installer accanto a LanUSB (`deps`).
fn repair_usbip_win2() -> std::result::Result<(), String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    {
        let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if last.is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
            return Err(crate::tr!("riparazione già tentata da poco", "repair tried recently").into());
        }
        *last = Some(Instant::now());
    }
    let deps = std::env::current_exe().map_err(|e| e.to_string())?.parent().map(|d| d.join("deps")).ok_or("deps")?;
    if !deps.join("usbip-win2.exe").is_file() {
        return Err(crate::tr!("installer non incluso in questa copia di LanUSB", "installer not included in this copy of LanUSB").into());
    }
    tracing::warn!("usbip-win2 assente: lo reinstallo da {}", deps.display());
    crate::system_changes::install_prereq(&crate::system_changes::RealSys, &deps, &crate::system_changes::USBIP_WIN2).map(drop).map_err(|e| e.to_string())
}

impl ClientBackend for UsbipClient {
    fn attach(&self, host: &str, tcp_port: u16, busid: &str) -> Result<ImportedPort> {
        let same = |p: &ImportedPort| p.host == host && p.busid == busid && p.tcp_port == tcp_port;
        // Già collegato (es. dopo un riavvio del programma): riusa la porta.
        if let Some(p) = self.ports()?.into_iter().find(same) {
            return Ok(p);
        }
        // Opzione globale, prima del comando (usbip-win2 e usbip di Linux).
        let port = tcp_port.to_string();
        let mut args: Vec<&str> = if tcp_port == crate::USBIP_PORT { vec![] } else { vec!["--tcp-port", &port] };
        args.extend(["attach", "-r", host, "-b", busid]);
        self.attach_once(&args)?;
        // Il dispositivo può comparire nell'elenco con un attimo di ritardo
        // (primo collegamento, driver da installare): arrendersi subito
        // chiuderebbe il tunnel, cioè staccherebbe un dispositivo buono.
        let mut found = None;
        for wait in [0u64, 200, 500, 1000, 1500, 2000] {
            std::thread::sleep(std::time::Duration::from_millis(wait));
            found = self.ports()?.into_iter().find(same);
            if found.is_some() {
                break;
            }
        }
        found.ok_or_else(|| BackendError::Parse { cmd: "usbip port".into(), detail: crate::tr!(format!("collegamento a {host}/{busid} non trovato dopo attach"), format!("connection to {host}/{busid} not found after attach")) })
    }

    fn detach(&self, port: u32) -> Result<()> {
        super::detached(self.run(&["detach", "-p", &port.to_string()]))
    }

    fn ports(&self) -> Result<Vec<ImportedPort>> {
        Ok(parse_ports(&self.run(&["port"])?))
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
                let (host, tcp_port) = match hostport.rsplit_once(':') {
                    Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().unwrap_or(crate::USBIP_PORT)),
                    _ => (hostport, crate::USBIP_PORT),
                };
                let host = host.trim_start_matches('[').trim_end_matches(']');
                res.push(ImportedPort { port, host: host.to_string(), tcp_port, busid: busid.to_string() });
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
                ImportedPort { port: 0, host: "192.168.1.10".into(), tcp_port: 3240, busid: "1-4".into() },
                ImportedPort { port: 8, host: "pc-stampa".into(), tcp_port: 3240, busid: "2-1.3".into() },
            ]
        );
    }

    /// Finto `usbip`: `port` mostra il dispositivo solo dalla terza volta;
    /// `--once` accettata o rifiutata come fanno le versioni vecchie.
    #[cfg(unix)]
    fn fake(dir: &std::path::Path, once: bool) -> UsbipClient {
        use std::os::unix::fs::PermissionsExt;
        let exe = dir.join("usbip");
        let d = dir.display();
        let refuse = if once { "" } else { "case \"$*\" in *--once*) echo 'The following argument was not expected: --once' >&2; exit 109;; esac\n" };
        std::fs::write(
            &exe,
            format!("#!/bin/sh\necho \"$*\" >> {d}/chiamate\n{refuse}if [ \"$1\" = port ]; then\n  n=$(grep -c '^port' {d}/chiamate)\n  [ \"$n\" -ge 3 ] && printf 'Port 01: device in use at SuperSpeed\\n  -> usbip://127.0.0.1:50123/2-3\\n'\nfi\nexit 0\n"),
        )
        .unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        UsbipClient::with_exe(exe.to_string_lossy())
    }

    #[cfg(unix)]
    #[test]
    fn attach_waits_for_the_port_and_falls_back_without_once() {
        for once in [true, false] {
            let t = tempfile::tempdir().unwrap();
            let p = fake(t.path(), once).attach("127.0.0.1", 50123, "2-3").unwrap();
            assert_eq!((p.port, p.busid.as_str()), (1, "2-3"));
            let calls = std::fs::read_to_string(t.path().join("chiamate")).unwrap();
            let attach: Vec<&str> = calls.lines().filter(|l| l.contains("attach")).collect();
            let plain = "--tcp-port 50123 attach -r 127.0.0.1 -b 2-3";
            let with = format!("{plain} --once");
            assert_eq!(attach, if once { vec![with.as_str()] } else { vec![with.as_str(), plain] });
        }
    }

    #[test]
    fn parses_ipv6_and_empty() {
        assert!(parse_ports("Imported USB devices\n====================\n").is_empty());
        let p = parse_ports("Port 01: device in use\n  1-1 -> usbip://[fe80::1]:3240/1-4\n");
        assert_eq!(p[0].host, "fe80::1");
        // Tunnel cifrato: porta locale.
        let p = parse_ports("Port 00: <Port in Use> at High Speed(480Mbps)\n  1-1 -> usbip://127.0.0.1:50123/1-4\n");
        assert_eq!((p[0].host.as_str(), p[0].tcp_port), ("127.0.0.1", 50123));
    }
}
