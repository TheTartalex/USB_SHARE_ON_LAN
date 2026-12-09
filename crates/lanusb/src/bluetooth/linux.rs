//! Bluetooth su Linux (BlueZ): socket RFCOMM/L2CAP del kernel per inviare,
//! `bluetoothctl` per l'elenco dei dispositivi, `obexd` per ricevere.

use super::{sdp, BtDevice};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

const AF_BLUETOOTH: i32 = 31;
const BTPROTO_L2CAP: i32 = 0;
const BTPROTO_RFCOMM: i32 = 3;
const SDP_PSM: u16 = 1;

#[repr(C)]
struct SockaddrL2 {
    family: u16,
    psm: u16,
    bdaddr: [u8; 6],
    cid: u16,
    bdaddr_type: u8,
}

#[repr(C)]
struct SockaddrRc {
    family: u16,
    bdaddr: [u8; 6],
    channel: u8,
}

/// Indirizzo nel formato del kernel (byte al contrario).
fn bdaddr(a: u64) -> [u8; 6] {
    std::array::from_fn(|i| (a >> (8 * i)) as u8)
}

fn socket(ty: i32, proto: i32) -> io::Result<OwnedFd> {
    // SAFETY: chiamata di sistema senza puntatori.
    let fd = unsafe { libc::socket(AF_BLUETOOTH, ty | libc::SOCK_CLOEXEC, proto) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: descrittore appena creato e di nostra proprietà.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

fn set_timeout(fd: &OwnedFd, secs: libc::time_t) {
    let tv = libc::timeval { tv_sec: secs, tv_usec: 0 };
    for opt in [libc::SO_RCVTIMEO, libc::SO_SNDTIMEO] {
        // SAFETY: struttura valida per la durata della chiamata.
        unsafe { libc::setsockopt(fd.as_raw_fd(), libc::SOL_SOCKET, opt, &tv as *const _ as *const libc::c_void, std::mem::size_of::<libc::timeval>() as u32) };
    }
}

fn connect<T>(fd: &OwnedFd, addr: &T) -> io::Result<()> {
    // SAFETY: `addr` è una sockaddr Bluetooth valida della dimensione indicata.
    let r = unsafe { libc::connect(fd.as_raw_fd(), addr as *const T as *const libc::sockaddr, std::mem::size_of::<T>() as u32) };
    if r < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Canale RFCOMM su cui `addr` riceve i file (chiesto via SDP).
fn opp_channel(addr: u64) -> io::Result<Option<u8>> {
    let fd = socket(libc::SOCK_SEQPACKET, BTPROTO_L2CAP)?;
    set_timeout(&fd, 15);
    connect(&fd, &SockaddrL2 { family: AF_BLUETOOTH as u16, psm: SDP_PSM.to_le(), bdaddr: bdaddr(addr), cid: 0, bdaddr_type: 0 })?;
    let mut f = File::from(fd);
    f.write_all(&sdp::search_request(1, sdp::OPP))?;
    let mut buf = vec![0u8; 4096];
    let n = f.read(&mut buf)?;
    Ok(sdp::rfcomm_channel(&buf[..n]))
}

pub fn connect_opp(addr: u64) -> io::Result<File> {
    let channel = opp_channel(addr)?.ok_or_else(|| io::Error::other(lanusb_core::tr!("il dispositivo non offre la ricezione di file (OBEX Object Push)", "the device does not offer file reception (OBEX Object Push)")))?;
    let fd = socket(libc::SOCK_STREAM, BTPROTO_RFCOMM)?;
    // Il destinatario può chiedere conferma all'utente: si aspetta a lungo.
    set_timeout(&fd, 120);
    connect(&fd, &SockaddrRc { family: AF_BLUETOOTH as u16, bdaddr: bdaddr(addr), channel })?;
    Ok(File::from(fd))
}

fn ctl(args: &[&str], secs: u64) -> Result<String, String> {
    lanusb_core::backend::run_limited("bluetoothctl", args, secs).map_err(|e| e.to_string())
}

/// Nome dell'adattatore predefinito, se c'è.
pub fn radio() -> Option<String> {
    let out = ctl(&["show"], 10).ok()?;
    if !out.contains("Controller") {
        return None;
    }
    let field = |k: &str| out.lines().find_map(|l| l.trim().strip_prefix(k).map(|v| v.trim().to_string()));
    Some(field("Alias:").or_else(|| field("Name:")).unwrap_or_else(|| "Bluetooth".into()))
}

pub fn devices(scan: bool) -> Result<Vec<BtDevice>, String> {
    let _ = ctl(&["power", "on"], 10);
    if scan {
        let _ = ctl(&["--timeout", "8", "scan", "on"], 20);
    }
    let parse = |out: &str| -> Vec<(u64, String)> {
        out.lines()
            .filter_map(|l| {
                let rest = l.trim().strip_prefix("Device ")?;
                let (a, name) = rest.split_once(' ').unwrap_or((rest, ""));
                Some((sdp::parse_address(a)?, name.trim().to_string()))
            })
            .collect()
    };
    let all = parse(&ctl(&["devices"], 10)?);
    let paired = ctl(&["devices", "Paired"], 10).or_else(|_| ctl(&["paired-devices"], 10)).map(|o| parse(&o)).unwrap_or_default();
    let connected = ctl(&["devices", "Connected"], 10).map(|o| parse(&o)).unwrap_or_default();
    Ok(all
        .into_iter()
        .map(|(a, name)| BtDevice {
            address: sdp::format_address(a),
            name: if name.is_empty() || name.replace('-', ":").eq_ignore_ascii_case(&sdp::format_address(a)) { sdp::format_address(a) } else { name },
            paired: paired.iter().any(|p| p.0 == a),
            connected: connected.iter().any(|p| p.0 == a),
        })
        .collect())
}

fn obexd() -> Option<std::path::PathBuf> {
    ["/usr/libexec/bluetooth/obexd", "/usr/lib/bluetooth/obexd", "/usr/lib/bluez/obexd"].iter().map(std::path::PathBuf::from).find(|p| p.is_file())
}

/// Ricezione: `obexd` di BlueZ (servizio Object Push registrato presso
/// bluetoothd) che accetta da solo e salva nella cartella dei ricevuti.
/// Gira con un proprio bus di sessione: il servizio non ha un utente.
pub struct Receiver {
    child: std::process::Child,
}

impl Receiver {
    pub fn start(inbox: &Path) -> Result<Receiver, String> {
        let exe = obexd().ok_or_else(|| lanusb_core::tr!("per ricevere file serve obexd (su Debian: apt install bluez-obexd)", "receiving files needs obexd (on Debian: apt install bluez-obexd)").to_string())?;
        let _ = ctl(&["power", "on"], 10);
        let _ = ctl(&["discoverable-timeout", "0"], 10);
        let _ = ctl(&["pairable", "on"], 10);
        let mut cmd = std::process::Command::new("dbus-run-session");
        cmd.arg("--").arg(exe).args(["-n", "-a", "-r"]).arg(inbox).args(["-P", "ftp,pcsuite,pbap,irmc,mas,syncevolution,bip"]);
        cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
        // SAFETY: prctl nel figlio prima di exec; nessuna allocazione.
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let mut child = cmd.spawn().map_err(|e| lanusb_core::tr!(format!("obexd non parte (serve dbus-run-session): {e}"), format!("obexd does not start (needs dbus-run-session): {e}")))?;
        std::thread::sleep(std::time::Duration::from_millis(800));
        if let Ok(Some(st)) = child.try_wait() {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            return Err(lanusb_core::tr!(format!("obexd si è fermato ({st}): {}", err.trim()), format!("obexd stopped ({st}): {}", err.trim())));
        }
        tracing::info!("Bluetooth: ricezione file attiva (obexd) in {}", inbox.display());
        Ok(Receiver { child })
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
