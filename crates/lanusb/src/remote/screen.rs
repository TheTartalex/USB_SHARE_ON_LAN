//! Guardia dello schermo virtuale, nella sessione dell'utente.
//!
//! Chi lavora al server non deve mai perdere il mouse o l'immagine per colpa
//! dello schermo su cui stanno i programmi nascosti:
//! * il puntatore finito lì torna sul monitor vero;
//! * con Win+P «Solo secondo schermo» torna l'immagine sul monitor vero;
//! * quando nessun programma nascosto lo usa, lo schermo esce dal desktop.

use super::win;
use lanusb_core::autoshare::remoteapp::{bring_onto, cursor_home, screen_fix, virtual_monitor_origin, Rect, ScreenFix, Screens};
use lanusb_core::tr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetPropW, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, SetCursorPos, SetPropW, SetWindowPos, ShowWindowAsync, GW_OWNER, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOZORDER, SW_MAXIMIZE, SW_SHOWNOACTIVATE,
};

/// Programmi nascosti trasmessi adesso da questo processo.
static USERS: AtomicUsize = AtomicUsize::new(0);
/// Ultimo comando dato con il mouse vero, e se un pulsante è rimasto giù.
static INJECTED_AT: AtomicU32 = AtomicU32::new(0);
static HELD: AtomicBool = AtomicBool::new(false);

/// Dopo l'ultimo comando di un client il puntatore resta dov'è per poco:
/// un menu aperto non si deve chiudere tra un clic e l'altro.
const AFTER_INJECT_MS: u32 = 3000;

/// Lo schermo virtuale serve finché questo vive.
pub struct InUse(());

pub fn in_use() -> InUse {
    USERS.fetch_add(1, Ordering::SeqCst);
    InUse(())
}

impl Drop for InUse {
    fn drop(&mut self) {
        USERS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// LanUSB ha appena mosso il mouse vero; `held`: un pulsante è giù.
pub fn injected(held: bool) {
    HELD.store(held, Ordering::SeqCst);
    // SAFETY: nessun argomento.
    INJECTED_AT.store(unsafe { GetTickCount() }.max(1), Ordering::SeqCst);
}

/// Un client sta usando il mouse vero in questo momento? No appena chi è al
/// server lo muove.
fn busy() -> bool {
    let at = INJECTED_AT.load(Ordering::SeqCst);
    if at == 0 {
        return false;
    }
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: struttura nostra con la sua dimensione.
    let (now, ok) = unsafe { (GetTickCount(), GetLastInputInfo(&mut li)) };
    // Più di 100 ms dopo il nostro comando: è stato il mouse di chi è qui.
    if ok != 0 && (100..i32::MAX as u32).contains(&li.dwTime.wrapping_sub(at)) {
        return false;
    }
    HELD.load(Ordering::SeqCst) || now.wrapping_sub(at) < AFTER_INJECT_MS
}

fn z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Segna la finestra come tenuta sullo schermo virtuale da LanUSB.
pub(super) fn mark(hwnd: HWND) {
    // SAFETY: nome terminato da zero; una finestra chiusa dà solo errore.
    unsafe { SetPropW(hwnd, z("LanUSB.Nascosta").as_ptr(), 1 as _) };
}

fn marked(hwnd: HWND) -> bool {
    // SAFETY: come sopra.
    !unsafe { GetPropW(hwnd, z("LanUSB.Nascosta").as_ptr()) }.is_null()
}

fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: scrive un u32 nostro.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

unsafe extern "system" fn all_windows(hwnd: HWND, p: LPARAM) -> BOOL {
    (*(p as *mut Vec<isize>)).push(hwnd as isize);
    1
}

/// Finestre che si vedono sullo schermo virtuale: (tenute da LanUSB, altre).
fn windows_on(vm: &Rect) -> (Vec<isize>, Vec<isize>) {
    let mut all: Vec<isize> = Vec::new();
    // SAFETY: la funzione scrive nel vettore passato, che vive fino a dopo.
    unsafe { EnumWindows(Some(all_windows), &mut all as *mut Vec<isize> as LPARAM) };
    let hidden: std::collections::HashSet<u32> = all.iter().filter(|&&w| marked(w as HWND)).map(|&w| pid_of(w as HWND)).collect();
    let on = all.into_iter().filter(|&w| {
        let h = w as HWND;
        // SAFETY: solo letture; una finestra chiusa nel frattempo dà zero.
        let seen = unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 };
        // Barra delle applicazioni, sfondo e simili sono di Windows.
        seen && !win::cloaked(h)
            && !matches!(win::class_of(h).as_str(), "Shell_SecondaryTrayWnd" | "Shell_TrayWnd" | "Progman" | "WorkerW" | "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow" | "TopLevelWindowForOverflowXamlIsland" | "tooltips_class32" | "LanUSBTray")
            && win::rect_of(h).map(|r| win::to_rect(&r)).is_some_and(|r| r.w > 1 && r.h > 1 && vm.contains_point(r.center()))
    });
    on.partition(|&w| hidden.contains(&pid_of(w as HWND)))
}

/// Riporta su `real` una finestra di chi lavora al server.
fn move_home(w: isize, real: &Rect) {
    let h = w as HWND;
    // SAFETY: una finestra chiusa nel frattempo dà solo errore; le versioni
    // «Async» non restano ferme su un programma bloccato.
    unsafe {
        if !GetWindow(h, GW_OWNER).is_null() {
            return;
        }
        let max = IsZoomed(h) != 0;
        if max {
            ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            std::thread::sleep(Duration::from_millis(150));
        }
        let Some(r) = win::rect_of(h).map(|r| win::to_rect(&r)) else { return };
        let to = bring_onto(&r, real, None);
        SetWindowPos(h, std::ptr::null_mut(), to.x, to.y, to.w as i32, to.h as i32, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        if max {
            ShowWindowAsync(h, SW_MAXIMIZE);
        }
    }
}

unsafe extern "system" fn each_monitor(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
    let mut i: MONITORINFOEXW = std::mem::zeroed();
    i.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(m, &mut i as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
        let r = i.monitorInfo.rcMonitor;
        (*(p as *mut Vec<(String, [i32; 4], u32)>)).push((win::wide_str(&i.szDevice), [r.left, r.top, r.right, r.bottom], i.monitorInfo.dwFlags));
    }
    1
}

/// Disposizione degli schermi, da confrontare con quella di prima. Leggera:
/// non interroga la scheda video.
fn layout() -> Vec<(String, [i32; 4], u32)> {
    let mut v: Vec<(String, [i32; 4], u32)> = Vec::new();
    // SAFETY: come in `windows_on`.
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each_monitor), &mut v as *mut _ as LPARAM) };
    v.sort();
    v
}

fn act(fix: ScreenFix) -> bool {
    match fix {
        ScreenFix::BringBack => {
            tracing::warn!("si vede solo lo schermo virtuale: rimetto l'immagine sul monitor vero");
            let ok = win::bring_back_real();
            if ok {
                crate::notify::show(crate::notify::Note {
                    title: tr!("Immagine riportata sul monitor", "Picture back on the monitor").into(),
                    body: tr!("Windows stava usando solo lo schermo virtuale di LanUSB, che non si vede.", "Windows was only using the virtual screen of LanUSB, which nobody can see.").into(),
                    actions: vec![],
                });
            }
            ok
        }
        ScreenFix::RealFirst => win::make_real_first(),
        ScreenFix::Detach => win::detach_virtual_display(),
    }
}

/// Avvia la guardia (una per processo).
pub fn guard() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !STARTED.swap(true, Ordering::SeqCst) {
        let _ = std::thread::Builder::new().name("schermo".into()).spawn(watch);
    }
}

fn watch() {
    win::dpi();
    let mut seen = None;
    let mut looked: Option<Instant> = None;
    let mut wait_until: Option<Instant> = None;
    let mut failures = 0u32;
    let mut unused_since: Option<Instant> = None;
    let mut last_good: Option<(i32, i32)> = None;
    // Schermi al momento: veri e virtuale.
    let mut real: Vec<Rect> = Vec::new();
    let mut vm: Option<Rect> = None;
    let mut ticks = 0u32;
    loop {
        std::thread::sleep(if vm.is_some() { Duration::from_millis(40) } else { Duration::from_secs(1) });
        if let Some(v) = vm {
            let mut p = POINT { x: 0, y: 0 };
            // SAFETY: struttura nostra. Con la schermata di blocco non riesce.
            if unsafe { GetCursorPos(&mut p) } != 0 {
                let at = (p.x, p.y);
                if let Some((x, y)) = cursor_home(at, last_good, &real, &v, busy()) {
                    HELD.store(false, Ordering::SeqCst);
                    // SAFETY: due numeri.
                    unsafe { SetCursorPos(x, y) };
                } else if real.iter().any(|r| r.contains_point(at)) {
                    last_good = Some(at);
                }
            }
            ticks = ticks.wrapping_add(1);
            // Il resto una volta al secondo.
            if !ticks.is_multiple_of(25) {
                continue;
            }
        }
        // Schermi cambiati (Win+P): si guarda subito, anche se si aspettava per
        // un tentativo non riuscito.
        let now = layout();
        if seen.as_ref() == Some(&now) && wait_until.is_some_and(|t| Instant::now() < t) {
            continue;
        }
        wait_until = None;
        let every = Duration::from_secs(if vm.is_some() { 5 } else { 60 });
        if seen.as_ref() == Some(&now) && looked.is_some_and(|t| t.elapsed() < every) {
            continue;
        }
        seen = Some(now);
        looked = Some(Instant::now());
        let mons = win::monitors();
        real = mons.iter().filter(|m| !m.2).map(|m| m.1).collect();
        vm = mons.iter().find(|m| m.2).map(|m| m.1);
        let Some(v) = vm else {
            unused_since = None;
            continue;
        };
        // Desktop remoto ha i suoi schermi; uno schermo virtuale installato
        // da un altro programma non è affar nostro.
        if win::remote_desktop() || !lanusb_core::system_changes::virtual_display_is_ours(&crate::config::data_dir()) {
            vm = None;
            continue;
        }
        let (ours, others) = windows_on(&v);
        if let Some(home) = real.first() {
            others.iter().for_each(|&w| move_home(w, home));
        }
        let off = !crate::server_admin::ServerSettings::system().virtual_screen;
        let needed = !off && (USERS.load(Ordering::SeqCst) > 0 || !ours.is_empty());
        if needed {
            unused_since = None;
        }
        let idle_s = if needed { 0 } else if off { u64::MAX } else { unused_since.get_or_insert_with(Instant::now).elapsed().as_secs() };
        let s = Screens { real: real.len(), real_waiting: real.is_empty() && win::real_monitor_waiting(), virtual_on: true, virtual_first: (v.x, v.y) == (0, 0), needed, idle_s };
        if let Some(fix) = screen_fix(&s) {
            let ok = act(fix);
            tracing::info!("schermo virtuale: {fix:?} con {s:?}: {}", if ok { "fatto" } else { "non riuscito" });
            // Tolto dal vero: si rilegge subito com'è adesso.
            looked = None;
            // Non riesce: sempre più di rado, per non far lampeggiare gli schermi.
            failures = if ok { 0 } else { failures + 1 };
            if !ok {
                // Senza immagine si riprova comunque spesso.
                let most = if fix == ScreenFix::BringBack { 2 } else { 6 };
                wait_until = Some(Instant::now() + Duration::from_secs(5 << failures.min(most)));
            }
        }
    }
}

/// Origine dello schermo virtuale rispetto a quelli veri dopo averne
/// spostato l'origine di `(dx, dy)`.
pub(super) fn shifted(real: &[Rect], dx: i32, dy: i32) -> (Vec<Rect>, (i32, i32)) {
    let moved: Vec<Rect> = real.iter().map(|r| Rect { x: r.x - dx, y: r.y - dy, ..*r }).collect();
    let origin = virtual_monitor_origin(&moved);
    (moved, origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn injected_input_keeps_the_pointer_for_a_moment() {
        assert!(!busy());
        injected(false);
        assert!(busy());
        INJECTED_AT.store(unsafe { GetTickCount() }.wrapping_sub(AFTER_INJECT_MS + 1000).max(1), Ordering::SeqCst);
        assert!(!busy());
        INJECTED_AT.store(0, Ordering::SeqCst);
    }

    #[test]
    fn real_monitor_becomes_the_first_one() {
        let (m, o) = shifted(&[Rect { x: 1920, y: 0, w: 2560, h: 1440 }, Rect { x: 4480, y: 100, w: 1920, h: 1080 }], 1920, 0);
        assert_eq!((m[0].x, m[0].y, m[1].x, m[1].y), (0, 0, 2560, 100));
        assert_eq!(o, (4480, 1440));
    }

    #[test]
    fn screens_are_read() {
        // Con Wine c'è uno schermo solo, vero.
        win::dpi();
        assert!(!layout().is_empty());
        assert!(!win::monitors().is_empty());
        let _ = windows_on(&Rect { x: 0, y: 0, w: 100, h: 100 });
        let _ = win::real_monitor_waiting();
    }
}
