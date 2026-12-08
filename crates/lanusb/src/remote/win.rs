//! Windows: finestra catturata con `PrintWindow` (anche se coperta da
//! altre), codificata in JPEG; input con messaggi alle finestre del
//! programma oppure con l'input vero di Windows (vedi [`route_input`]).
//!
//! Gira nell'agente, nella sessione dell'utente collegato.

#![allow(clippy::upper_case_acronyms)]

use super::{to_pixels, windows_vk, Surface, ViewerMsg, WindowInfo};
use bytes::Bytes;
use lanusb_core::autoshare::remoteapp::{route_input, InputMethod, InputRoute, RemoteAppConfig};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, ScreenToClient, SelectObject, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
};
use windows_sys::Win32::Storage::Xps::PrintWindow;
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetDoubleClickTime, GetLastInputInfo, MapVirtualKeyW, SendInput, INPUT, INPUT_0, KEYBDINPUT, LASTINPUTINFO, MOUSEINPUT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChildWindowFromPointEx, EnumWindows, GetGUIThreadInfo, GetSystemMetrics, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, PostMessageW, SetForegroundWindow,
    ShowWindow, GUITHREADINFO,
};

const PW_RENDERFULLCONTENT: u32 = 2;
const CWP_SKIP: u32 = 0x0001 | 0x0002 | 0x0004; // invisibili, disabilitate, trasparenti
const SW_SHOWNOACTIVATE: i32 = 4;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020A;
const INPUT_MOUSE: u32 = 0;
const INPUT_KEYBOARD: u32 = 1;
const KEYEVENTF_EXTENDEDKEY: u32 = 0x0001;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const KEYEVENTF_UNICODE: u32 = 0x0004;
const MOUSEEVENTF_MOVE: u32 = 0x0001;
const MOUSEEVENTF_WHEEL: u32 = 0x0800;
const MOUSEEVENTF_VIRTUALDESK: u32 = 0x4000;
const MOUSEEVENTF_ABSOLUTE: u32 = 0x8000;
/// Chi è al principale è fermo da tanto: si può usare l'input vero.
const LOCAL_IDLE_MS: u64 = 1500;
/// Un'immagine uguale alla precedente si rimanda solo ogni tanto.
const KEEPALIVE: Duration = Duration::from_secs(2);

fn dpi() {
    // Coordinate e immagini in pixel veri anche con la scala al 125-150 %.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn h(v: isize) -> HWND {
    v as HWND
}

fn rect_of(hwnd: HWND) -> Option<RECT> {
    let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    (unsafe { GetWindowRect(hwnd, &mut r) } != 0).then_some(r)
}

struct Find<'a> {
    pids: &'a [u32],
    found: isize,
    iconic: isize,
}

unsafe extern "system" fn enum_cb(hwnd: HWND, lp: LPARAM) -> BOOL {
    let f = &mut *(lp as *mut Find);
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if !f.pids.contains(&pid) {
        return 1;
    }
    if IsIconic(hwnd) != 0 {
        if f.iconic == 0 {
            f.iconic = hwnd as isize;
        }
        return 1;
    }
    match rect_of(hwnd) {
        Some(r) if r.right - r.left >= 50 && r.bottom - r.top >= 30 => {
            // In ordine dall'alto: la prima è quella in primo piano
            // (finestre di dialogo comprese).
            f.found = hwnd as isize;
            0
        }
        _ => 1,
    }
}

pub struct WinSurface {
    exe: String,
    pid: Option<u32>,
    method: InputMethod,
    hwnd: isize,
    rect: RECT,
    last_hash: u64,
    last_sent: Option<Instant>,
    /// Tasti del mouse premuti (MK_*), per i messaggi di movimento.
    buttons: usize,
    last_down: Option<(u8, i32, i32, u32)>,
    injected_at: u32,
}

impl WinSurface {
    pub fn new(app: &RemoteAppConfig, pid: Option<u32>) -> Self {
        Self {
            exe: app.exe.clone(),
            pid,
            method: app.input,
            hwnd: 0,
            rect: RECT { left: 0, top: 0, right: 0, bottom: 0 },
            last_hash: 0,
            last_sent: None,
            buttons: 0,
            last_down: None,
            injected_at: 0,
        }
    }

    fn size(&self) -> (u32, u32) {
        ((self.rect.right - self.rect.left).max(1) as u32, (self.rect.bottom - self.rect.top).max(1) as u32)
    }

    fn screen_point(&self, x: f64, y: f64) -> (i32, i32) {
        let (w, hh) = self.size();
        let (px, py) = to_pixels(x, y, w, hh);
        (self.rect.left + px, self.rect.top + py)
    }

    /// Millisecondi da quando chi è al principale ha toccato mouse o
    /// tastiera (l'input mandato da LanUSB non conta).
    fn local_idle_ms(&self) -> u64 {
        let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let now = unsafe { GetTickCount() };
        if unsafe { GetLastInputInfo(&mut li) } == 0 {
            return u64::MAX;
        }
        if self.injected_at != 0 && li.dwTime.wrapping_sub(self.injected_at) < 100 {
            return u64::MAX;
        }
        now.wrapping_sub(li.dwTime) as u64
    }

    fn capture(&self) -> Option<(Vec<u8>, u32, u32)> {
        let (w, hh) = self.size();
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            let mem = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = std::mem::zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(hh as i32), // dall'alto in basso
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0, // BI_RGB
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            };
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bmp = CreateDIBSection(mem, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            let mut out = None;
            if !bmp.is_null() && !bits.is_null() {
                let old = SelectObject(mem, bmp);
                let mut ok = PrintWindow(h(self.hwnd), mem, PW_RENDERFULLCONTENT) != 0;
                if !ok {
                    // Ripiego: la parte visibile sullo schermo.
                    ok = BitBlt(mem, 0, 0, w as i32, hh as i32, screen, self.rect.left, self.rect.top, SRCCOPY) != 0;
                }
                if ok {
                    let len = (w * hh * 4) as usize;
                    out = Some((std::slice::from_raw_parts(bits as *const u8, len).to_vec(), w, hh));
                }
                SelectObject(mem, old);
                DeleteObject(bmp);
            }
            DeleteDC(mem);
            ReleaseDC(std::ptr::null_mut(), screen);
            out
        }
    }

    fn post(&self, target: HWND, msg: u32, wp: usize, lp: isize) {
        unsafe {
            PostMessageW(target, msg, wp, lp);
        }
    }

    /// Finestra più interna sotto il punto, con le coordinate al suo interno.
    fn target_at(&self, sx: i32, sy: i32) -> (HWND, i32, i32) {
        let mut cur = h(self.hwnd);
        for _ in 0..32 {
            let mut p = POINT { x: sx, y: sy };
            unsafe { ScreenToClient(cur, &mut p) };
            let c = unsafe { ChildWindowFromPointEx(cur, p, CWP_SKIP) };
            if c.is_null() || c == cur {
                return (cur, p.x, p.y);
            }
            cur = c;
        }
        let mut p = POINT { x: sx, y: sy };
        unsafe { ScreenToClient(cur, &mut p) };
        (cur, p.x, p.y)
    }

    fn focus_target(&self) -> HWND {
        unsafe {
            let tid = GetWindowThreadProcessId(h(self.hwnd), std::ptr::null_mut());
            let mut gti: GUITHREADINFO = std::mem::zeroed();
            gti.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
            if GetGUIThreadInfo(tid, &mut gti) != 0 && !gti.hwndFocus.is_null() {
                return gti.hwndFocus;
            }
        }
        h(self.hwnd)
    }

    fn mouse_bits(b: u8) -> (u32, usize) {
        // (messaggio "giù", bit MK_*)
        match b {
            1 => (0x0207, 0x0010),
            2 => (0x0204, 0x0002),
            _ => (0x0201, 0x0001),
        }
    }

    fn via_messages(&mut self, m: &ViewerMsg) {
        let lp = |x: i32, y: i32| (((y as u16 as u32) << 16) | (x as u16 as u32)) as isize;
        match m {
            ViewerMsg::Move { x, y } => {
                let (sx, sy) = self.screen_point(*x, *y);
                let (t, cx, cy) = self.target_at(sx, sy);
                self.post(t, WM_MOUSEMOVE, self.buttons, lp(cx, cy));
            }
            ViewerMsg::Down { b, x, y } => {
                let (sx, sy) = self.screen_point(*x, *y);
                let (t, cx, cy) = self.target_at(sx, sy);
                let (down, bit) = Self::mouse_bits(*b);
                let now = unsafe { GetTickCount() };
                let dbl = matches!(self.last_down, Some((lb, lx, ly, lt)) if lb == *b && (lx - sx).abs() <= 4 && (ly - sy).abs() <= 4 && now.wrapping_sub(lt) <= unsafe { GetDoubleClickTime() });
                self.last_down = if dbl { None } else { Some((*b, sx, sy, now)) };
                self.buttons |= bit;
                self.post(t, WM_MOUSEMOVE, self.buttons & !bit, lp(cx, cy));
                // Il secondo clic ravvicinato è un doppio clic (come fa Windows).
                self.post(t, if dbl { down + 2 } else { down }, self.buttons, lp(cx, cy));
            }
            ViewerMsg::Up { b, x, y } => {
                let (sx, sy) = self.screen_point(*x, *y);
                let (t, cx, cy) = self.target_at(sx, sy);
                let (down, bit) = Self::mouse_bits(*b);
                self.buttons &= !bit;
                self.post(t, down + 1, self.buttons, lp(cx, cy));
            }
            ViewerMsg::Wheel { dy, x, y } => {
                let (sx, sy) = self.screen_point(*x, *y);
                let (t, _, _) = self.target_at(sx, sy);
                let delta = (-dy * 120.0).round() as i16;
                // La rotella usa le coordinate dello schermo.
                self.post(t, WM_MOUSEWHEEL, ((delta as u16 as usize) << 16) | self.buttons, lp(sx, sy));
            }
            ViewerMsg::Key { code, down } => {
                let Some((vk, ext)) = windows_vk(code) else { return };
                let scan = unsafe { MapVirtualKeyW(vk as u32, 0) };
                let mut l = 1u32 | (scan << 16) | if ext { 1 << 24 } else { 0 };
                if !down {
                    l |= (1 << 30) | (1 << 31);
                }
                self.post(self.focus_target(), if *down { WM_KEYDOWN } else { WM_KEYUP }, vk as usize, l as isize);
            }
            ViewerMsg::Text { text } => {
                let t = self.focus_target();
                for u in text.encode_utf16() {
                    self.post(t, WM_CHAR, u as usize, 1);
                }
            }
            ViewerMsg::Take | ViewerMsg::Release => {}
        }
    }

    fn send(&mut self, inputs: &[INPUT]) {
        unsafe {
            SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            self.injected_at = GetTickCount();
        }
    }

    fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
        INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data as _, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    fn via_real_input(&mut self, m: &ViewerMsg) {
        let abs = |sx: i32, sy: i32| unsafe {
            let (vx, vy, vw, vh) = (GetSystemMetrics(76), GetSystemMetrics(77), GetSystemMetrics(78).max(2), GetSystemMetrics(79).max(2));
            (((sx - vx) as i64 * 65535 / (vw - 1) as i64) as i32, ((sy - vy) as i64 * 65535 / (vh - 1) as i64) as i32)
        };
        let move_to = |x: f64, y: f64, me: &Self| {
            let (sx, sy) = me.screen_point(x, y);
            let (ax, ay) = abs(sx, sy);
            Self::mouse(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)
        };
        let button = |b: u8, down: bool| -> u32 {
            match (b, down) {
                (1, true) => 0x0020,
                (1, false) => 0x0040,
                (2, true) => 0x0008,
                (2, false) => 0x0010,
                (_, true) => 0x0002,
                (_, false) => 0x0004,
            }
        };
        match m {
            ViewerMsg::Move { x, y } => {
                let i = move_to(*x, *y, self);
                self.send(&[i]);
            }
            ViewerMsg::Down { b, x, y } => {
                unsafe { SetForegroundWindow(h(self.hwnd)) };
                let i = [move_to(*x, *y, self), Self::mouse(0, 0, 0, button(*b, true))];
                self.send(&i);
            }
            ViewerMsg::Up { b, x, y } => {
                let i = [move_to(*x, *y, self), Self::mouse(0, 0, 0, button(*b, false))];
                self.send(&i);
            }
            ViewerMsg::Wheel { dy, x, y } => {
                let i = [move_to(*x, *y, self), Self::mouse(0, 0, (-dy * 120.0).round() as i32, MOUSEEVENTF_WHEEL)];
                self.send(&i);
            }
            ViewerMsg::Key { code, down } => {
                let Some((vk, ext)) = windows_vk(code) else { return };
                let scan = unsafe { MapVirtualKeyW(vk as u32, 0) } as u16;
                let mut f = if ext { KEYEVENTF_EXTENDEDKEY } else { 0 };
                if !down {
                    f |= KEYEVENTF_KEYUP;
                }
                self.send(&[Self::key(vk, scan, f)]);
            }
            ViewerMsg::Text { text } => {
                let mut v = Vec::new();
                for u in text.encode_utf16() {
                    v.push(Self::key(0, u, KEYEVENTF_UNICODE));
                    v.push(Self::key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
                }
                self.send(&v);
            }
            ViewerMsg::Take | ViewerMsg::Release => {}
        }
    }
}

/// Hash veloce dei pixel (per non rimandare immagini uguali).
fn pixels_hash(px: &[u8]) -> u64 {
    let mut hsh = 0xcbf2_9ce4_8422_2325u64;
    for c in px.chunks(8) {
        let mut b = [0u8; 8];
        b[..c.len()].copy_from_slice(c);
        hsh = (hsh ^ u64::from_le_bytes(b)).wrapping_mul(0x0100_0000_01b3);
    }
    hsh
}

impl Surface for WinSurface {
    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        dpi();
        let pids = lanusb_core::apphost::related_pids(&self.exe, self.pid);
        let mut f = Find { pids: &pids, found: 0, iconic: 0 };
        unsafe {
            EnumWindows(Some(enum_cb), &mut f as *mut Find as LPARAM);
        }
        if f.found == 0 && f.iconic != 0 {
            // Ridotto a icona sul principale: lo si rimette a posto senza
            // rubare il primo piano.
            unsafe { ShowWindow(h(f.iconic), SW_SHOWNOACTIVATE) };
            f.found = f.iconic;
        }
        if f.found == 0 {
            self.hwnd = 0;
            return Ok(None);
        }
        self.hwnd = f.found;
        let Some(r) = rect_of(h(self.hwnd)) else { return Ok(None) };
        self.rect = r;
        let mut buf = [0u16; 512];
        let n = unsafe { GetWindowTextW(h(self.hwnd), buf.as_mut_ptr(), buf.len() as i32) };
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let (w, hh) = self.size();
        Ok(Some(WindowInfo { title, w, h: hh }))
    }

    fn grab(&mut self) -> Result<Option<Bytes>, String> {
        dpi();
        if self.hwnd == 0 || unsafe { IsWindow(h(self.hwnd)) } == 0 {
            return Ok(None);
        }
        if let Some(r) = rect_of(h(self.hwnd)) {
            self.rect = r;
        }
        let (px, w, hh) = self.capture().ok_or("cattura della finestra non riuscita")?;
        let hash = pixels_hash(&px);
        if hash == self.last_hash && self.last_sent.is_some_and(|t| t.elapsed() < KEEPALIVE) {
            return Ok(None);
        }
        self.last_hash = hash;
        self.last_sent = Some(Instant::now());
        let mut out = Vec::with_capacity(px.len() / 10);
        jpeg_encoder::Encoder::new(&mut out, 75)
            .encode(&px, w.min(65535) as u16, hh.min(65535) as u16, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| format!("codifica JPEG: {e}"))?;
        Ok(Some(Bytes::from(out)))
    }

    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        dpi();
        if self.hwnd == 0 || unsafe { IsWindow(h(self.hwnd)) } == 0 {
            return Err("finestra del programma non trovata".into());
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match route_input(self.method, None, self.local_idle_ms(), LOCAL_IDLE_MS) {
                InputRoute::Messages => {
                    self.via_messages(m);
                    return Ok(());
                }
                InputRoute::RealInputNow => {
                    self.via_real_input(m);
                    return Ok(());
                }
                InputRoute::WaitLocalIdle { wait_ms } => {
                    if Instant::now() >= deadline {
                        return Err("chi è al principale sta usando mouse e tastiera: comando saltato".into());
                    }
                    std::thread::sleep(Duration::from_millis(wait_ms.min(500)));
                }
            }
        }
    }
}
