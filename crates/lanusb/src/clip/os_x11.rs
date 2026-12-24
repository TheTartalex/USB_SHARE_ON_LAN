//! Appunti di Linux (X11, e Wayland attraverso Xwayland): un filo con una
//! finestra invisibile che viene avvisata quando gli appunti cambiano e
//! risponde a chi incolla.

use super::{Cmd, Content, HTML, PNG, RTF, TEXT};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{Atom, AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent, SelectionRequestEvent, Window, WindowClass, SELECTION_NOTIFY_EVENT};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CLIPBOARD, TARGETS, INCR, UTF8_STRING, TEXT, LANUSB_DATA,
        PLAIN: b"text/plain", PLAIN_UTF8: b"text/plain;charset=utf-8",
        HTML: b"text/html", RTF: b"text/rtf", RTF2: b"application/rtf", PNG: b"image/png",
        URI: b"text/uri-list", GNOME: b"x-special/gnome-copied-files", KDE_CUT: b"application/x-kde-cutselection",
        SECRET: b"x-kde-passwordManagerHint",
    }
}

/// Oltre questa misura si passa a pezzi.
const PIECE: usize = 200 * 1024;

struct Clip {
    c: RustConnection,
    win: Window,
    a: Atoms,
    /// Eventi arrivati mentre si aspettava altro.
    late: VecDeque<Event>,
    /// Quello che offre questo PC (arrivato da un altro).
    own: HashMap<Atom, (Atom, Vec<u8>)>,
    /// Consegne a pezzi in corso.
    sending: HashMap<(Window, Atom), (Atom, Vec<u8>, usize)>,
}

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

pub fn run(rx: std::sync::mpsc::Receiver<Cmd>, images: bool, mut copied: impl FnMut(Content)) -> Result<(), String> {
    let (c, screen) = x11rb::connect(None).map_err(|x| lanusb_core::tr!(format!("sessione grafica non raggiungibile ({x})"), format!("graphical session not reachable ({x})")))?;
    let root = c.setup().roots[screen].root;
    let win = c.generate_id().map_err(e)?;
    c.create_window(0, win, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE)).map_err(e)?;
    let a = Atoms::new(&c).map_err(e)?.reply().map_err(e)?;
    c.xfixes_query_version(5, 0).map_err(e)?.reply().map_err(e)?;
    c.xfixes_select_selection_input(win, a.CLIPBOARD, SelectionEventMask::SET_SELECTION_OWNER).map_err(e)?;
    c.flush().map_err(e)?;

    // Gli ordini svegliano il filo attraverso un tubo.
    let (mut wake_rx, mut wake_tx) = std::os::unix::net::UnixStream::pair().map_err(e)?;
    wake_rx.set_nonblocking(true).map_err(e)?;
    let (tx2, orders) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for c in rx {
            let stop = matches!(c, Cmd::Stop);
            if tx2.send(c).is_err() || wake_tx.write_all(&[1]).is_err() || stop {
                return;
            }
        }
    });

    let mut me = Clip { c, win, a, late: VecDeque::new(), own: HashMap::new(), sending: HashMap::new() };
    loop {
        while let Ok(o) = orders.try_recv() {
            match o {
                Cmd::Stop => return Ok(()),
                Cmd::Set(c) => me.offer(c)?,
            }
        }
        let next = match me.late.pop_front() {
            Some(x) => Some(x),
            None => me.c.poll_for_event().map_err(e)?,
        };
        let Some(ev) = next else {
            me.c.flush().map_err(e)?;
            let mut p = [libc::pollfd { fd: me.c.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: wake_rx.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            // SAFETY: due descrittori validi per tutta la chiamata.
            unsafe { libc::poll(p.as_mut_ptr(), 2, 30_000) };
            let mut b = [0u8; 64];
            while wake_rx.read(&mut b).is_ok_and(|n| n > 0) {}
            continue;
        };
        match ev {
            Event::XfixesSelectionNotify(n) if n.selection == me.a.CLIPBOARD => {
                if n.owner == me.win || n.owner == x11rb::NONE {
                    continue;
                }
                me.own.clear();
                // Un'altra copia già arrivata: vale quella.
                if me.late.iter().any(|x| matches!(x, Event::XfixesSelectionNotify(_))) {
                    continue;
                }
                if let Some(c) = me.read(n.timestamp, images)? {
                    copied(c);
                }
            }
            Event::SelectionClear(_) => me.own.clear(),
            Event::SelectionRequest(r) => me.answer(&r)?,
            Event::PropertyNotify(p) if p.state == Property::DELETE => me.next_piece(p.window, p.atom)?,
            _ => {}
        }
    }
}

impl Clip {
    /// Aspetta un evento; gli altri restano per dopo.
    fn wait(&mut self, until: Instant, want: impl Fn(&Event) -> bool) -> Result<Option<Event>, String> {
        loop {
            while let Some(ev) = self.c.poll_for_event().map_err(e)? {
                if want(&ev) {
                    return Ok(Some(ev));
                }
                self.late.push_back(ev);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.c.flush().map_err(e)?;
            let mut p = libc::pollfd { fd: self.c.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: un descrittore valido per tutta la chiamata.
            unsafe { libc::poll(&mut p, 1, left.as_millis().clamp(1, 1000) as i32) };
        }
    }

    /// Chiede gli appunti in un formato.
    fn get(&mut self, target: Atom, time: u32) -> Result<Option<Vec<u8>>, String> {
        let (win, prop, sel) = (self.win, self.a.LANUSB_DATA, self.a.CLIPBOARD);
        self.c.delete_property(win, prop).map_err(e)?;
        self.c.convert_selection(win, sel, target, prop, time).map_err(e)?;
        let got = self.wait(Instant::now() + Duration::from_secs(2), |x| matches!(x, Event::SelectionNotify(n) if n.requestor == win && n.target == target))?;
        let Some(Event::SelectionNotify(n)) = got else { return Ok(None) };
        if n.property == x11rb::NONE {
            return Ok(None);
        }
        let r = self.c.get_property(true, win, prop, AtomEnum::ANY, 0, u32::MAX / 4).map_err(e)?.reply().map_err(e)?;
        if r.type_ != self.a.INCR {
            return Ok(Some(r.value));
        }
        let mut all = Vec::new();
        // Gli avvisi di prima sulla stessa proprietà non sono pezzi.
        self.late.retain(|x| !matches!(x, Event::PropertyNotify(p) if p.window == win && p.atom == prop));
        loop {
            let ev = self.wait(Instant::now() + Duration::from_secs(5), |x| matches!(x, Event::PropertyNotify(p) if p.window == win && p.atom == prop && p.state == Property::NEW_VALUE))?;
            if ev.is_none() || all.len() as u64 > super::MAX_MEMORY {
                return Ok(None);
            }
            let r = self.c.get_property(true, win, prop, AtomEnum::ANY, 0, u32::MAX / 4).map_err(e)?.reply().map_err(e)?;
            if r.type_ == x11rb::NONE {
                // Avviso rimasto indietro: il pezzo era già stato letto.
                continue;
            }
            if r.value.is_empty() {
                return Ok(Some(all));
            }
            all.extend_from_slice(&r.value);
        }
    }

    fn read(&mut self, time: u32, images: bool) -> Result<Option<Content>, String> {
        let Some(t) = self.get(self.a.TARGETS, time)? else { return Ok(None) };
        let t: Vec<Atom> = t.chunks_exact(4).map(|b| u32::from_ne_bytes([b[0], b[1], b[2], b[3]])).collect();
        let a = self.a;
        let first = |l: &[Atom]| l.iter().copied().find(|x| t.contains(x));
        // Password: chi le gestisce lo segnala.
        if t.contains(&a.SECRET) && self.get(a.SECRET, time)?.is_some_and(|v| v.starts_with(b"secret")) {
            return Ok(None);
        }
        if t.contains(&a.URI) {
            let files: Vec<PathBuf> = self.get(a.URI, time)?.map(|v| from_uris(&String::from_utf8_lossy(&v))).unwrap_or_default();
            if !files.is_empty() {
                return Ok(Some(Content { formats: vec![], files }));
            }
        }
        let mut c = Content::default();
        if let Some(x) = first(&[a.UTF8_STRING, a.PLAIN_UTF8, a.PLAIN, AtomEnum::STRING.into()]) {
            if let Some(v) = self.get(x, time)? {
                let v = if x == u32::from(AtomEnum::STRING) { v.iter().map(|&b| char::from(b)).collect::<String>().into_bytes() } else { String::from_utf8_lossy(&v).trim_end_matches('\0').as_bytes().to_vec() };
                c.formats.push((TEXT.into(), v));
            }
        }
        if t.contains(&a.HTML) {
            if let Some(v) = self.get(a.HTML, time)? {
                c.formats.push((HTML.into(), utf8(&v)));
            }
        }
        if let Some(x) = first(&[a.RTF, a.RTF2]) {
            if let Some(v) = self.get(x, time)? {
                c.formats.push((RTF.into(), v));
            }
        }
        let text = c.formats.iter().any(|f| f.0 == TEXT && !f.1.is_empty());
        if images && !text && t.contains(&a.PNG) {
            if let Some(v) = self.get(a.PNG, time)? {
                c.formats.push((PNG.into(), v));
            }
        }
        Ok(Some(c))
    }

    /// Mette a disposizione quello che è arrivato da un altro PC.
    fn offer(&mut self, c: Content) -> Result<(), String> {
        let a = self.a;
        self.own.clear();
        for (m, b) in c.formats {
            match m.as_str() {
                TEXT => {
                    for t in [a.UTF8_STRING, a.PLAIN_UTF8, a.PLAIN, a.TEXT, AtomEnum::STRING.into()] {
                        let ty = if t == a.TEXT { a.UTF8_STRING } else { t };
                        self.own.insert(t, (ty, b.clone()));
                    }
                }
                HTML => drop(self.own.insert(a.HTML, (a.HTML, b))),
                RTF => {
                    self.own.insert(a.RTF2, (a.RTF2, b.clone()));
                    self.own.insert(a.RTF, (a.RTF, b));
                }
                PNG => drop(self.own.insert(a.PNG, (a.PNG, b))),
                _ => {}
            }
        }
        if !c.files.is_empty() {
            let uris: Vec<String> = c.files.iter().map(|f| to_uri(f)).collect();
            self.own.insert(a.URI, (a.URI, (uris.join("\r\n") + "\r\n").into_bytes()));
            self.own.insert(a.GNOME, (a.GNOME, format!("copy\n{}", uris.join("\n")).into_bytes()));
            self.own.insert(a.KDE_CUT, (a.KDE_CUT, b"0".to_vec()));
            let plain = c.files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n").into_bytes();
            self.own.insert(a.UTF8_STRING, (a.UTF8_STRING, plain));
        }
        if self.own.is_empty() {
            return Ok(());
        }
        self.c.set_selection_owner(self.win, a.CLIPBOARD, x11rb::CURRENT_TIME).map_err(e)?;
        self.c.flush().map_err(e)
    }

    /// Qualcuno incolla.
    fn answer(&mut self, r: &SelectionRequestEvent) -> Result<(), String> {
        let prop = if r.property == x11rb::NONE { r.target } else { r.property };
        let mut ok = true;
        if r.target == self.a.TARGETS {
            let mut l: Vec<u32> = self.own.keys().copied().collect();
            l.sort_unstable();
            l.push(self.a.TARGETS);
            self.c.change_property32(PropMode::REPLACE, r.requestor, prop, AtomEnum::ATOM, &l).map_err(e)?;
        } else if let Some((ty, b)) = self.own.get(&r.target).cloned() {
            if b.len() > PIECE {
                self.c.change_window_attributes(r.requestor, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE)).map_err(e)?;
                self.c.change_property32(PropMode::REPLACE, r.requestor, prop, self.a.INCR, &[b.len() as u32]).map_err(e)?;
                self.sending.insert((r.requestor, prop), (ty, b, 0));
            } else {
                self.c.change_property8(PropMode::REPLACE, r.requestor, prop, ty, &b).map_err(e)?;
            }
        } else {
            ok = false;
        }
        let n = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: r.time, requestor: r.requestor, selection: r.selection, target: r.target, property: if ok { prop } else { x11rb::NONE } };
        self.c.send_event(false, r.requestor, EventMask::NO_EVENT, n).map_err(e)?;
        self.c.flush().map_err(e)
    }

    fn next_piece(&mut self, w: Window, prop: Atom) -> Result<(), String> {
        let Some((ty, b, at)) = self.sending.get_mut(&(w, prop)) else { return Ok(()) };
        let end = (*at + PIECE).min(b.len());
        self.c.change_property8(PropMode::REPLACE, w, prop, *ty, &b[*at..end]).map_err(e)?;
        // Un pezzo vuoto chiude la consegna.
        let last = *at == end;
        *at = end;
        if last {
            self.sending.remove(&(w, prop));
        }
        self.c.flush().map_err(e)
    }
}

/// Alcuni programmi (Firefox) danno l'HTML in UTF-16.
fn utf8(b: &[u8]) -> Vec<u8> {
    let b = b.strip_prefix(b"\xff\xfe").unwrap_or(b);
    if b.len() >= 4 && b[1] == 0 && b[3] == 0 {
        let u: Vec<u16> = b.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).collect();
        return String::from_utf16_lossy(&u).trim_end_matches('\0').as_bytes().to_vec();
    }
    String::from_utf8_lossy(b).trim_end_matches('\0').as_bytes().to_vec()
}

fn to_uri(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(char::from(b));
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s
}

fn from_uris(t: &str) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    t.lines()
        .filter_map(|l| l.trim().strip_prefix("file://"))
        // `file://nome-pc/…`: il nome del PC non serve.
        .filter_map(|l| l.find('/').map(|i| &l[i..]))
        .map(|l| {
            let (b, mut out, mut i) = (l.as_bytes(), Vec::new(), 0);
            while i < b.len() {
                match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
                    (b'%', Some(v)) => {
                        out.push(v);
                        i += 3;
                    }
                    (c, _) => {
                        out.push(c);
                        i += 1;
                    }
                }
            }
            PathBuf::from(std::ffi::OsString::from_vec(out))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uris_and_utf16() {
        let p = PathBuf::from("/home/x/Foto è 100%/a b.jpg");
        assert_eq!(to_uri(&p), "file:///home/x/Foto%20%C3%A8%20100%25/a%20b.jpg");
        assert_eq!(from_uris(&format!("{}\r\nhttp://altro\r\nfile://pc/tmp/x\r\n", to_uri(&p))), [p, "/tmp/x".into()]);
        let w: Vec<u8> = "<b>è</b>".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(utf8(&w), "<b>è</b>".as_bytes());
        assert_eq!(utf8("<b>è</b>".as_bytes()), "<b>è</b>".as_bytes());
    }
}
