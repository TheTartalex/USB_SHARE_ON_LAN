//! Bluetooth su Windows: API Bluetooth per l'elenco dei dispositivi e
//! socket RFCOMM di Winsock per inviare (la ricerca del canale la fa Windows)
//! e ricevere (servizio Object Push registrato con il nostro record SDP).

use super::{sdp, BtDevice};
use std::io::{self, Read, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::Bluetooth::*;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Networking::WinSock::*;

const OPP_GUID: GUID = GUID::from_u128(0x00001105_0000_1000_8000_00805F9B34FB);
const BT_PORT_ANY: u32 = u32::MAX;

fn wsa_init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // SAFETY: struttura di uscita locale.
        unsafe {
            let mut d: WSADATA = std::mem::zeroed();
            WSAStartup(0x0202, &mut d);
        }
    });
}

fn last_error() -> io::Error {
    // SAFETY: nessun argomento.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

pub struct Sock(SOCKET);

impl Sock {
    fn new() -> io::Result<Sock> {
        wsa_init();
        // SAFETY: chiamata Winsock senza puntatori.
        let s = unsafe { socket(AF_BTH as i32, SOCK_STREAM, BTHPROTO_RFCOMM as i32) };
        if s == INVALID_SOCKET {
            return Err(last_error());
        }
        Ok(Sock(s))
    }

    fn timeouts(&self, ms: u32) {
        for opt in [SO_RCVTIMEO, SO_SNDTIMEO] {
            // SAFETY: valore locale valido per la durata della chiamata.
            unsafe { setsockopt(self.0, SOL_SOCKET, opt, &ms as *const u32 as *const u8, 4) };
        }
    }
}

impl Read for Sock {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // SAFETY: buffer valido della lunghezza indicata.
        let n = unsafe { recv(self.0, buf.as_mut_ptr(), buf.len().min(i32::MAX as usize) as i32, 0) };
        if n < 0 {
            Err(last_error())
        } else {
            Ok(n as usize)
        }
    }
}

impl Write for Sock {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // SAFETY: buffer valido della lunghezza indicata.
        let n = unsafe { send(self.0, buf.as_ptr(), buf.len().min(i32::MAX as usize) as i32, 0) };
        if n < 0 {
            Err(last_error())
        } else {
            Ok(n as usize)
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Sock {
    fn drop(&mut self) {
        // SAFETY: socket nostro, chiuso una volta sola.
        unsafe { closesocket(self.0) };
    }
}

fn sockaddr(addr: u64, port: u32, class: GUID) -> SOCKADDR_BTH {
    SOCKADDR_BTH { addressFamily: AF_BTH, btAddr: addr, serviceClassId: class, port }
}

pub fn connect_opp(addr: u64) -> io::Result<Sock> {
    let s = Sock::new()?;
    // Il destinatario può chiedere conferma all'utente: si aspetta a lungo.
    s.timeouts(120_000);
    // Porta 0 + classe del servizio: Windows cerca il canale via SDP.
    let sa = sockaddr(addr, 0, OPP_GUID);
    // SAFETY: indirizzo valido della dimensione indicata.
    if unsafe { connect(s.0, &sa as *const SOCKADDR_BTH as *const SOCKADDR, std::mem::size_of::<SOCKADDR_BTH>() as i32) } != 0 {
        return Err(last_error());
    }
    Ok(s)
}

fn wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

pub fn radio() -> Option<String> {
    // SAFETY: strutture locali inizializzate; maniglie chiuse sotto.
    unsafe {
        let p = BLUETOOTH_FIND_RADIO_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32 };
        let mut radio: HANDLE = std::ptr::null_mut();
        let find = BluetoothFindFirstRadio(&p, &mut radio);
        if find.is_null() {
            return None;
        }
        BluetoothFindRadioClose(find);
        let mut info: BLUETOOTH_RADIO_INFO = std::mem::zeroed();
        info.dwSize = std::mem::size_of::<BLUETOOTH_RADIO_INFO>() as u32;
        let name = if BluetoothGetRadioInfo(radio, &mut info) == 0 { wide(&info.szName) } else { String::new() };
        CloseHandle(radio);
        Some(if name.trim().is_empty() { "Bluetooth".into() } else { name })
    }
}

pub fn devices(scan: bool) -> Result<Vec<BtDevice>, String> {
    let mut out = Vec::new();
    // SAFETY: strutture locali inizializzate; ricerca chiusa sotto.
    unsafe {
        let p = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: 1,
            fReturnRemembered: 1,
            fReturnUnknown: 1,
            fReturnConnected: 1,
            fIssueInquiry: scan as i32,
            cTimeoutMultiplier: if scan { 6 } else { 0 },
            hRadio: std::ptr::null_mut(),
        };
        let mut info: BLUETOOTH_DEVICE_INFO = std::mem::zeroed();
        info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
        let find = BluetoothFindFirstDevice(&p, &mut info);
        if find.is_null() {
            return Ok(out); // nessun dispositivo (o nessun adattatore)
        }
        loop {
            let a = info.Address.Anonymous.ullLong;
            let name = wide(&info.szName);
            out.push(BtDevice {
                address: sdp::format_address(a),
                name: if name.trim().is_empty() { sdp::format_address(a) } else { name },
                paired: info.fAuthenticated != 0,
                connected: info.fConnected != 0,
            });
            info = std::mem::zeroed();
            info.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if BluetoothFindNextDevice(find, &mut info) == 0 {
                break;
            }
        }
        BluetoothFindDeviceClose(find);
    }
    Ok(out)
}

/// Ricezione: socket RFCOMM in ascolto e servizio Object Push annunciato
/// via SDP. Le connessioni si servono ciascuna in un thread.
pub struct Receiver {
    listen: Arc<AtomicUsize>,
    record: Vec<u8>,
    handle: Box<HANDLE>,
    version: Box<u32>,
}

// SAFETY: le maniglie sono valori opachi usati solo per togliere il servizio.
unsafe impl Send for Receiver {}

impl Receiver {
    pub fn start(on_conn: impl Fn(Sock) + Send + Sync + 'static) -> Result<Receiver, String> {
        let s = Sock::new().map_err(|e| e.to_string())?;
        let sa = sockaddr(0, BT_PORT_ANY, GUID::from_u128(0));
        // SAFETY: indirizzi validi delle dimensioni indicate.
        let channel = unsafe {
            if bind(s.0, &sa as *const SOCKADDR_BTH as *const SOCKADDR, std::mem::size_of::<SOCKADDR_BTH>() as i32) != 0 {
                return Err(lanusb_core::tr!(format!("Bluetooth: porta di ricezione non disponibile ({})", last_error()), format!("Bluetooth: receiving port not available ({})", last_error())));
            }
            if listen(s.0, 4) != 0 {
                return Err(last_error().to_string());
            }
            let mut got: SOCKADDR_BTH = std::mem::zeroed();
            let mut len = std::mem::size_of::<SOCKADDR_BTH>() as i32;
            getsockname(s.0, &mut got as *mut SOCKADDR_BTH as *mut SOCKADDR, &mut len);
            got.port
        };
        let record = sdp::opp_record(channel as u8, "LanUSB");
        let mut me = Receiver { listen: Arc::new(AtomicUsize::new(s.0)), record, handle: Box::new(std::ptr::null_mut()), version: Box::new(1) };
        std::mem::forget(s); // ora è di `me`: lo chiude Drop (anche per sbloccare accept)
        me.register(true).map_err(|e| lanusb_core::tr!(format!("Bluetooth: servizio di ricezione non registrato ({e})"), format!("Bluetooth: receiving service not registered ({e})")))?;
        let listen_sock = me.listen.clone();
        let on_conn = Arc::new(on_conn);
        std::thread::Builder::new()
            .name("lanusb-bt-ricezione".into())
            .spawn(move || loop {
                let ls = listen_sock.load(Ordering::SeqCst);
                if ls == INVALID_SOCKET {
                    break;
                }
                // SAFETY: socket in ascolto; indirizzo remoto non richiesto.
                let c = unsafe { accept(ls, std::ptr::null_mut(), std::ptr::null_mut()) };
                if c == INVALID_SOCKET {
                    if listen_sock.load(Ordering::SeqCst) == INVALID_SOCKET {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    continue;
                }
                let conn = Sock(c);
                conn.timeouts(60_000);
                let f = on_conn.clone();
                let _ = std::thread::Builder::new().name("lanusb-bt-file".into()).spawn(move || f(conn));
            })
            .map_err(|e| e.to_string())?;
        tracing::info!("Bluetooth: ricezione file attiva sul canale RFCOMM {channel}");
        Ok(me)
    }

    fn register(&mut self, on: bool) -> io::Result<()> {
        let mut buf = vec![0u8; std::mem::size_of::<BTH_SET_SERVICE>() + self.record.len()];
        let set = buf.as_mut_ptr() as *mut BTH_SET_SERVICE;
        let mut name: Vec<u16> = "LanUSB".encode_utf16().chain(std::iter::once(0)).collect();
        let mut class = OPP_GUID;
        // SAFETY: il buffer contiene la struttura seguita dal record; tutti i
        // puntatori restano validi per la durata della chiamata.
        unsafe {
            (*set).pSdpVersion = &mut *self.version;
            (*set).pRecordHandle = &mut *self.handle;
            (*set).fCodService = 0x0010; // trasferimento di oggetti
            (*set).ulRecordLength = self.record.len() as u32;
            std::ptr::copy_nonoverlapping(self.record.as_ptr(), std::ptr::addr_of_mut!((*set).pRecord) as *mut u8, self.record.len());
            let mut blob = windows_sys::Win32::System::Com::BLOB { cbSize: buf.len() as u32, pBlobData: buf.as_mut_ptr() };
            let mut q: WSAQUERYSETW = std::mem::zeroed();
            q.dwSize = std::mem::size_of::<WSAQUERYSETW>() as u32;
            q.lpszServiceInstanceName = name.as_mut_ptr();
            q.lpServiceClassId = &mut class;
            q.dwNameSpace = NS_BTH;
            q.lpBlob = &mut blob;
            if WSASetServiceW(&q, if on { RNRSERVICE_REGISTER } else { RNRSERVICE_DELETE }, 0) != 0 {
                return Err(last_error());
            }
        }
        Ok(())
    }
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = self.register(false);
        let s = self.listen.swap(INVALID_SOCKET, Ordering::SeqCst);
        if s != INVALID_SOCKET {
            // SAFETY: socket in ascolto nostro; chiuderlo sblocca accept.
            unsafe { closesocket(s) };
        }
    }
}
