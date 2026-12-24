//! Porte seriali in AutoShare (dalla 0.4.4): il server apre la porta di
//! Arduino, bilance, stampanti 3D e strumenti, più PC insieme vedono i dati
//! dal vivo e mandano comandi. Sui client non serve nessun driver.
//!
//! La porta si apre solo quando qualcuno lo chiede (molte schede si riavviano
//! all'apertura) e si chiude da sola quando nessuno guarda più, o quando un PC
//! prende il dispositivo in USB fisico.

use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Quanto si ricorda di quello che è passato.
const KEEP: usize = 1 << 20;
/// Per risposta.
const PAGE: usize = 128 << 10;
/// Senza nessuno che guarda la porta si chiude.
const IDLE: Duration = Duration::from_secs(45);
pub const MAX_SEND: usize = 64 << 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Line {
    pub baud: u32,
    /// 7 o 8.
    #[serde(default = "eight")]
    pub bits: u8,
    /// `n`, `e` o `o`.
    #[serde(default = "none")]
    pub parity: char,
    /// 1 o 2.
    #[serde(default = "one")]
    pub stop: u8,
}

fn eight() -> u8 {
    8
}
fn one() -> u8 {
    1
}
fn none() -> char {
    'n'
}

impl Line {
    pub fn check(&self) -> Result<(), String> {
        let ok = (50..=12_000_000).contains(&self.baud) && matches!(self.bits, 7 | 8) && matches!(self.parity, 'n' | 'e' | 'o') && matches!(self.stop, 1 | 2);
        ok.then_some(()).ok_or_else(|| tr!("impostazioni della porta non valide", "invalid port settings").into())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    In,
    Out,
    /// Nota di LanUSB: aperta, chiusa, riavviata.
    Note,
}

/// Un pezzo di quello che è passato, in ordine.
#[derive(Debug, Clone, Serialize)]
pub struct Chunk {
    pub seq: u64,
    /// Millisecondi dal 1970.
    pub at: u64,
    pub dir: Dir,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
    /// In base64: può essere qualunque cosa.
    #[serde(serialize_with = "b64")]
    pub data: Vec<u8>,
}

fn b64<S: serde::Serializer>(d: &[u8], s: S) -> Result<S::Ok, S::Error> {
    use base64::Engine;
    s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(d))
}

enum Order {
    Send(Vec<u8>),
    /// Impulso su DTR e RTS: riavvia Arduino e simili.
    Reset,
}

#[derive(Default)]
struct Log {
    next: u64,
    size: usize,
    chunks: VecDeque<Chunk>,
}

impl Log {
    fn push(&mut self, dir: Dir, by: &str, data: Vec<u8>) {
        self.next += 1;
        self.size += data.len();
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        self.chunks.push_back(Chunk { seq: self.next, at, dir, by: by.into(), data });
        while self.size > KEEP || self.chunks.len() > 20_000 {
            self.size -= self.chunks.pop_front().map_or(0, |c| c.data.len());
        }
    }
}

struct Port {
    busid: String,
    path: String,
    line: Line,
    log: Mutex<Log>,
    news: tokio::sync::Notify,
    orders: mpsc::Sender<Order>,
    stop: AtomicBool,
    /// Perché si è chiusa da sola.
    error: Mutex<Option<String>>,
    /// Chi guarda, e quando ha chiesto l'ultima volta.
    seen: Mutex<HashMap<String, Instant>>,
    /// Il filo che tiene la porta ha finito.
    ended: Mutex<bool>,
    end: std::sync::Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Port {
    fn note(&self, by: &str, text: &str) {
        lock(&self.log).push(Dir::Note, by, text.as_bytes().to_vec());
        self.news.notify_waiters();
    }

    fn viewers(&self) -> Vec<String> {
        let mut s = lock(&self.seen);
        s.retain(|_, t| t.elapsed() < IDLE);
        let mut v: Vec<String> = s.keys().cloned().collect();
        v.sort();
        v
    }

    /// Chiude e aspetta che la porta sia davvero libera.
    fn close(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let g = lock(&self.ended);
        drop(self.end.wait_timeout_while(g, Duration::from_secs(2), |e| !*e));
        self.news.notify_waiters();
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Page {
    pub open: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<Line>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub path: String,
    pub viewers: Vec<String>,
    /// Da ripassare come `since`.
    pub seq: u64,
    pub chunks: Vec<Chunk>,
}

#[derive(Default)]
pub struct Ports {
    map: Mutex<HashMap<String, Arc<Port>>>,
}

/// La porta vera, o una finta per le prove.
pub trait Tty: Send {
    /// Legge quello che c'è; aspetta al massimo una ventina di millisecondi.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn write(&mut self, data: &[u8]) -> io::Result<()>;
    fn reset(&mut self) -> io::Result<()>;
}

impl Ports {
    /// Apre `path` per `key`, o si unisce a chi la sta già guardando con le
    /// stesse impostazioni. Con altre impostazioni la riapre per tutti.
    pub fn open(&self, key: &str, busid: &str, path: &str, line: &Line, by: &str, tty: impl FnOnce() -> Result<Box<dyn Tty>, String>) -> Result<(), String> {
        line.check()?;
        let mut map = lock(&self.map);
        if let Some(p) = map.get(key) {
            if p.line == *line && p.path == path && !*lock(&p.ended) {
                return Ok(());
            }
            p.close();
        }
        let old = map.remove(key).map(|p| std::mem::take(&mut *lock(&p.log)));
        let mut tty = tty()?;
        let (tx, rx) = mpsc::channel();
        let p = Arc::new(Port {
            busid: busid.into(),
            path: path.into(),
            line: line.clone(),
            log: Mutex::new(old.unwrap_or_default()),
            news: Default::default(),
            orders: tx,
            stop: Default::default(),
            error: Default::default(),
            seen: Mutex::new(HashMap::from([(by.to_string(), Instant::now())])),
            ended: Default::default(),
            end: Default::default(),
        });
        p.note(by, &tr!(format!("porta aperta a {} baud", line.baud), format!("port opened at {} baud", line.baud)));
        let me = p.clone();
        std::thread::Builder::new()
            .name("seriale".into())
            .spawn(move || {
                let r = run(&me, tty.as_mut(), &rx);
                drop(tty);
                let why = match r {
                    Ok(t) => t,
                    Err(e) => {
                        let t = tr!(format!("la porta si è chiusa: {e}"), format!("the port closed: {e}"));
                        *lock(&me.error) = Some(t.clone());
                        t
                    }
                };
                *lock(&me.ended) = true;
                me.end.notify_all();
                me.note("", &why);
            })
            .map_err(|e| e.to_string())?;
        map.insert(key.into(), p);
        Ok(())
    }

    fn get(&self, key: &str) -> Option<Arc<Port>> {
        lock(&self.map).get(key).cloned()
    }

    pub fn send(&self, key: &str, by: &str, data: Vec<u8>) -> Result<(), String> {
        let p = self.get(key).filter(|p| !*lock(&p.ended)).ok_or_else(closed)?;
        lock(&p.log).push(Dir::Out, by, data.clone());
        p.news.notify_waiters();
        p.orders.send(Order::Send(data)).map_err(|_| closed())
    }

    pub fn reset(&self, key: &str, by: &str) -> Result<(), String> {
        let p = self.get(key).filter(|p| !*lock(&p.ended)).ok_or_else(closed)?;
        p.note(by, tr!("scheda riavviata", "board restarted"));
        p.orders.send(Order::Reset).map_err(|_| closed())
    }

    pub fn close(&self, key: &str) {
        if let Some(p) = self.get(key) {
            p.close();
        }
    }

    /// Il dispositivo passa a un PC: la porta va lasciata subito.
    pub fn free(&self, busid: &str) {
        let list: Vec<_> = lock(&self.map).values().filter(|p| p.busid == busid).cloned().collect();
        list.iter().for_each(|p| p.close());
    }

    /// Quello che è passato dopo `since`; se non c'è niente aspetta `wait`.
    pub async fn page(&self, key: &str, by: &str, since: u64, wait: Duration) -> Page {
        let Some(p) = self.get(key) else { return Page::default() };
        let until = tokio::time::Instant::now() + wait;
        loop {
            let news = p.news.notified();
            tokio::pin!(news);
            news.as_mut().enable();
            lock(&p.seen).insert(by.into(), Instant::now());
            let ended = *lock(&p.ended);
            let (seq, chunks) = {
                let g = lock(&p.log);
                let (mut size, mut out) = (0, Vec::new());
                // Server riavviato o registro ripartito: da capo.
                let since = if since > g.next { 0 } else { since };
                for c in g.chunks.iter().skip(g.chunks.partition_point(|c| c.seq <= since)) {
                    size += c.data.len() + 40;
                    out.push(c.clone());
                    if size > PAGE {
                        break;
                    }
                }
                (out.last().map_or(g.next, |c| c.seq), out)
            };
            if !chunks.is_empty() || ended || tokio::time::timeout_at(until, news).await.is_err() {
                return Page { open: !ended, line: Some(p.line.clone()), error: lock(&p.error).clone(), path: p.path.clone(), viewers: p.viewers(), seq, chunks };
            }
        }
    }
}

fn closed() -> String {
    tr!("la porta non è aperta", "the port is not open").into()
}

/// Tiene la porta finché serve. `Ok`: chiusa di proposito.
fn run(p: &Port, tty: &mut dyn Tty, orders: &mpsc::Receiver<Order>) -> io::Result<String> {
    let mut buf = vec![0; 8192];
    loop {
        if p.stop.load(Ordering::SeqCst) {
            return Ok(tr!("porta chiusa", "port closed").into());
        }
        while let Ok(o) = orders.try_recv() {
            match o {
                Order::Send(d) => tty.write(&d)?,
                Order::Reset => tty.reset()?,
            }
        }
        let n = tty.read(&mut buf)?;
        if n > 0 {
            lock(&p.log).push(Dir::In, "", buf[..n].to_vec());
            p.news.notify_waiters();
        } else if p.viewers().is_empty() {
            return Ok(tr!("porta chiusa: nessuno guardava", "port closed: nobody was watching").into());
        }
    }
}

/// Strumento finto per prove e demo: temperatura e umidità, e risponde.
pub struct Fake {
    t0: Instant,
    n: u32,
    back: Vec<u8>,
}

impl Fake {
    pub fn new() -> Self {
        Self { t0: Instant::now(), n: 0, back: b"LanUSB demo, v1\r\n".to_vec() }
    }
}

impl Default for Fake {
    fn default() -> Self {
        Self::new()
    }
}

impl Tty for Fake {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        std::thread::sleep(Duration::from_millis(15));
        if self.t0.elapsed().as_millis() as u32 / 100 > self.n {
            self.n = self.t0.elapsed().as_millis() as u32 / 100;
            let x = f64::from(self.n) / 14.0;
            self.back.extend_from_slice(format!("temp:{:.2} umid:{:.1}\r\n", 22.0 + x.sin() * 3.0 + (x * 3.1).cos() * 0.4, 48.0 + (x * 0.6).cos() * 9.0).as_bytes());
        }
        let n = self.back.len().min(buf.len());
        buf[..n].copy_from_slice(&self.back[..n]);
        self.back.drain(..n);
        Ok(n)
    }
    fn write(&mut self, data: &[u8]) -> io::Result<()> {
        self.back.extend_from_slice(b"ok ");
        self.back.extend_from_slice(data);
        Ok(())
    }
    fn reset(&mut self) -> io::Result<()> {
        *self = Self::new();
        Ok(())
    }
}

/// Apre la porta del sistema.
pub fn system(path: &str, line: &Line) -> Result<Box<dyn Tty>, String> {
    os::open(path, line).map(|t| Box::new(t) as Box<dyn Tty>).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => tr!(format!("{path} non c'è più: scollega e ricollega il dispositivo"), format!("{path} is gone: unplug and replug the device")),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy => tr!(format!("{path} è occupata: un programma del server la sta usando"), format!("{path} is busy: a program on the server is using it")),
        _ => format!("{path}: {e}"),
    })
}

#[cfg(unix)]
mod os {
    use super::Line;
    use std::fs::File;
    use std::io::{self, Read};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::Duration;

    pub struct Unix(File);

    fn ok(r: i32) -> io::Result<()> {
        if r < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    /// Un altro programma la tiene aperta? Su Linux aprirla lo stesso
    /// riesce, e riavvierebbe una stampante 3D a metà lavoro.
    #[cfg(target_os = "linux")]
    fn in_use(path: &str) -> bool {
        let Ok(want) = std::fs::canonicalize(path) else { return false };
        let me = std::process::id().to_string();
        std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|p| {
            let name = p.file_name();
            let name = name.to_string_lossy();
            name.bytes().all(|b| b.is_ascii_digit()) && *name != *me && std::fs::read_dir(p.path().join("fd")).into_iter().flatten().flatten().any(|f| std::fs::read_link(f.path()).is_ok_and(|t| t == want))
        })
    }

    #[cfg(not(target_os = "linux"))]
    fn in_use(_: &str) -> bool {
        false
    }

    pub fn open(path: &str, line: &Line) -> io::Result<Unix> {
        if in_use(path) {
            return Err(io::ErrorKind::ResourceBusy.into());
        }
        let f = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(path)?;
        let fd = f.as_raw_fd();
        // SAFETY: descrittore aperto qui sopra; le strutture sono inizializzate
        // da tcgetattr.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            ok(libc::tcgetattr(fd, &mut t))?;
            libc::cfmakeraw(&mut t);
            t.c_cflag &= !(libc::CSIZE | libc::PARENB | libc::PARODD | libc::CSTOPB | libc::HUPCL);
            t.c_cflag |= libc::CREAD | libc::CLOCAL | if line.bits == 7 { libc::CS7 } else { libc::CS8 };
            if line.parity != 'n' {
                t.c_cflag |= libc::PARENB | if line.parity == 'o' { libc::PARODD } else { 0 };
            }
            if line.stop == 2 {
                t.c_cflag |= libc::CSTOPB;
            }
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 0;
            #[cfg(not(target_os = "linux"))]
            ok(libc::cfsetspeed(&mut t, line.baud as libc::speed_t))?;
            ok(libc::tcsetattr(fd, libc::TCSANOW, &t))?;
            // Qualunque velocità, anche i 250000 delle stampanti 3D.
            #[cfg(target_os = "linux")]
            {
                let mut t2: libc::termios2 = std::mem::zeroed();
                ok(libc::ioctl(fd, libc::TCGETS2, &mut t2))?;
                t2.c_cflag = (t2.c_cflag & !libc::CBAUD) | libc::BOTHER;
                t2.c_ispeed = line.baud;
                t2.c_ospeed = line.baud;
                ok(libc::ioctl(fd, libc::TCSETS2, &t2))?;
            }
            libc::ioctl(fd, libc::TIOCEXCL as _);
            libc::tcflush(fd, libc::TCIOFLUSH);
        }
        Ok(Unix(f))
    }

    impl Unix {
        fn wait(&self, what: i16, ms: i32) -> io::Result<i16> {
            let mut p = libc::pollfd { fd: self.0.as_raw_fd(), events: what, revents: 0 };
            // SAFETY: una sola struttura valida.
            match unsafe { libc::poll(&mut p, 1, ms) } {
                -1 if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => Ok(0),
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(p.revents),
            }
        }
    }

    impl super::Tty for Unix {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let r = self.wait(libc::POLLIN, 20)?;
            if r & libc::POLLIN == 0 {
                return if r & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 { Err(io::Error::other(lanusb_core::tr!("il dispositivo è stato staccato", "the device was unplugged"))) } else { Ok(0) };
            }
            match self.0.read(buf) {
                Ok(0) => Err(io::Error::other(lanusb_core::tr!("il dispositivo è stato staccato", "the device was unplugged"))),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(0),
                r => r,
            }
        }

        fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
            use std::io::Write;
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while !data.is_empty() {
                match self.0.write(data) {
                    Ok(n) => data = &data[n..],
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        if std::time::Instant::now() > until {
                            return Err(io::ErrorKind::TimedOut.into());
                        }
                        self.wait(libc::POLLOUT, 50)?;
                    }
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }

        fn reset(&mut self) -> io::Result<()> {
            let bits = libc::TIOCM_DTR | libc::TIOCM_RTS;
            // SAFETY: `bits` vive per tutta la chiamata.
            unsafe {
                ok(libc::ioctl(self.0.as_raw_fd(), libc::TIOCMBIC as _, &bits))?;
                std::thread::sleep(Duration::from_millis(100));
                ok(libc::ioctl(self.0.as_raw_fd(), libc::TIOCMBIS as _, &bits))
            }
        }
    }
}

#[cfg(windows)]
mod os {
    use super::Line;
    use std::fs::File;
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::time::Duration;
    use windows_sys::Win32::Devices::Communication::{
        EscapeCommFunction, GetCommState, PurgeComm, SetCommState, SetCommTimeouts, SetupComm, CLRDTR, CLRRTS, COMMTIMEOUTS, DCB, EVENPARITY, NOPARITY, ODDPARITY, ONESTOPBIT, PURGE_RXCLEAR, PURGE_TXCLEAR, SETDTR, SETRTS, TWOSTOPBITS,
    };

    pub struct Win(File);

    fn ok(r: i32) -> io::Result<()> {
        if r == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub fn open(path: &str, line: &Line) -> io::Result<Win> {
        // Da sola: le porte di Windows non si dividono.
        let f = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(format!(r"\\.\{path}"))?;
        let h = f.as_raw_handle();
        // SAFETY: handle aperto qui sopra; le strutture vivono per la chiamata.
        unsafe {
            let mut d: DCB = std::mem::zeroed();
            d.DCBlength = std::mem::size_of::<DCB>() as u32;
            ok(GetCommState(h, &mut d))?;
            d.BaudRate = line.baud;
            d.ByteSize = line.bits;
            d.Parity = match line.parity {
                'e' => EVENPARITY,
                'o' => ODDPARITY,
                _ => NOPARITY,
            };
            d.StopBits = if line.stop == 2 { TWOSTOPBITS } else { ONESTOPBIT };
            // fBinary, fParity, DTR e RTS accesi, nessun controllo di flusso.
            d._bitfield = 1 | (u32::from(line.parity != 'n') << 1) | (1 << 4) | (1 << 12);
            ok(SetCommState(h, &d))?;
            SetupComm(h, 1 << 16, 1 << 16);
            // Torna appena arriva qualcosa, o dopo 20 ms.
            let t = COMMTIMEOUTS { ReadIntervalTimeout: u32::MAX, ReadTotalTimeoutMultiplier: u32::MAX, ReadTotalTimeoutConstant: 20, WriteTotalTimeoutMultiplier: 0, WriteTotalTimeoutConstant: 10_000 };
            ok(SetCommTimeouts(h, &t))?;
            PurgeComm(h, PURGE_RXCLEAR | PURGE_TXCLEAR);
        }
        Ok(Win(f))
    }

    impl super::Tty for Win {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0.read(buf)
        }

        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            self.0.write_all(data)
        }

        fn reset(&mut self) -> io::Result<()> {
            let h = self.0.as_raw_handle();
            // SAFETY: handle valido finché vive `self`.
            unsafe {
                ok(EscapeCommFunction(h, CLRDTR))?;
                EscapeCommFunction(h, CLRRTS);
                std::thread::sleep(Duration::from_millis(100));
                EscapeCommFunction(h, SETRTS);
                ok(EscapeCommFunction(h, SETDTR))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(baud: u32) -> Line {
        Line { baud, bits: 8, parity: 'n', stop: 1 }
    }

    fn text(p: &Page, dir: Dir) -> String {
        p.chunks.iter().filter(|c| c.dir == dir).map(|c| String::from_utf8_lossy(&c.data).into_owned()).collect()
    }

    #[tokio::test]
    async fn two_pcs_see_the_same_port() {
        let ports = Ports::default();
        assert!(!ports.page("k", "A", 0, Duration::ZERO).await.open);
        ports.open("k", "1-1", "demo", &line(9600), "A", || Ok(Box::new(Fake::new()))).unwrap();
        // Il secondo si unisce: la porta non si riapre.
        ports.open("k", "1-1", "demo", &line(9600), "B", || panic!("riaperta")).unwrap();
        ports.send("k", "B", b"M105\n".to_vec()).unwrap();
        let (mut seq, mut got, mut sent) = (0, String::new(), String::new());
        for _ in 0..40 {
            let p = ports.page("k", "A", seq, Duration::from_millis(300)).await;
            seq = p.seq;
            got += &text(&p, Dir::In);
            sent += &text(&p, Dir::Out);
            if got.contains("ok M105") && got.contains("temp:") {
                break;
            }
        }
        assert!(got.contains("ok M105\n") && got.contains("temp:"), "{got}");
        assert_eq!(sent, "M105\n");
        ports.free("1-1");
        let p = ports.page("k", "A", seq, Duration::ZERO).await;
        assert!(!p.open && p.error.is_none());
        assert!(ports.send("k", "B", vec![1]).is_err());
        assert!(ports.open("k", "1-1", "demo", &line(3), "A", || panic!()).is_err());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_real_tty() {
        use std::io::{Read, Write};
        use std::os::fd::FromRawFd;
        let (mut m, mut s, mut name) = (0, 0, [0 as libc::c_char; 64]);
        // SAFETY: puntatori a variabili locali, nome più corto del buffer.
        let mut far = unsafe {
            assert_eq!(libc::openpty(&mut m, &mut s, name.as_mut_ptr(), std::ptr::null_mut(), std::ptr::null_mut()), 0);
            // Le prove in parallelo avviano altri programmi: non devono tenerla aperta.
            libc::fcntl(m, libc::F_SETFD, libc::FD_CLOEXEC);
            libc::fcntl(s, libc::F_SETFD, libc::FD_CLOEXEC);
            std::fs::File::from_raw_fd(m)
        };
        let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned();
        let ports = Ports::default();
        // 250000: una velocità fuori elenco.
        ports.open("k", "1-1", &path, &line(250_000), "A", || system(&path, &line(250_000))).unwrap();
        far.write_all(b"peso\xff 12.5 kg\r\n").unwrap();
        let p = ports.page("k", "A", 1, Duration::from_secs(2)).await;
        assert_eq!(p.chunks.iter().flat_map(|c| c.data.clone()).collect::<Vec<_>>(), b"peso\xff 12.5 kg\r\n", "byte per byte, senza conversioni");
        ports.send("k", "A", b"T\r\n".to_vec()).unwrap();
        let mut b = [0; 3];
        far.read_exact(&mut b).unwrap();
        assert_eq!(&b, b"T\r\n");
        // Staccato: si chiude e dice perché.
        // SAFETY: descrittori aperti da openpty.
        unsafe { libc::close(s) };
        drop(far);
        let mut p = ports.page("k", "A", p.seq, Duration::from_secs(1)).await;
        for _ in 0..20 {
            if !p.open {
                break;
            }
            p = ports.page("k", "A", p.seq, Duration::from_millis(100)).await;
        }
        assert!(!p.open && p.error.is_some());
    }
}
