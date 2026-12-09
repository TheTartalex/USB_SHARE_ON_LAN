//! Windows: finestra catturata con `PrintWindow` (anche se coperta da
//! altre), codificata in JPEG; input con messaggi alle finestre del
//! programma oppure con l'input vero di Windows (vedi [`route_input`]).
//!
//! Gira nell'agente, nella sessione dell'utente collegato.

#![allow(clippy::upper_case_acronyms)]

use super::{to_pixels, windows_vk, Surface, ViewerMsg, WindowInfo};
use bytes::Bytes;
use lanusb_core::autoshare::remoteapp::{bring_onto, needs_move, route_input, virtual_monitor_origin, InputMethod, InputRoute, Rect, RemoteAppConfig, RemoteAppMode};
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
    /// Finestre visibili del programma, dall'alto in basso (la prima è
    /// quella in primo piano, finestre di dialogo comprese).
    all: Vec<isize>,
    iconic: isize,
}

impl Find<'_> {
    fn found(&self) -> isize {
        self.all.first().copied().unwrap_or(0)
    }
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
    if let Some(r) = rect_of(hwnd) {
        if r.right - r.left >= 50 && r.bottom - r.top >= 30 {
            f.all.push(hwnd as isize);
        }
    }
    1
}

// ------------------------------------------------------------ schermo virtuale

fn wide_str(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Monitor collegati al desktop: (nome, rettangolo, è virtuale).
fn monitors() -> Vec<(String, Rect, bool)> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW};
    let mut out = Vec::new();
    for i in 0..16u32 {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 {
            break;
        }
        // DISPLAY_DEVICE_ATTACHED_TO_DESKTOP
        if dd.StateFlags & 0x1 == 0 {
            continue;
        }
        let name = wide_str(&dd.DeviceName);
        let what = wide_str(&dd.DeviceString);
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let wname = wide_z(&name);
        // ENUM_CURRENT_SETTINGS
        if unsafe { EnumDisplaySettingsW(wname.as_ptr(), u32::MAX, &mut dm) } == 0 {
            continue;
        }
        let pos = unsafe { dm.Anonymous1.Anonymous2.dmPosition };
        let r = Rect { x: pos.x, y: pos.y, w: dm.dmPelsWidth, h: dm.dmPelsHeight };
        out.push((name, r, is_virtual_display(&what)));
    }
    out
}

/// C'è lo schermo virtuale (driver installato e attivo).
pub fn virtual_display_present() -> bool {
    monitors().iter().any(|m| m.2)
}

/// Il monitor simulato dal driver dello schermo virtuale.
pub fn is_virtual_display(device_string: &str) -> bool {
    let d = device_string.to_ascii_lowercase();
    d.contains("virtual display") || d.contains("iddsampledriver") || d.contains("idd sample")
}

/// Mette lo schermo virtuale in diagonale rispetto ai monitor veri (vedi
/// [`virtual_monitor_origin`]) e restituisce dove sta.
fn place_virtual_monitor() -> Option<Rect> {
    use windows_sys::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, EnumDisplaySettingsW, DEVMODEW};
    let mons = monitors();
    let (name, vr, _) = mons.iter().find(|m| m.2)?.clone();
    let real: Vec<Rect> = mons.iter().filter(|m| !m.2).map(|m| m.1).collect();
    let (ox, oy) = virtual_monitor_origin(&real);
    if (vr.x, vr.y) == (ox, oy) || real.is_empty() {
        return Some(vr);
    }
    let wname = wide_z(&name);
    let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
    dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    unsafe {
        if EnumDisplaySettingsW(wname.as_ptr(), u32::MAX, &mut dm) == 0 {
            return Some(vr);
        }
        dm.Anonymous1.Anonymous2.dmPosition.x = ox;
        dm.Anonymous1.Anonymous2.dmPosition.y = oy;
        dm.dmFields = 0x20; // DM_POSITION
        // CDS_UPDATEREGISTRY | CDS_NORESET, poi si applica tutto insieme.
        if ChangeDisplaySettingsExW(wname.as_ptr(), &dm, std::ptr::null_mut(), 0x1 | 0x1000_0000, std::ptr::null()) == 0 {
            ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null());
            return Some(Rect { x: ox, y: oy, w: vr.w, h: vr.h });
        }
    }
    Some(vr)
}

fn to_rect(r: &RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: (r.right - r.left).max(0) as u32, h: (r.bottom - r.top).max(0) as u32 }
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
    /// Nascosto: schermo virtuale su cui tenere le finestre (None = non c'è:
    /// si resta in Specchio).
    hidden: bool,
    virtual_mon: Option<Rect>,
    notice: Option<String>,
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
            hidden: false,
            virtual_mon: None,
            notice: None,
        }
        .with_mode(app.mode)
    }

    fn with_mode(mut self, mode: RemoteAppMode) -> Self {
        if mode == RemoteAppMode::Hidden {
            dpi();
            self.virtual_mon = place_virtual_monitor();
            self.hidden = self.virtual_mon.is_some();
            if !self.hidden {
                self.notice = Some(lanusb_core::tr!("schermo virtuale non installato sul server: il programma resta visibile sul suo schermo (Specchio). Si installa con «lanusb system virtual-display».", "virtual screen not installed on the server: the program stays visible on its screen (Mirror). Install it with «lanusb system virtual-display».").into());
            }
        }
        self
    }

    /// Nascosto: riporta sullo schermo virtuale le finestre del programma
    /// comparse altrove e le toglie dalla barra delle applicazioni.
    fn keep_on_virtual(&mut self, windows: &[isize]) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindow, GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos};
        let Some(vm) = self.virtual_mon else { return };
        for &w in windows {
            let Some(r) = rect_of(h(w)) else { continue };
            unsafe {
                let ex = GetWindowLongPtrW(h(w), -20); // GWL_EXSTYLE
                let owner = GetWindow(h(w), 4); // GW_OWNER
                if owner.is_null() && ex & 0x80 == 0 {
                    // WS_EX_TOOLWINDOW sì, WS_EX_APPWINDOW no: niente pulsante nella barra.
                    SetWindowLongPtrW(h(w), -20, (ex | 0x80) & !0x0004_0000);
                }
                let wr = to_rect(&r);
                if needs_move(&wr, &vm) {
                    let owner_rect = (!owner.is_null()).then(|| rect_of(owner)).flatten().map(|o| to_rect(&o));
                    let to = bring_onto(&wr, &vm, owner_rect.as_ref());
                    // SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED
                    SetWindowPos(h(w), std::ptr::null_mut(), to.x, to.y, to.w as i32, to.h as i32, 0x0004 | 0x0010 | 0x0020);
                }
            }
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
            ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Close => {}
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
            ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Close => {}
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
    fn notice(&mut self) -> Option<String> {
        self.notice.take()
    }

    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        dpi();
        let pids = lanusb_core::apphost::related_pids(&self.exe, self.pid);
        let mut f = Find { pids: &pids, all: Vec::new(), iconic: 0 };
        unsafe {
            EnumWindows(Some(enum_cb), &mut f as *mut Find as LPARAM);
        }
        if f.all.is_empty() && f.iconic != 0 {
            // Ridotto a icona sul principale: lo si rimette a posto senza
            // rubare il primo piano.
            unsafe { ShowWindow(h(f.iconic), SW_SHOWNOACTIVATE) };
            f.all.push(f.iconic);
        }
        if f.all.is_empty() {
            self.hwnd = 0;
            return Ok(None);
        }
        if self.hidden {
            self.keep_on_virtual(&f.all);
        }
        self.hwnd = f.found();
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
        let (px, w, hh) = self.capture().ok_or(lanusb_core::tr!("cattura della finestra non riuscita", "window capture failed"))?;
        let hash = pixels_hash(&px);
        if hash == self.last_hash && self.last_sent.is_some_and(|t| t.elapsed() < KEEPALIVE) {
            return Ok(None);
        }
        self.last_hash = hash;
        self.last_sent = Some(Instant::now());
        let mut out = Vec::with_capacity(px.len() / 10);
        jpeg_encoder::Encoder::new(&mut out, 75)
            .encode(&px, w.min(65535) as u16, hh.min(65535) as u16, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| lanusb_core::tr!(format!("codifica JPEG: {e}"), format!("JPEG encoding: {e}")))?;
        Ok(Some(Bytes::from(out)))
    }

    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        dpi();
        if self.hwnd == 0 || unsafe { IsWindow(h(self.hwnd)) } == 0 {
            return Err(lanusb_core::tr!("finestra del programma non trovata", "program window not found").into());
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
                        return Err(lanusb_core::tr!("chi è al server sta usando mouse e tastiera: comando saltato", "whoever sits at the server is using mouse and keyboard: command skipped").into());
                    }
                    std::thread::sleep(Duration::from_millis(wait_ms.min(500)));
                }
            }
        }
    }
}
