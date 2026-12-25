//! Windows: finestra catturata con `PrintWindow` (anche se coperta da
//! altre), codificata in JPEG; input con messaggi alle finestre del
//! programma oppure con l'input vero di Windows (vedi [`route_input`]).
//!
//! Gira nell'agente, nella sessione dell'utente collegato.

#![allow(clippy::upper_case_acronyms)]

use super::{to_pixels, windows_vk, Pixels, RemoteWindow, Surface, ViewerMsg, WindowInfo};
use std::collections::HashMap;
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
    ChildWindowFromPointEx, EnumWindows, GetClassNameW, GetGUIThreadInfo, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow,
    IsWindowVisible, MenuItemFromPoint, PostMessageW, SendMessageW, SetForegroundWindow, ShowWindow, GUITHREADINFO,
};

const PW_RENDERFULLCONTENT: u32 = 2;
const CWP_SKIP: u32 = 0x0001 | 0x0002 | 0x0004; // invisibili, disabilitate, trasparenti
const SW_SHOWNOACTIVATE: i32 = 4;
const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_MOUSEMOVE: u32 = 0x0200;
const WM_MOUSEWHEEL: u32 = 0x020A;
const WM_CLOSE: u32 = 0x0010;
const VK_RETURN: usize = 0x0D;
const VK_ESCAPE: usize = 0x1B;
/// Messaggi (non documentati ma stabili) delle finestre dei menu.
const MN_GETHMENU: u32 = 0x01E1;
const MN_SELECTITEM: u32 = 0x01E5;
const WS_CAPTION: isize = 0x00C0_0000;
const GW_OWNER: u32 = 4;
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

pub(super) fn dpi() {
    // Coordinate e immagini in pixel veri anche con la scala al 125-150 %.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn h(v: isize) -> HWND {
    v as HWND
}

pub(super) fn rect_of(hwnd: HWND) -> Option<RECT> {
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
        let (w, hh) = (r.right - r.left, r.bottom - r.top);
        if (w >= 50 && hh >= 30) || (w >= 8 && hh >= 8 && is_popup(hwnd)) {
            f.all.push(hwnd as isize);
        }
    }
    1
}

pub(super) fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn owner_of(hwnd: HWND) -> isize {
    unsafe { GetWindow(hwnd, GW_OWNER) as isize }
}

fn title_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

/// Menu, tendine, suggerimenti: finestre senza barra del titolo che si
/// disegnano sopra un'altra finestra del programma.
fn is_popup(hwnd: HWND) -> bool {
    if class_of(hwnd) == "#32768" {
        return true;
    }
    let style = unsafe { GetWindowLongPtrW(hwnd, -16) }; // GWL_STYLE
    style & WS_CAPTION != WS_CAPTION && owner_of(hwnd) != 0
}

#[derive(Clone)]
struct Win {
    hwnd: isize,
    rect: RECT,
    overlay: bool,
    menu: bool,
    parent: Option<isize>,
}

/// Classifica le finestre (dall'alto in basso, come le dà `EnumWindows`):
/// la principale per prima, poi le altre finestre vere, poi menu e tendine
/// dal basso verso l'alto (così chi le disegna mette sopra l'ultima).
fn classify(all: &[isize], sticky_main: isize) -> Vec<Win> {
    let mut wins: Vec<Win> = Vec::new();
    for &w in all {
        let Some(rect) = rect_of(h(w)) else { continue };
        let menu = class_of(h(w)) == "#32768";
        wins.push(Win { hwnd: w, rect, overlay: is_popup(h(w)), menu, parent: None });
    }
    let area = |r: &RECT| (r.right - r.left) as i64 * (r.bottom - r.top) as i64;
    let main = wins
        .iter()
        .find(|x| x.hwnd == sticky_main && !x.overlay)
        .or_else(|| wins.iter().filter(|x| !x.overlay && owner_of(h(x.hwnd)) == 0).max_by_key(|x| area(&x.rect)))
        .or_else(|| wins.iter().find(|x| !x.overlay))
        .or(wins.first())
        .map(|x| x.hwnd)
        .unwrap_or(0);
    // Se l'unica finestra è un popup, diventa lei la principale.
    if let Some(m) = wins.iter_mut().find(|x| x.hwnd == main) {
        m.overlay = false;
        m.menu = false;
    }
    let roots: Vec<(isize, RECT)> = wins.iter().filter(|x| !x.overlay).map(|x| (x.hwnd, x.rect)).collect();
    for x in wins.iter_mut().filter(|x| x.overlay) {
        // Il proprietario (risalendo la catena) se è una finestra vera,
        // altrimenti la prima finestra vera che contiene l'angolo in alto.
        let mut o = owner_of(h(x.hwnd));
        let mut parent = None;
        for _ in 0..8 {
            if o == 0 {
                break;
            }
            if roots.iter().any(|(r, _)| *r == o) {
                parent = Some(o);
                break;
            }
            o = owner_of(h(o));
        }
        let inside = |r: &RECT| x.rect.left >= r.left && x.rect.left < r.right && x.rect.top >= r.top && x.rect.top < r.bottom;
        x.parent = parent.or_else(|| roots.iter().find(|(_, r)| inside(r)).map(|(h, _)| *h)).or(Some(main));
    }
    let mut out: Vec<Win> = Vec::with_capacity(wins.len());
    out.extend(wins.iter().filter(|x| x.hwnd == main).cloned());
    out.extend(wins.iter().filter(|x| x.hwnd != main && !x.overlay).cloned());
    out.extend(wins.iter().rev().filter(|x| x.overlay).cloned());
    out
}

// ------------------------------------------------------------ schermo virtuale

pub(super) fn wide_str(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Monitor collegati al desktop: (nome, rettangolo, è virtuale).
pub(super) fn monitors() -> Vec<(String, Rect, bool)> {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW};
    let mut out = Vec::new();
    // Con due schede video le uscite sono anche più di 16: quella virtuale,
    // ultima arrivata, restava fuori dall'elenco.
    for i in 0..128u32 {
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

/// Driver attivo ma schermo non usato da Windows (duplicato o «solo lo
/// schermo del PC»): lo aggiunge al desktop, esteso in diagonale rispetto
/// ai monitor veri. Con `extend` (solo su richiesta, da «Installa»), se
/// non basta passa Windows a «Estendi» come Win+P. `true` se ora è collegato.
pub fn attach_virtual_display(extend: bool) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW};
    if virtual_display_present() {
        return true;
    }
    let real: Vec<Rect> = monitors().iter().filter(|m| !m.2).map(|m| m.1).collect();
    let (ox, oy) = virtual_monitor_origin(&real);
    let mut found = false;
    // Con due schede video le uscite sono anche più di 16: quella virtuale,
    // ultima arrivata, restava fuori dall'elenco.
    for i in 0..128u32 {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 {
            break;
        }
        if dd.StateFlags & 0x1 != 0 || !is_virtual_display(&wide_str(&dd.DeviceString)) {
            continue;
        }
        let wname = wide_z(&wide_str(&dd.DeviceName));
        // Il driver ha più uscite, quasi tutte senza monitor: si usa solo
        // quella che ce l'ha.
        let mut mon: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        mon.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(wname.as_ptr(), 0, &mut mon, 0) } == 0 {
            continue;
        }
        let mut dm: DEVMODEW = unsafe { std::mem::zeroed() };
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        found = true;
        // Dimensioni da provare: l'ultima salvata (ENUM_REGISTRY_SETTINGS),
        // Full HD, poi la prima che il driver dice di avere. Una salvata che
        // il driver non ha più veniva rifiutata e ci si fermava lì.
        let mut sizes: Vec<(u32, u32)> = Vec::new();
        for (n, first) in [(u32::MAX - 1, true), (0, false)] {
            // SAFETY: nome terminato da zero e struttura con la sua dimensione.
            if unsafe { EnumDisplaySettingsW(wname.as_ptr(), n, &mut dm) } != 0 && dm.dmPelsWidth > 0 {
                sizes.push((dm.dmPelsWidth, dm.dmPelsHeight));
            }
            if first {
                sizes.push((1920, 1080));
            }
        }
        sizes.dedup();
        let mut done = false;
        for (w, h) in sizes {
            // SAFETY: come sopra; i puntatori nulli sono ammessi da Windows.
            unsafe {
                dm = std::mem::zeroed();
                dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
                (dm.dmPelsWidth, dm.dmPelsHeight) = (w, h);
                dm.Anonymous1.Anonymous2.dmPosition.x = ox;
                dm.Anonymous1.Anonymous2.dmPosition.y = oy;
                // DM_POSITION | DM_PELSWIDTH | DM_PELSHEIGHT
                dm.dmFields = 0x20 | 0x80000 | 0x100000;
                // CDS_UPDATEREGISTRY | CDS_NORESET, poi si applica tutto insieme.
                let r = ChangeDisplaySettingsExW(wname.as_ptr(), &dm, std::ptr::null_mut(), 0x1 | 0x1000_0000, std::ptr::null());
                tracing::info!("schermo virtuale: aggiunto al desktop ({w}x{h} in {ox},{oy}): risultato {r}");
                if r == 0 {
                    let r = ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null());
                    tracing::info!("schermo virtuale: disposizione applicata: risultato {r}");
                    done = true;
                    break;
                }
            }
        }
        if done {
            break;
        }
    }
    if !found {
        tracing::info!("schermo virtuale: nessuna uscita con un monitor; schermi visti: {}", describe_displays());
    }
    if !virtual_display_present() && extend {
        use windows_sys::Win32::Devices::Display::{SetDisplayConfig, SDC_APPLY, SDC_TOPOLOGY_EXTEND};
        let r = unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        tracing::info!("schermo virtuale: schermi in «Estendi»: risultato {r}");
        if !wait_virtual_display(3000) {
            // Senza una disposizione estesa già salvata la chiamata sopra può
            // non bastare: lo stesso comando di Win+P la crea.
            let _ = display_switch("/extend");
            wait_virtual_display(5000);
        }
    }
    virtual_display_present()
}

/// Aspetta che lo schermo virtuale compaia nel desktop.
fn wait_virtual_display(ms: u64) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(ms);
    loop {
        if virtual_display_present() {
            return true;
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}

/// Questa sessione è un Desktop remoto di Windows (vede solo i suoi schermi)?
pub fn remote_desktop() -> bool {
    // SM_REMOTESESSION
    unsafe { GetSystemMetrics(0x1000) != 0 }
}

/// Uscite video viste da Windows, per il registro.
pub fn describe_displays() -> String {
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW};
    let mut out = Vec::new();
    for i in 0..128u32 {
        let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
        dd.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        if unsafe { EnumDisplayDevicesW(std::ptr::null(), i, &mut dd, 0) } == 0 {
            break;
        }
        out.push(format!("{} «{}» stato {:#x}", wide_str(&dd.DeviceName), wide_str(&dd.DeviceString), dd.StateFlags));
    }
    out.join("; ")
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
    if !attach_virtual_display(false) && virtual_monitor_waiting() && monitors().len() == 1 && active_outputs() == 1 {
        // Con un monitor solo «Estendi» non cambia niente di quello che si vede.
        attach_virtual_display(true);
    }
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

/// Scrive posizione e, con `size`, dimensioni di uno schermo; vale solo dopo
/// [`apply_layout`]. Dimensioni zero = fuori dal desktop.
fn stage(name: &str, at: (i32, i32), size: Option<(u32, u32)>, first: bool) -> i32 {
    use windows_sys::Win32::Graphics::Gdi::{ChangeDisplaySettingsExW, DEVMODEW};
    let wname = wide_z(name);
    // SAFETY: nome terminato da zero, struttura con la sua dimensione.
    unsafe {
        let mut dm: DEVMODEW = std::mem::zeroed();
        dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        dm.Anonymous1.Anonymous2.dmPosition.x = at.0;
        dm.Anonymous1.Anonymous2.dmPosition.y = at.1;
        dm.dmFields = 0x20; // DM_POSITION
        if let Some((w, h)) = size {
            (dm.dmPelsWidth, dm.dmPelsHeight) = (w, h);
            dm.dmFields |= 0x80000 | 0x100000; // DM_PELSWIDTH | DM_PELSHEIGHT
        }
        // CDS_UPDATEREGISTRY | CDS_NORESET, e CDS_SET_PRIMARY per il primo.
        ChangeDisplaySettingsExW(wname.as_ptr(), &dm, std::ptr::null_mut(), 0x1 | 0x1000_0000 | if first { 0x10 } else { 0 }, std::ptr::null())
    }
}

fn apply_layout() -> i32 {
    // SAFETY: i puntatori nulli applicano quello che è stato scritto.
    unsafe { windows_sys::Win32::Graphics::Gdi::ChangeDisplaySettingsExW(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null()) }
}

/// Toglie lo schermo virtuale dal desktop: il driver resta installato e
/// [`attach_virtual_display`] lo rimette quando serve.
pub(super) fn detach_virtual_display() -> bool {
    let mons = monitors();
    if !mons.iter().any(|m| !m.2) {
        return false;
    }
    for (name, r, _) in mons.iter().filter(|m| m.2) {
        let (a, b) = (stage(name, (r.x, r.y), Some((0, 0)), false), apply_layout());
        tracing::info!("schermo virtuale: tolto dal desktop: risultati {a}, {b}");
    }
    !virtual_display_present()
}

/// Il primo monitor vero torna quello principale (barra e icone).
pub(super) fn make_real_first() -> bool {
    let mons = monitors();
    let (real, virt): (Vec<_>, Vec<_>) = mons.iter().partition(|m| !m.2);
    let Some(head) = real.first() else { return false };
    let rects: Vec<Rect> = real.iter().map(|m| m.1).collect();
    let (moved, origin) = super::screen::shifted(&rects, head.1.x, head.1.y);
    let mut res: Vec<i32> = real.iter().zip(&moved).enumerate().map(|(i, (m, r))| stage(&m.0, (r.x, r.y), None, i == 0)).collect();
    res.extend(virt.iter().map(|m| stage(&m.0, origin, None, false)));
    res.push(apply_layout());
    tracing::info!("monitor vero di nuovo principale: risultati {res:?}");
    monitors().iter().any(|m| !m.2 && (m.1.x, m.1.y) == (0, 0))
}

fn real_shown(ms: u64) -> bool {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        if monitors().iter().any(|m| !m.2) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Si vede solo lo schermo virtuale: rimette l'immagine sul monitor vero.
pub(super) fn bring_back_real() -> bool {
    use windows_sys::Win32::Devices::Display::{SetDisplayConfig, SDC_ALLOW_CHANGES, SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_EXTEND, SDC_USE_SUPPLIED_DISPLAY_CONFIG};
    // «Estendi» accende tutti i monitor collegati, quindi anche quello vero.
    // SAFETY: senza elenchi Windows usa la disposizione che ha salvato.
    let r = unsafe { SetDisplayConfig(0, std::ptr::null(), 0, std::ptr::null(), SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    tracing::info!("monitor vero: «Estendi»: risultato {r}");
    if !real_shown(2500) {
        // Solo il monitor vero, scelto per nome tra quelli collegati.
        if let Some(mut p) = outputs(true).into_iter().find(|p| p.targetInfo.targetAvailable != 0 && !virtual_adapter(p.targetInfo.adapterId)) {
            const INVALID: u32 = 0xffff_ffff; // DISPLAYCONFIG_PATH_MODE_IDX_INVALID
            p.sourceInfo.Anonymous.modeInfoIdx = INVALID;
            p.targetInfo.Anonymous.modeInfoIdx = INVALID;
            p.flags = 1; // DISPLAYCONFIG_PATH_ACTIVE
            // SAFETY: un percorso valido, nessuna modalità: le sceglie Windows.
            let r = unsafe { SetDisplayConfig(1, &p, 0, std::ptr::null(), SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES | SDC_SAVE_TO_DATABASE) };
            tracing::info!("monitor vero: acceso da solo: risultato {r}");
        }
        if !real_shown(2500) {
            let _ = display_switch("/extend");
            if !real_shown(5000) {
                return false;
            }
        }
    }
    make_real_first() || real_shown(0)
}

/// Lo stesso comando di Win+P.
fn display_switch(arg: &str) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join(r"System32\DisplaySwitch.exe");
    let r = std::process::Command::new(&exe).arg(arg).creation_flags(0x0800_0000).spawn().map(drop);
    tracing::info!("DisplaySwitch {arg}: {r:?}");
    r
}

/// Collegamenti tra schede video e monitor (`all`: anche quelli spenti).
fn outputs(all: bool) -> Vec<windows_sys::Win32::Devices::Display::DISPLAYCONFIG_PATH_INFO> {
    use windows_sys::Win32::Devices::Display::{GetDisplayConfigBufferSizes, QueryDisplayConfig, QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS};
    let flags = if all { QDC_ALL_PATHS } else { QDC_ONLY_ACTIVE_PATHS };
    // Può cambiare tra la domanda e la risposta: si riprova.
    for _ in 0..3 {
        let (mut np, mut nm) = (0u32, 0u32);
        // SAFETY: elenchi grandi quanto Windows ha appena detto.
        unsafe {
            if GetDisplayConfigBufferSizes(flags, &mut np, &mut nm) != 0 {
                return Vec::new();
            }
            let mut paths = vec![std::mem::zeroed(); np as usize];
            let mut modes = vec![std::mem::zeroed(); nm as usize];
            if QueryDisplayConfig(flags, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), std::ptr::null_mut()) == 0 {
                paths.truncate(np as usize);
                return paths;
            }
        }
    }
    Vec::new()
}

fn active_outputs() -> usize {
    outputs(false).len()
}

/// Scheda video fatta da un programma (creata sotto `ROOT` o `SWD`).
fn virtual_adapter(id: windows_sys::Win32::Foundation::LUID) -> bool {
    use windows_sys::Win32::Devices::Display::{DisplayConfigGetDeviceInfo, DISPLAYCONFIG_ADAPTER_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME};
    // SAFETY: intestazione con tipo e dimensione della struttura.
    unsafe {
        let mut n: DISPLAYCONFIG_ADAPTER_NAME = std::mem::zeroed();
        n.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADAPTER_NAME;
        n.header.size = std::mem::size_of::<DISPLAYCONFIG_ADAPTER_NAME>() as u32;
        n.header.adapterId = id;
        DisplayConfigGetDeviceInfo(&mut n.header) == 0 && wide_str(&n.adapterDevicePath).to_ascii_uppercase().split('\\').any(|p| p.starts_with("ROOT#") || p.starts_with("SWD#"))
    }
}

/// Un monitor vero è collegato, anche se Windows non lo sta usando.
pub(super) fn real_monitor_waiting() -> bool {
    outputs(true).iter().any(|p| p.targetInfo.targetAvailable != 0 && !virtual_adapter(p.targetInfo.adapterId))
}

/// Lo schermo virtuale c'è ed è pronto, anche se fuori dal desktop.
pub fn virtual_monitor_waiting() -> bool {
    outputs(true).iter().any(|p| p.targetInfo.targetAvailable != 0 && virtual_adapter(p.targetInfo.adapterId))
}

pub(super) fn to_rect(r: &RECT) -> Rect {
    Rect { x: r.left, y: r.top, w: (r.right - r.left).max(0) as u32, h: (r.bottom - r.top).max(0) as u32 }
}

/// L'immagine di una finestra. `screen_too`: se il programma non sa disegnarsi
/// da solo (o è un menu) la si copia dallo schermo, con quello che ha davanti.
fn capture(hwnd: isize, rect: RECT, overlay: bool, screen_too: bool) -> Option<(Vec<u8>, u32, u32)> {
    let (w, hh) = ((rect.right - rect.left).max(1) as u32, (rect.bottom - rect.top).max(1) as u32);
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
            // Menu e tendine stanno sopra a tutto: si prendono dallo
            // schermo (PrintWindow spesso li disegna vuoti).
            let mut ok = !overlay && PrintWindow(h(hwnd), mem, PW_RENDERFULLCONTENT) != 0;
            if !ok && screen_too {
                // Ripiego: la parte visibile sullo schermo.
                ok = BitBlt(mem, 0, 0, w as i32, hh as i32, screen, rect.left, rect.top, SRCCOPY) != 0;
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

/// Processi che hanno una finestra con un titolo.
pub fn window_pids() -> Vec<u32> {
    unsafe extern "system" fn cb(hwnd: HWND, lp: LPARAM) -> BOOL {
        let v = &mut *(lp as *mut Vec<u32>);
        if IsWindowVisible(hwnd) != 0 && owner_of(hwnd) == 0 && !title_of(hwnd).is_empty() && !cloaked(hwnd) {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            v.push(pid);
        }
        1
    }
    let mut v: Vec<u32> = Vec::new();
    // SAFETY: la funzione usa `v` solo durante la chiamata.
    unsafe { EnumWindows(Some(cb), &mut v as *mut Vec<u32> as LPARAM) };
    v
}

/// Finestre che Windows tiene «visibili» ma nascoste (app sospese, altri desktop).
pub(super) fn cloaked(hwnd: HWND) -> bool {
    let mut c = 0u32;
    // SAFETY: scrive un u32 nostro.
    unsafe { windows_sys::Win32::Graphics::Dwm::DwmGetWindowAttribute(hwnd, windows_sys::Win32::Graphics::Dwm::DWMWA_CLOAKED as u32, (&mut c as *mut u32).cast(), 4) == 0 && c != 0 }
}

/// La finestra di un programma, solo da guardare: non la tocca, non la
/// riporta sullo schermo e non prende mai quello che le sta davanti.
pub fn look(pids: &[u32], main: &mut isize) -> crate::cast::Shot {
    use crate::cast::Shot;
    dpi();
    let mut f = Find { pids, all: Vec::new(), iconic: 0 };
    // SAFETY: come in `list`.
    unsafe { EnumWindows(Some(enum_cb), &mut f as *mut Find as LPARAM) };
    f.all.retain(|&w| !cloaked(h(w)));
    if f.all.is_empty() {
        *main = 0;
        return if f.iconic != 0 { Shot::Minimized } else { Shot::Closed };
    }
    let wins = classify(&f.all, *main);
    let w = &wins[0];
    *main = w.hwnd;
    let mut got = capture(w.hwnd, w.rect, false, false);
    // Qualche programma non si ridisegna a richiesta (immagine nera): lo si
    // copia dallo schermo, ma solo se non ha niente davanti.
    let black = |g: &Option<(Vec<u8>, u32, u32)>| g.as_ref().is_none_or(|(b, ..)| b.chunks_exact(4).all(|c| c[0] | c[1] | c[2] == 0));
    if black(&got) {
        let free = uncovered(w.hwnd, &w.rect);
        if free {
            got = capture(w.hwnd, w.rect, true, true);
        }
        // Coperto, anche solo proprio adesso: resta l'immagine di prima.
        if !free || !uncovered(w.hwnd, &w.rect) {
            return Shot::Same;
        }
    }
    match got {
        Some((bgra, w, h)) => Shot::Pixels(Pixels { w, h, bgra }),
        None => Shot::Same,
    }
}

/// Nessun'altra finestra sta sopra, nemmeno in parte.
fn uncovered(hwnd: isize, r: &RECT) -> bool {
    const GW_HWNDPREV: u32 = 3;
    let mut w = h(hwnd);
    for _ in 0..2000 {
        // SAFETY: solo letture; una finestra chiusa nel frattempo dà nullo.
        w = unsafe { GetWindow(w, GW_HWNDPREV) };
        if w.is_null() {
            return true;
        }
        let over = unsafe { IsWindowVisible(w) != 0 && IsIconic(w) == 0 } && !cloaked(w) && rect_of(w).is_some_and(|o| o.left < r.right && o.right > r.left && o.top < r.bottom && o.bottom > r.top);
        if over {
            return false;
        }
    }
    false
}

pub struct WinSurface {
    exe: String,
    pid: Option<u32>,
    method: InputMethod,
    /// Finestra principale (o quella che riceve il comando in corso).
    hwnd: isize,
    rect: RECT,
    /// Il comando in corso va a un menu o a una tendina.
    target_overlay: bool,
    main: isize,
    wins: Vec<Win>,
    /// Ultima immagine mandata per ogni finestra (hash, quando).
    sent: HashMap<isize, (u64, Instant)>,
    /// Tasti del mouse premuti (MK_*), per i messaggi di movimento.
    buttons: usize,
    last_down: Option<(u8, i32, i32, u32)>,
    injected_at: u32,
    /// Un pulsante del mouse vero è giù per conto di un client.
    real_down: bool,
    /// Nascosto: schermo virtuale su cui tenere le finestre (None = non c'è:
    /// si resta in Specchio).
    hidden: bool,
    virtual_mon: Option<Rect>,
    /// Finché c'è, lo schermo virtuale resta nel desktop.
    _screen: Option<super::screen::InUse>,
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
            target_overlay: false,
            main: 0,
            wins: Vec::new(),
            sent: HashMap::new(),
            buttons: 0,
            last_down: None,
            injected_at: 0,
            real_down: false,
            hidden: false,
            virtual_mon: None,
            _screen: None,
            notice: None,
        }
        .with_mode(app.mode)
    }

    fn with_mode(mut self, mode: RemoteAppMode) -> Self {
        if mode == RemoteAppMode::Hidden {
            dpi();
            if !crate::server_admin::ServerSettings::system().virtual_screen {
                self.notice = Some(lanusb_core::tr!("schermo virtuale disattivato nelle impostazioni del server: il programma si vede sul suo schermo (Specchio)", "virtual screen switched off in the server settings: the program is visible on its screen (Mirror)").into());
                return self;
            }
            self._screen = Some(super::screen::in_use());
            self.virtual_mon = place_virtual_monitor();
            super::screen::guard();
            self.hidden = self.virtual_mon.is_some();
            if !self.hidden {
                self._screen = None;
                self.notice = Some(lanusb_core::tr!("schermo virtuale non installato sul server: il programma resta visibile sul suo schermo (Specchio). Si installa con «lanusb system virtual-display».", "virtual screen not installed on the server: the program stays visible on its screen (Mirror). Install it with «lanusb system virtual-display».").into());
            }
        }
        self
    }

    /// Nascosto: riporta sullo schermo virtuale le finestre del programma
    /// comparse altrove e le toglie dalla barra delle applicazioni.
    fn keep_on_virtual(&mut self, windows: &[isize]) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SetWindowLongPtrW, SetWindowPos};
        let Some(vm) = self.virtual_mon else { return };
        for &w in windows {
            let Some(r) = rect_of(h(w)) else { continue };
            super::screen::mark(h(w));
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

    fn capture(&self, overlay: bool) -> Option<(Vec<u8>, u32, u32)> {
        capture(self.hwnd, self.rect, overlay, true)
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
            ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Close | ViewerMsg::Refresh | ViewerMsg::Patches { .. } => {}
        }
    }

    /// Menu aperto e input con i messaggi: il menu non guarda le
    /// coordinate dei clic mandati, quindi si sceglie la voce sotto il
    /// punto e la si conferma con Invio (come da tastiera).
    fn menu_via_messages(&mut self, m: &ViewerMsg) {
        let item_at = |me: &Self, x: f64, y: f64| -> Option<usize> {
            let (sx, sy) = me.screen_point(x, y);
            let hmenu = unsafe { SendMessageW(h(me.hwnd), MN_GETHMENU, 0, 0) };
            if hmenu == 0 {
                return None;
            }
            let i = unsafe { MenuItemFromPoint(std::ptr::null_mut(), hmenu as _, POINT { x: sx, y: sy }) };
            (i >= 0).then_some(i as usize)
        };
        match m {
            ViewerMsg::Move { x, y } | ViewerMsg::Down { x, y, .. } => {
                if let Some(i) = item_at(self, *x, *y) {
                    unsafe { SendMessageW(h(self.hwnd), MN_SELECTITEM, i, 0) };
                }
            }
            ViewerMsg::Up { b: 0, x, y } => {
                if let Some(i) = item_at(self, *x, *y) {
                    unsafe { SendMessageW(h(self.hwnd), MN_SELECTITEM, i, 0) };
                    self.post(h(self.hwnd), WM_KEYDOWN, VK_RETURN, 1);
                    self.post(h(self.hwnd), WM_KEYUP, VK_RETURN, (1 | (1 << 30) | (1 << 31)) as isize);
                }
            }
            ViewerMsg::Close => {
                self.post(h(self.hwnd), WM_KEYDOWN, VK_ESCAPE, 1);
            }
            ViewerMsg::Key { .. } | ViewerMsg::Text { .. } => self.via_messages(m),
            _ => {}
        }
    }

    fn send(&mut self, inputs: &[INPUT]) {
        unsafe {
            SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32);
            self.injected_at = GetTickCount();
        }
        if self.hidden && inputs.iter().any(|i| i.r#type == INPUT_MOUSE) {
            // SAFETY: il tipo dice quale campo dell'unione è valido.
            let flags = inputs.iter().filter(|i| i.r#type == INPUT_MOUSE).fold(0, |f, i| f | unsafe { i.Anonymous.mi.dwFlags });
            match (flags & (0x2 | 0x8 | 0x20) != 0, flags & (0x4 | 0x10 | 0x40) != 0) {
                (true, _) => self.real_down = true,
                (_, true) => self.real_down = false,
                _ => {}
            }
            super::screen::injected(self.real_down);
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
                if !self.target_overlay {
                    // Su un menu aperto lo chiuderebbe.
                    unsafe { SetForegroundWindow(h(self.hwnd)) };
                }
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
            ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Close | ViewerMsg::Refresh | ViewerMsg::Patches { .. } => {}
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

    fn list(&mut self) -> Result<Vec<RemoteWindow>, String> {
        dpi();
        let pids = lanusb_core::apphost::related_pids(&self.exe, self.pid);
        let mut f = Find { pids: &pids, all: Vec::new(), iconic: 0 };
        unsafe {
            EnumWindows(Some(enum_cb), &mut f as *mut Find as LPARAM);
        }
        if f.all.is_empty() && f.iconic != 0 {
            // Ridotto a icona sul server: lo si rimette a posto senza
            // rubare il primo piano.
            unsafe { ShowWindow(h(f.iconic), SW_SHOWNOACTIVATE) };
            f.all.push(f.iconic);
        }
        if f.all.is_empty() {
            self.hwnd = 0;
            self.main = 0;
            self.wins.clear();
            self.sent.clear();
            return Ok(Vec::new());
        }
        if self.hidden {
            let real: Vec<isize> = f.all.iter().copied().filter(|&w| !is_popup(h(w))).collect();
            self.keep_on_virtual(&real);
        }
        self.wins = classify(&f.all, self.main);
        self.main = self.wins[0].hwnd;
        self.hwnd = self.main;
        self.rect = self.wins[0].rect;
        let live: Vec<isize> = self.wins.iter().map(|w| w.hwnd).collect();
        self.sent.retain(|k, _| live.contains(k));
        Ok(self
            .wins
            .iter()
            .map(|w| {
                let r = to_rect(&w.rect);
                RemoteWindow { id: w.hwnd as u64, title: title_of(h(w.hwnd)), x: r.x, y: r.y, w: r.w.max(1), h: r.h.max(1), overlay: w.overlay, parent: w.parent.map(|p| p as u64) }
            })
            .collect())
    }

    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        let list = self.list()?;
        Ok(list.first().map(|w| WindowInfo { title: w.title.clone(), w: w.w, h: w.h }))
    }

    fn grab(&mut self) -> Result<Option<Bytes>, String> {
        let id = self.main as u64;
        self.grab_window(id)
    }

    fn grab_window(&mut self, id: u64) -> Result<Option<Bytes>, String> {
        dpi();
        let hwnd = id as isize;
        let Some(w) = self.wins.iter().find(|w| w.hwnd == hwnd).cloned() else { return Ok(None) };
        if unsafe { IsWindow(h(hwnd)) } == 0 {
            return Ok(None);
        }
        self.hwnd = hwnd;
        self.rect = rect_of(h(hwnd)).unwrap_or(w.rect);
        let shot = self.capture(w.overlay);
        self.hwnd = self.main;
        let (px, cw, ch) = shot.ok_or(lanusb_core::tr!("cattura della finestra non riuscita", "window capture failed"))?;
        let hash = pixels_hash(&px);
        if self.sent.get(&hwnd).is_some_and(|(hs, t)| *hs == hash && t.elapsed() < KEEPALIVE) {
            return Ok(None);
        }
        self.sent.insert(hwnd, (hash, Instant::now()));
        let mut out = Vec::with_capacity(px.len() / 10);
        jpeg_encoder::Encoder::new(&mut out, 75)
            .encode(&px, cw.min(65535) as u16, ch.min(65535) as u16, jpeg_encoder::ColorType::Bgra)
            .map_err(|e| lanusb_core::tr!(format!("codifica JPEG: {e}"), format!("JPEG encoding: {e}")))?;
        Ok(Some(Bytes::from(out)))
    }

    fn gives_pixels(&self) -> bool {
        true
    }

    fn grab_pixels(&mut self, id: u64) -> Result<Option<Pixels>, String> {
        dpi();
        let hwnd = id as isize;
        let Some(w) = self.wins.iter().find(|w| w.hwnd == hwnd).cloned() else { return Ok(None) };
        if unsafe { IsWindow(h(hwnd)) } == 0 {
            return Ok(None);
        }
        self.hwnd = hwnd;
        self.rect = rect_of(h(hwnd)).unwrap_or(w.rect);
        let shot = self.capture(w.overlay);
        self.hwnd = self.main;
        let (bgra, cw, ch) = shot.ok_or(lanusb_core::tr!("cattura della finestra non riuscita", "window capture failed"))?;
        Ok(Some(Pixels { w: cw, h: ch, bgra }))
    }

    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        self.inject_window(None, m)
    }

    fn inject_window(&mut self, id: Option<u64>, m: &ViewerMsg) -> Result<(), String> {
        dpi();
        let target = id.map(|i| i as isize).filter(|&i| i != 0).unwrap_or(self.main);
        let win = self.wins.iter().find(|w| w.hwnd == target).cloned();
        if target == 0 || unsafe { IsWindow(h(target)) } == 0 {
            return Err(lanusb_core::tr!("finestra del programma non trovata", "program window not found").into());
        }
        let (overlay, menu) = win.as_ref().map(|w| (w.overlay, w.menu)).unwrap_or((false, false));
        if matches!(m, ViewerMsg::Close) && !menu {
            // Finestra chiusa sul client: la si chiude anche qui (come con la X).
            self.post(h(target), WM_CLOSE, 0, 0);
            return Ok(());
        }
        self.hwnd = target;
        self.rect = rect_of(h(target)).or(win.map(|w| w.rect)).unwrap_or(self.rect);
        self.target_overlay = overlay;
        let r = self.deliver(m, menu);
        self.hwnd = self.main;
        self.target_overlay = false;
        if let Some(w) = self.wins.first() {
            self.rect = rect_of(h(w.hwnd)).unwrap_or(w.rect);
        }
        r
    }
}

impl WinSurface {
    fn deliver(&mut self, m: &ViewerMsg, menu: bool) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match route_input(self.method, None, self.local_idle_ms(), LOCAL_IDLE_MS) {
                InputRoute::Messages if menu => {
                    self.menu_via_messages(m);
                    return Ok(());
                }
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
