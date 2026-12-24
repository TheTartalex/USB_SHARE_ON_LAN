//! Windows: ganci di basso livello su mouse e tastiera (gli stessi che usano
//! i programmi di questo tipo) e `SendInput` per eseguire quello che arriva.
//!
//! I ganci devono rispondere in pochi millisecondi, altrimenti il mouse di
//! tutto il PC rallenta: guardano due numeri e mandano un messaggio, niente
//! rete né file. Se il filo si ferma Windows li toglie da solo.

use super::{keys, Area, Do, Ev, Push, Seen, Side};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Instant;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
    MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static THREAD: AtomicU32 = AtomicU32::new(0);
const WAKE: u32 = WM_APP + 7;
const PAUSE_VK: u16 = 0x13;

pub fn unsupported() -> Option<String> {
    None
}

pub fn wake() {
    let t = THREAD.load(Ordering::SeqCst);
    if t != 0 {
        // SAFETY: messaggio senza dati a un filo; se non c'è più fallisce.
        unsafe { PostThreadMessageW(t, WAKE, 0, 0) };
    }
}

/// Stato del filo: i ganci vengono chiamati qui, sullo stesso filo.
struct Hooks {
    out: Box<dyn Fn(Seen) -> bool>,
    sides: Vec<Side>,
    push: Push,
    /// Mouse e tastiera vanno all'altro PC.
    away: bool,
    /// Uscita chiesta, in attesa che l'altro risponda.
    asked: Option<Instant>,
    guest: Option<Side>,
    /// Premuti qui: il loro rilascio resta qui anche dopo il passaggio.
    keys: HashSet<u16>,
    buttons: HashSet<u8>,
}

thread_local! {
    static H: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn area() -> Area {
    // SAFETY: letture senza argomenti da riempire.
    unsafe { Area { x: GetSystemMetrics(SM_XVIRTUALSCREEN), y: GetSystemMetrics(SM_YVIRTUALSCREEN), w: GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1), h: GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1) } }
}

fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: struttura di chi chiama.
    (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

/// Con schermi di misure diverse il bordo vero è dove non c'è più nessuno
/// schermo, non il lato del rettangolo che li contiene.
fn open_edge(side: Side, x: i32, y: i32) -> bool {
    let p = match side {
        Side::Left => POINT { x: x - 2, y },
        Side::Right => POINT { x: x + 2, y },
        Side::Up => POINT { x, y: y - 2 },
        Side::Down => POINT { x, y: y + 2 },
    };
    // SAFETY: funzione di sola lettura.
    unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONULL) }.is_null()
}

/// Un gioco che tiene il puntatore nella sua finestra: non si esce.
fn clipped(a: &Area) -> bool {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: struttura di chi chiama.
    unsafe { GetClipCursor(&mut r) != 0 && (r.right - r.left < a.w || r.bottom - r.top < a.h) }
}

/// Area dello schermo in cui sta il punto, come se il suo bordo fosse
/// quello di tutto: serve a [`Push`], che guarda un rettangolo.
fn around(a: Area, sides: &[Side], x: i32, y: i32) -> Area {
    let (mut l, mut t, mut r, mut b) = (a.x, a.y, a.x + a.w, a.y + a.h);
    for s in sides.iter().filter(|s| open_edge(**s, x, y)) {
        match s {
            Side::Left => l = l.max(x),
            Side::Right => r = r.min(x + 1),
            Side::Up => t = t.max(y),
            Side::Down => b = b.min(y + 1),
        }
    }
    Area { x: l, y: t, w: r - l, h: b - t }
}

/// Tasto o pulsante premuto adesso (codice virtuale).
fn pressed(vk: i32) -> bool {
    // SAFETY: funzione di sola lettura.
    (unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(vk) }) < 0
}

/// `true`: l'evento non va ai programmi di questo PC.
fn on_mouse(h: &mut Hooks, msg: u32, m: &MSLLHOOKSTRUCT) -> bool {
    let hi = (m.mouseData >> 16) as u16;
    let button = match msg {
        WM_LBUTTONDOWN | WM_LBUTTONUP => 1,
        WM_MBUTTONDOWN | WM_MBUTTONUP => 2,
        WM_RBUTTONDOWN | WM_RBUTTONUP => 3,
        WM_XBUTTONDOWN | WM_XBUTTONUP => 7 + hi.clamp(1, 2) as u8,
        _ => 0,
    };
    if button != 0 {
        let down = matches!(msg, WM_LBUTTONDOWN | WM_MBUTTONDOWN | WM_RBUTTONDOWN | WM_XBUTTONDOWN);
        if !h.away {
            if down { h.buttons.insert(button) } else { h.buttons.remove(&button) };
            return false;
        }
        if !down && h.buttons.remove(&button) {
            return false;
        }
        (h.out)(Seen::Input(Ev::Button { b: button, down }));
        return true;
    }
    match msg {
        WM_MOUSEMOVE => {
            // Il puntatore non si è ancora mosso: la differenza è lo spostamento.
            let Some((cx, cy)) = cursor() else { return false };
            let (dx, dy) = (m.pt.x - cx, m.pt.y - cy);
            if h.away {
                if (dx, dy) != (0, 0) {
                    (h.out)(Seen::Input(Ev::Move { x: dx, y: dy }));
                }
                return true;
            }
            // Non a metà di un trascinamento.
            if h.guest.is_some() || h.sides.is_empty() || [1, 2, 4].into_iter().any(pressed) || h.asked.is_some_and(|t| t.elapsed().as_millis() < 400) {
                return false;
            }
            let all = area();
            let near = around(all, &h.sides, cx, cy);
            if let Some(side) = h.push.step(&near, &h.sides, cx, cy, dx, dy) {
                if !clipped(&all) {
                    h.asked = Some(Instant::now());
                    (h.out)(Seen::Edge { side, at: all.along(side, cx, cy) });
                }
            }
            false
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if h.away => {
            let d = i32::from(hi as i16);
            (h.out)(Seen::Input(if msg == WM_MOUSEWHEEL { Ev::Wheel { x: 0, y: d } } else { Ev::Wheel { x: d, y: 0 } }));
            true
        }
        _ => false,
    }
}

fn on_key(h: &mut Hooks, k: &KBDLLHOOKSTRUCT) -> bool {
    let down = k.flags & LLKHF_UP == 0;
    // Ctrl finto che Windows mette davanti ad AltGr: di là lo rifà da solo.
    if k.scanCode & 0x200 != 0 {
        return h.away;
    }
    let Some(code) = keys::from_scan((k.scanCode & 0xFF) as u16, k.flags & LLKHF_EXTENDED != 0) else { return false };
    if !h.away {
        if down { h.keys.insert(code) } else { h.keys.remove(&code) };
        return false;
    }
    if !down && h.keys.remove(&code) {
        return false;
    }
    if down && code == keys::HOME {
        let [ctrl, alt] = AWAY.with_borrow(|a| *a);
        if (ctrl || pressed(0x11)) && (alt || pressed(0x12)) {
            h.away = false;
            (h.out)(Seen::Home);
            return true;
        }
    }
    AWAY.with_borrow_mut(|a| {
        if keys::CTRL.contains(&code) {
            a[0] = down;
        } else if keys::ALT.contains(&code) {
            a[1] = down;
        }
    });
    (h.out)(Seen::Input(Ev::Key { k: code, down }));
    true
}

thread_local! {
    /// Ctrl e Alt tenuti giù mentre si comanda l'altro PC: qui Windows non
    /// li vede premuti, perché i ganci li hanno trattenuti.
    static AWAY: RefCell<[bool; 2]> = const { RefCell::new([false; 2]) };
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: con HC_ACTION `l` punta a questa struttura.
        let m = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
        // Quello che mandiamo noi (o un altro programma) passa.
        if m.flags & LLMHF_INJECTED == 0 && H.with(|h| h.try_borrow_mut().is_ok_and(|mut h| h.as_mut().is_some_and(|h| on_mouse(h, w as u32, m)))) {
            return 1;
        }
    }
    // SAFETY: come chiede Windows.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
}

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: con HC_ACTION `l` punta a questa struttura.
        let k = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        if k.flags & LLKHF_INJECTED == 0 && H.with(|h| h.try_borrow_mut().is_ok_and(|mut h| h.as_mut().is_some_and(|h| on_key(h, k)))) {
            return 1;
        }
    }
    // SAFETY: come chiede Windows.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
}

// ------------------------------------------------------------ comandato

/// Tasti e pulsanti premuti da chi ci comanda, e il tasto che si ripete.
#[derive(Default)]
struct Played {
    held: HashSet<u16>,
    buttons: HashSet<u8>,
    repeat: Option<(u16, Instant)>,
}

fn inject(i: INPUT) {
    // SAFETY: una struttura completa, della misura dichiarata.
    unsafe { SendInput(1, &i, std::mem::size_of::<INPUT>() as i32) };
}

fn send_mouse(data: i32, flags: u32) {
    inject(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 } } });
}

fn send_key(k: u16, down: bool) {
    let Some((scan, ext)) = keys::to_scan(k) else { return };
    let up = if down { 0 } else { KEYEVENTF_KEYUP };
    let ki = if k == keys::PAUSE {
        KEYBDINPUT { wVk: PAUSE_VK, wScan: scan, dwFlags: up, time: 0, dwExtraInfo: 0 }
    } else {
        KEYBDINPUT { wVk: 0, wScan: scan, dwFlags: KEYEVENTF_SCANCODE | up | if ext { KEYEVENTF_EXTENDEDKEY } else { 0 }, time: 0, dwExtraInfo: 0 }
    };
    inject(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } });
}

impl Played {
    fn button(&mut self, b: u8, down: bool) {
        if !(if down { self.buttons.insert(b) } else { self.buttons.remove(&b) }) {
            return;
        }
        let (data, on, off) = match b {
            1 => (0, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
            2 => (0, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
            3 => (0, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
            _ => (i32::from(b) - 7, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP),
        };
        send_mouse(data, if down { on } else { off });
    }

    fn release(&mut self) {
        self.repeat = None;
        for k in std::mem::take(&mut self.held) {
            send_key(k, false);
        }
        for b in self.buttons.clone() {
            self.button(b, false);
        }
    }

    /// `Some(at)`: il puntatore è tornato da dove era venuto.
    fn play(&mut self, e: Ev, guest: &mut Option<Side>, push: &mut Push) -> Option<f32> {
        match e {
            Ev::Enter { side, at } => {
                self.release();
                *guest = Some(side.opposite());
                *push = Push::default();
                let (x, y) = area().on(side.opposite(), at);
                // SAFETY: due numeri.
                unsafe { SetCursorPos(x, y) };
                // Una finestra a tutto schermo si accorge del puntatore solo
                // con un movimento vero.
                send_mouse(0, windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MOVE);
            }
            Ev::Move { x, y } => {
                let (px, py) = cursor()?;
                let all = area();
                let (tx, ty) = all.clamp(px + x, py + y);
                // SAFETY: due numeri; Windows lo tiene dentro uno schermo.
                unsafe { SetCursorPos(tx, ty) };
                send_mouse(0, windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MOVE);
                let back = (*guest).filter(|_| self.held.is_empty() && self.buttons.is_empty())?;
                let (cx, cy) = cursor()?;
                let near = around(all, &[back], cx, cy);
                let s = push.step(&near, &[back], cx, cy, x, y)?;
                self.release();
                *guest = None;
                return Some(all.along(s, cx, cy));
            }
            Ev::Button { b, down } if (1..=3).contains(&b) || (8..=9).contains(&b) => self.button(b, down),
            Ev::Wheel { x, y } => {
                if y != 0 {
                    send_mouse(y.clamp(-12_000, 12_000), MOUSEEVENTF_WHEEL);
                }
                if x != 0 {
                    send_mouse(x.clamp(-12_000, 12_000), MOUSEEVENTF_HWHEEL);
                }
            }
            Ev::Key { k, down } => {
                if down {
                    self.held.insert(k);
                    if !keys::modifier(k) {
                        self.repeat = Some((k, Instant::now()));
                    }
                } else if !self.held.remove(&k) {
                    return None;
                } else if self.repeat.is_some_and(|r| r.0 == k) {
                    self.repeat = None;
                }
                send_key(k, down);
            }
            Ev::Text { s } => {
                for u in s.encode_utf16() {
                    let (vk, scan, flag) = match u {
                        10 => (0x0D, 0, 0),
                        9 => (0x09, 0, 0),
                        0..=31 => continue,
                        u => (0, u, KEYEVENTF_UNICODE),
                    };
                    for up in [0, KEYEVENTF_KEYUP] {
                        inject(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flag | up, time: 0, dwExtraInfo: 0 } } });
                    }
                }
            }
            Ev::Quit | Ev::Take => {
                self.release();
                *guest = None;
            }
            _ => {}
        }
        None
    }
}

pub fn run(rx: std::sync::mpsc::Receiver<Do>, out: impl Fn(Seen) -> bool + Send + 'static) -> Result<(), String> {
    let broken = || std::io::Error::last_os_error().to_string();
    let out = std::rc::Rc::new(out);
    // SAFETY: impostazioni di questo filo soltanto.
    unsafe {
        // Coordinate vere anche con schermi ingranditi in modo diverso.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        // Crea la coda dei messaggi prima di dire a chi scrivere.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE);
        THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
    }
    let o2 = out.clone();
    H.set(Some(Hooks { out: Box::new(move |s| o2(s)), sides: vec![], push: Push::default(), away: false, asked: None, guest: None, keys: HashSet::new(), buttons: HashSet::new() }));
    struct Unhook(Vec<HHOOK>);
    impl Drop for Unhook {
        fn drop(&mut self) {
            for h in &self.0 {
                // SAFETY: ganci presi qui sotto, tolti una volta.
                unsafe { UnhookWindowsHookEx(*h) };
            }
            let _ = THREAD.compare_exchange(
                // SAFETY: senza argomenti.
                unsafe { GetCurrentThreadId() },
                0,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
            H.set(None);
        }
    }
    let mut hooks = Unhook(vec![]);
    for (id, f) in [(WH_MOUSE_LL, mouse as unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT), (WH_KEYBOARD_LL, keyboard)] {
        // SAFETY: funzioni di questo programma, tolte da `Unhook`.
        let h = unsafe { SetWindowsHookExW(id, Some(f), windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()), 0) };
        if h.is_null() {
            return Err(broken());
        }
        hooks.0.push(h);
    }
    let (mut played, mut back) = (Played::default(), Push::default());
    let with = |f: &mut dyn FnMut(&mut Hooks)| {
        H.with(|h| {
            if let Some(h) = h.borrow_mut().as_mut() {
                f(h);
            }
        })
    };
    loop {
        // SAFETY: `m` riempito da Windows; i ganci vengono chiamati qui dentro.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            let wait = if played.repeat.is_some() { 15 } else { 1000 };
            MsgWaitForMultipleObjectsEx(0, std::ptr::null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
        }
        loop {
            match rx.try_recv() {
                Ok(Do::Edges(s)) => with(&mut |h| h.sides.clone_from(&s)),
                Ok(Do::Grab) => {
                    AWAY.set([false; 2]);
                    with(&mut |h| h.away = true);
                }
                Ok(Do::Free(at)) => {
                    with(&mut |h| {
                        (h.away, h.push, h.asked) = (false, Push::default(), None);
                        // Rilasciati mentre erano di là: qui non risultano.
                        h.buttons.clear();
                        h.keys.clear();
                    });
                    if let Some((s, at)) = at {
                        let (x, y) = area().on(s, at);
                        // SAFETY: due numeri.
                        unsafe { SetCursorPos(x, y) };
                    }
                }
                Ok(Do::Play(e)) => {
                    let mut guest = None;
                    with(&mut |h| guest = h.guest);
                    let left = played.play(e, &mut guest, &mut back);
                    with(&mut |h| h.guest = guest);
                    if let Some(at) = left {
                        if !out(Seen::Left { at }) {
                            return Ok(());
                        }
                    }
                }
                Ok(Do::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    played.release();
                    return Ok(());
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
            }
        }
        // Tasto tenuto giù: mezzo secondo, poi trenta volte al secondo.
        if let Some((k, t)) = played.repeat {
            if t.elapsed().as_millis() >= 500 {
                send_key(k, true);
                played.repeat = Some((k, t + std::time::Duration::from_millis(33)));
            }
        }
    }
}
