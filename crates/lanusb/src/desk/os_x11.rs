//! Linux (X11): movimenti e tasti grezzi con XInput 2, prese esclusive
//! mentre si comanda un altro PC, XTEST per eseguire quello che arriva.

use super::{keys, Area, Do, Ev, Push, Seen, Side};
use std::collections::HashSet;
use std::os::fd::{AsRawFd, BorrowedFd};
use std::sync::atomic::{AtomicI32, Ordering};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::xinput::{self, ConnectionExt as _, EventMask, XIEventMask};
use x11rb::protocol::xproto::{self, ConnectionExt as _, GrabMode, GrabStatus};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

/// Lato di chi scrive del campanello che sveglia il filo.
static BELL: AtomicI32 = AtomicI32::new(-1);

pub fn unsupported() -> Option<String> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
        return Some(lanusb_core::tr!("con Wayland non è permesso: all'accesso scegli la sessione «Xorg» (X11)", "not allowed on Wayland: choose the “Xorg” (X11) session when signing in").into());
    }
    None
}

pub fn wake() {
    let fd = BELL.load(Ordering::SeqCst);
    if fd >= 0 {
        // SAFETY: scrive un byte su un descrittore non bloccante nostro; se
        // nel frattempo è chiuso la chiamata fallisce e basta.
        unsafe { libc::write(fd, [1u8].as_ptr().cast(), 1) };
    }
}

struct Desk {
    c: RustConnection,
    /// Chi tiene mouse e tastiera: una seconda connessione, perché gli
    /// eventi grezzi non arrivano a quella che possiede la presa.
    holder: RustConnection,
    root: u32,
    blank: u32,
    grabbed: bool,
    /// Tasti e pulsanti premuti da chi ci comanda.
    held: HashSet<(bool, u8)>,
    /// Da che parte è entrato, e quanto manca al pixel intero.
    guest: Option<Side>,
    wheel: (i32, i32),
}

type R<T> = Result<T, Box<dyn std::error::Error>>;

impl Desk {
    fn open() -> R<Self> {
        let (mut c, n) = x11rb::connect(None)?;
        let root = c.setup().roots[n].root;
        for (name, x) in [("XInputExtension", xinput::X11_EXTENSION_NAME), ("XTEST", x11rb::protocol::xtest::X11_EXTENSION_NAME)] {
            if c.extension_information(x)?.is_none() {
                return Err(format!("{name}?").into());
            }
        }
        let v = c.xinput_xi_query_version(2, 2)?.reply()?;
        if (v.major_version, v.minor_version) < (2, 1) {
            return Err("XInput 2.1?".into());
        }
        c.xtest_get_version(2, 2)?.reply()?;
        let mask = XIEventMask::RAW_MOTION | XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE | XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE;
        // 1 = tutti i dispositivi principali.
        c.xinput_xi_select_events(root, &[EventMask { deviceid: 1, mask: vec![mask] }])?.check()?;
        let (holder, _) = x11rb::connect(None)?;
        let c1 = std::mem::replace(&mut c, holder);
        let (pix, blank) = (c.generate_id()?, c.generate_id()?);
        c.create_pixmap(1, pix, root, 1, 1)?;
        let gc = c.generate_id()?;
        c.create_gc(gc, pix, &xproto::CreateGCAux::new().foreground(0))?;
        c.poly_fill_rectangle(pix, gc, &[xproto::Rectangle { x: 0, y: 0, width: 1, height: 1 }])?;
        c.create_cursor(blank, pix, pix, 0, 0, 0, 0, 0, 0, 0, 0)?;
        c.free_gc(gc)?;
        c.free_pixmap(pix)?;
        c.flush()?;
        Ok(Self { c: c1, holder: c, root, blank, grabbed: false, held: HashSet::new(), guest: None, wheel: (0, 0) })
    }

    fn area(&self) -> R<Area> {
        let g = self.c.get_geometry(self.root)?.reply()?;
        Ok(Area { x: 0, y: 0, w: g.width.into(), h: g.height.into() })
    }

    fn pointer(&self) -> R<(i32, i32)> {
        let p = self.c.query_pointer(self.root)?.reply()?;
        Ok((p.root_x.into(), p.root_y.into()))
    }

    fn put(&self, (x, y): (i32, i32)) -> R<()> {
        self.c.xtest_fake_input(xproto::MOTION_NOTIFY_EVENT, 0, 0, self.root, x as i16, y as i16, 0)?;
        self.c.flush()?;
        Ok(())
    }

    fn grab(&mut self) -> R<bool> {
        let m = xproto::EventMask::BUTTON_PRESS | xproto::EventMask::BUTTON_RELEASE | xproto::EventMask::POINTER_MOTION;
        let p = self.holder.grab_pointer(false, self.root, m, GrabMode::ASYNC, GrabMode::ASYNC, x11rb::NONE, self.blank, x11rb::CURRENT_TIME)?.reply()?;
        let k = self.holder.grab_keyboard(false, self.root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?.reply()?;
        self.grabbed = p.status == GrabStatus::SUCCESS && k.status == GrabStatus::SUCCESS;
        if !self.grabbed {
            self.free()?;
        }
        Ok(self.grabbed)
    }

    fn free(&mut self) -> R<()> {
        self.holder.ungrab_pointer(x11rb::CURRENT_TIME)?;
        self.holder.ungrab_keyboard(x11rb::CURRENT_TIME)?;
        // La risposta svuota anche la posta di questa connessione.
        self.holder.get_input_focus()?.reply()?;
        while self.holder.poll_for_event()?.is_some() {}
        self.grabbed = false;
        Ok(())
    }

    fn fake(&mut self, key: bool, code: u8, down: bool) -> R<()> {
        // Un tasto rilasciato che non avevamo premuto non è nostro.
        if down {
            self.held.insert((key, code));
        } else if !self.held.remove(&(key, code)) {
            return Ok(());
        }
        let kind = match (key, down) {
            (true, true) => xproto::KEY_PRESS_EVENT,
            (true, false) => xproto::KEY_RELEASE_EVENT,
            (false, true) => xproto::BUTTON_PRESS_EVENT,
            (false, false) => xproto::BUTTON_RELEASE_EVENT,
        };
        self.c.xtest_fake_input(kind, code, 0, self.root, 0, 0, 0)?;
        self.c.flush()?;
        Ok(())
    }

    fn release(&mut self) -> R<()> {
        for (key, code) in self.held.clone() {
            self.fake(key, code, false)?;
        }
        self.guest = None;
        self.wheel = (0, 0);
        Ok(())
    }

    /// Scrive un testo: i caratteri della tastiera di questo PC con i loro
    /// tasti, gli altri prestando per un attimo dei tasti che non servono.
    fn text(&mut self, s: &str) -> R<()> {
        let (lo, hi) = (self.c.setup().min_keycode, self.c.setup().max_keycode);
        let map = self.c.get_keyboard_mapping(lo, hi - lo + 1)?.reply()?;
        let per = usize::from(map.keysyms_per_keycode).max(1);
        let mut free: Vec<u8> = map.keysyms.chunks(per).enumerate().filter(|(_, k)| k.iter().all(|s| *s == 0)).map(|(i, _)| lo + i as u8).collect();
        let shift = map.keysyms.chunks(per).position(|k| k[0] == 0xFFE1).map(|i| lo + i as u8);
        let mut lent: Vec<(u32, u8)> = Vec::new();
        for ch in s.chars() {
            let sym = match ch {
                '\n' => 0xFF0D,
                '\t' => 0xFF09,
                c if c.is_control() => continue,
                c if (c as u32) < 0x100 => c as u32,
                c => 0x0100_0000 | c as u32,
            };
            let at = |level: usize| map.keysyms.chunks(per).position(|k| k.get(level) == Some(&sym)).map(|i| lo + i as u8);
            let (code, up) = if let Some(k) = at(0) {
                (k, false)
            } else if let (Some(k), true) = (at(1), shift.is_some()) {
                (k, true)
            } else if let Some((_, k)) = lent.iter().find(|l| l.0 == sym) {
                (*k, false)
            } else {
                // Finiti i tasti liberi si riusa il primo prestato.
                let Some(k) = free.pop().or_else(|| (!lent.is_empty()).then(|| lent.remove(0).1)) else { continue };
                self.c.change_keyboard_mapping(1, k, 2, &[sym, sym])?;
                self.c.get_input_focus()?.reply()?;
                // I programmi rileggono la tastiera quando cambia.
                std::thread::sleep(std::time::Duration::from_millis(25));
                lent.push((sym, k));
                (k, false)
            };
            let sh = shift.filter(|_| up);
            for (k, down) in sh.map(|k| (k, true)).into_iter().chain([(code, true), (code, false)]).chain(sh.map(|k| (k, false))) {
                self.fake(true, k, down)?;
            }
        }
        if !lent.is_empty() {
            self.c.get_input_focus()?.reply()?;
            std::thread::sleep(std::time::Duration::from_millis(60));
            for (_, k) in lent {
                self.c.change_keyboard_mapping(1, k, 1, &[0])?;
            }
            self.c.flush()?;
        }
        Ok(())
    }

    /// Esegue quello che arriva. `Some(at)`: il puntatore è tornato indietro.
    fn play(&mut self, e: Ev, push: &mut Push) -> R<Option<f32>> {
        match e {
            Ev::Enter { side, at } => {
                self.release()?;
                self.guest = Some(side.opposite());
                *push = Push::default();
                self.put(self.area()?.on(side.opposite(), at))?;
            }
            Ev::Move { x, y } => {
                let (a, (px, py)) = (self.area()?, self.pointer()?);
                let to = a.clamp(px + x, py + y);
                self.put(to)?;
                let back = self.guest.filter(|_| self.held.is_empty());
                if let Some(s) = back.and_then(|b| push.step(&a, &[b], to.0, to.1, x, y)) {
                    self.release()?;
                    return Ok(Some(a.along(s, to.0, to.1)));
                }
            }
            Ev::Button { b, down } if (1..=3).contains(&b) || (8..=9).contains(&b) => self.fake(false, b, down)?,
            Ev::Wheel { x, y } => {
                (self.wheel.0, self.wheel.1) = (self.wheel.0 + x, self.wheel.1 + y);
                let (nx, ny) = (self.wheel.0 / 120, self.wheel.1 / 120);
                (self.wheel.0, self.wheel.1) = (self.wheel.0 % 120, self.wheel.1 % 120);
                for (n, neg, pos) in [(ny, 5, 4), (nx, 6, 7)] {
                    for _ in 0..n.unsigned_abs().min(20) {
                        let b = if n < 0 { neg } else { pos };
                        self.fake(false, b, true)?;
                        self.fake(false, b, false)?;
                    }
                }
            }
            Ev::Key { k, down } if k < 248 => self.fake(true, k as u8 + 8, down)?,
            Ev::Take => self.release()?,
            Ev::Text { s } => self.text(&s)?,
            Ev::Quit => self.release()?,
            _ => {}
        }
        Ok(None)
    }
}

/// Movimento di un evento grezzo, con l'accelerazione del sistema.
fn delta(e: &xinput::RawMotionEvent) -> (f64, f64) {
    let (mut out, mut i) = ((0.0, 0.0), 0);
    for bit in 0..e.valuator_mask.len() * 32 {
        if e.valuator_mask[bit / 32] & (1 << (bit % 32)) == 0 {
            continue;
        }
        let v = e.axisvalues.get(i).map_or(0.0, |v| f64::from(v.integral) + f64::from(v.frac) / 4_294_967_296.0);
        match bit {
            0 => out.0 = v,
            1 => out.1 = v,
            _ => {}
        }
        i += 1;
    }
    out
}

pub fn run(rx: std::sync::mpsc::Receiver<Do>, out: impl Fn(Seen) -> bool + Send + 'static) -> Result<(), String> {
    if let Some(e) = unsupported() {
        return Err(e);
    }
    let mut d = Desk::open().map_err(|e| lanusb_core::tr!(format!("sessione grafica non disponibile: {e}"), format!("graphical session not available: {e}")))?;
    let mut bell = [0i32; 2];
    // SAFETY: due descrittori nuovi in `bell`, chiusi in fondo.
    if unsafe { libc::pipe2(bell.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let old = BELL.swap(bell[1], Ordering::SeqCst);
    debug_assert!(old != bell[1]);
    let r = turn(&mut d, &rx, &out, bell[0]);
    let _ = d.release();
    let _ = d.free();
    let _ = BELL.compare_exchange(bell[1], -1, Ordering::SeqCst, Ordering::SeqCst);
    // SAFETY: aperti qui sopra e non più usati.
    unsafe {
        libc::close(bell[0]);
        libc::close(bell[1]);
    }
    r.map_err(|e| lanusb_core::tr!(format!("sessione grafica chiusa: {e}"), format!("graphical session closed: {e}")))
}

fn turn(d: &mut Desk, rx: &std::sync::mpsc::Receiver<Do>, out: &(impl Fn(Seen) -> bool + Send + 'static), bell: i32) -> R<()> {
    let mut sides: Vec<Side> = Vec::new();
    let (mut push, mut back) = (Push::default(), Push::default());
    let mut rest = (0.0, 0.0);
    // Ctrl e Alt giù su questo PC, per Ctrl+Alt+Home.
    let mut down: HashSet<u16> = HashSet::new();
    // SAFETY: descrittore della connessione, vivo quanto `d`.
    let x = unsafe { BorrowedFd::borrow_raw(d.c.stream().as_raw_fd()) }.as_raw_fd();
    loop {
        loop {
            match rx.try_recv() {
                Ok(Do::Edges(s)) => sides = s,
                Ok(Do::Grab) => {
                    rest = (0.0, 0.0);
                    // Un menu aperto tiene il mouse: si resta qui.
                    if !d.grab()? && !out(Seen::Home) {
                        return Ok(());
                    }
                }
                Ok(Do::Free(at)) => {
                    d.free()?;
                    if let Some((s, at)) = at {
                        d.put(d.area()?.on(s, at))?;
                    }
                    push = Push::default();
                    down.clear();
                }
                Ok(Do::Play(e)) => {
                    if let Some(at) = d.play(e, &mut back)? {
                        if !out(Seen::Left { at }) {
                            return Ok(());
                        }
                    }
                }
                Ok(Do::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        while d.grabbed && d.holder.poll_for_event()?.is_some() {}
        // Tutti gli eventi arrivati, i movimenti sommati.
        let (mut dx, mut dy) = (0.0, 0.0);
        while let Some(e) = d.c.poll_for_event()? {
            let seen = match e {
                Event::XinputRawMotion(m) => {
                    let (a, b) = delta(&m);
                    (dx, dy) = (dx + a, dy + b);
                    continue;
                }
                Event::XinputRawButtonPress(b) | Event::XinputRawButtonRelease(b) => {
                    let press = b.event_type == xinput::RAW_BUTTON_PRESS_EVENT;
                    match (b.detail, press) {
                        (4, true) => Ev::Wheel { x: 0, y: 120 },
                        (5, true) => Ev::Wheel { x: 0, y: -120 },
                        (6, true) => Ev::Wheel { x: -120, y: 0 },
                        (7, true) => Ev::Wheel { x: 120, y: 0 },
                        (n @ (1..=3 | 8 | 9), _) => Ev::Button { b: n as u8, down: press },
                        _ => continue,
                    }
                }
                Event::XinputRawKeyPress(k) | Event::XinputRawKeyRelease(k) => {
                    let press = k.event_type == xinput::RAW_KEY_PRESS_EVENT;
                    let code = k.detail.saturating_sub(8) as u16;
                    if !press {
                        down.remove(&code);
                    } else if keys::CTRL.contains(&code) || keys::ALT.contains(&code) {
                        down.insert(code);
                    }
                    let has = |v: [u16; 2]| v.iter().any(|c| down.contains(c));
                    if press && d.grabbed && code == keys::HOME && has(keys::CTRL) && has(keys::ALT) {
                        d.free()?;
                        if !out(Seen::Home) {
                            return Ok(());
                        }
                        continue;
                    }
                    Ev::Key { k: code, down: press }
                }
                _ => continue,
            };
            if d.grabbed && !out(Seen::Input(seen)) {
                return Ok(());
            }
        }
        if (dx, dy) != (0.0, 0.0) {
            (dx, dy) = (dx + rest.0, dy + rest.1);
            let (ix, iy) = (dx.trunc() as i32, dy.trunc() as i32);
            rest = (dx.fract(), dy.fract());
            if d.grabbed {
                if (ix, iy) != (0, 0) && !out(Seen::Input(Ev::Move { x: ix, y: iy })) {
                    return Ok(());
                }
            } else if !sides.is_empty() && d.guest.is_none() {
                let (a, p) = (d.area()?, d.c.query_pointer(d.root)?.reply()?);
                let (px, py) = (i32::from(p.root_x), i32::from(p.root_y));
                // Non a metà di un trascinamento.
                let drag = u16::from(p.mask) & u16::from(xproto::KeyButMask::BUTTON1 | xproto::KeyButMask::BUTTON2 | xproto::KeyButMask::BUTTON3) != 0;
                if let Some(side) = push.step(&a, &sides, px, py, ix, iy).filter(|_| !drag) {
                    if !out(Seen::Edge { side, at: a.along(side, px, py) }) {
                        return Ok(());
                    }
                }
            }
            // Le richieste qui sopra possono aver già letto altri eventi.
            continue;
        }
        let mut fds = [libc::pollfd { fd: x, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: bell, events: libc::POLLIN, revents: 0 }];
        // SAFETY: due descrittori vivi e un vettore di due elementi.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
        if fds[1].revents != 0 {
            let mut b = [0u8; 64];
            // SAFETY: legge al massimo quanto sta in `b`, senza bloccare.
            unsafe { while libc::read(bell, b.as_mut_ptr().cast(), 64) == 64 {} }
        }
        if fds[0].revents & (libc::POLLHUP | libc::POLLERR) != 0 {
            return Err("X11".into());
        }
    }
}
