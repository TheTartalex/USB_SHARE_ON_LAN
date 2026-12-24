//! Appunti di Windows: una finestra invisibile che Windows avvisa a ogni
//! copia (`AddClipboardFormatListener`), senza controlli a ripetizione.

use super::{Cmd, Content, HTML, PNG, RTF, TEXT};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::DataExchange::{AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, RemoveClipboardFormatListener, SetClipboardData};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Shell::{DragQueryFileW, DROPFILES};
use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer, PeekMessageW, PostThreadMessageW, RegisterClassW, SetTimer, HWND_MESSAGE, MSG, PM_NOREMOVE, WM_APP, WM_CLIPBOARDUPDATE, WM_TIMER, WNDCLASSW};

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
/// I programmi mettono i formati uno alla volta: si aspetta che finiscano.
const SETTLE_MS: u32 = 25;

struct Formats {
    html: u32,
    rtf: u32,
    png: u32,
    effect: u32,
    /// Segno sulle copie arrivate da un altro PC: non si rimandano.
    ours: u32,
    no_monitor: u32,
    ignore: u32,
    history: u32,
    cloud: u32,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // L'avviso arriva come chiamata: si ripassa al ciclo dei messaggi.
    if m == WM_CLIPBOARDUPDATE {
        SetTimer(h, 1, SETTLE_MS, None);
        return 0;
    }
    DefWindowProcW(h, m, w, l)
}

/// Appunti aperti: si chiudono da soli.
struct Open;

impl Open {
    fn new(h: HWND) -> Option<Self> {
        // Un altro programma può tenerli per un attimo.
        let until = Instant::now() + Duration::from_millis(800);
        loop {
            // SAFETY: finestra di questo filo.
            if unsafe { OpenClipboard(h) } != 0 {
                return Some(Self);
            }
            if Instant::now() > until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(8));
        }
    }

    fn bytes(&self, format: u32) -> Option<Vec<u8>> {
        // SAFETY: il blocco è degli appunti e resta valido finché sono
        // aperti; si copia prima di sbloccarlo.
        unsafe {
            if IsClipboardFormatAvailable(format) == 0 {
                return None;
            }
            let g = GetClipboardData(format);
            if g.is_null() {
                return None;
            }
            let n = GlobalSize(g);
            let p = GlobalLock(g).cast::<u8>();
            if p.is_null() || n as u64 > super::MAX_MEMORY * 4 {
                return None;
            }
            let v = std::slice::from_raw_parts(p, n).to_vec();
            GlobalUnlock(g);
            Some(v)
        }
    }

    fn put(&self, format: u32, b: &[u8]) {
        // SAFETY: blocco nuovo della misura giusta; passa a Windows solo se
        // SetClipboardData lo accetta, altrimenti si libera.
        unsafe {
            let g = GlobalAlloc(GMEM_MOVEABLE, b.len().max(1));
            if g.is_null() {
                return;
            }
            let p = GlobalLock(g).cast::<u8>();
            if p.is_null() {
                GlobalFree(g);
                return;
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
            GlobalUnlock(g);
            if SetClipboardData(format, g as HANDLE).is_null() {
                GlobalFree(g);
            }
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: aperti da questo filo.
        unsafe { CloseClipboard() };
    }
}

pub fn run(rx: std::sync::mpsc::Receiver<Cmd>, images: bool, mut copied: impl FnMut(Content)) -> Result<(), String> {
    // SAFETY: API di Windows con argomenti validi; finestra e messaggi sono
    // tutti di questo filo.
    unsafe {
        let reg = |n: &str| RegisterClipboardFormatW(wide(n).as_ptr());
        let f = Formats {
            html: reg("HTML Format"),
            rtf: reg("Rich Text Format"),
            png: reg("PNG"),
            effect: reg("Preferred DropEffect"),
            ours: reg("LanUSB Shared Clipboard"),
            no_monitor: reg("ExcludeClipboardContentFromMonitorProcessing"),
            ignore: reg("Clipboard Viewer Ignore"),
            history: reg("CanIncludeInClipboardHistory"),
            cloud: reg("CanUploadToCloudClipboard"),
        };
        let class = wide("LanUSBClip");
        let inst = GetModuleHandleW(std::ptr::null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = inst;
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);
        let h = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), inst, std::ptr::null());
        if h.is_null() || AddClipboardFormatListener(h) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // Gli ordini svegliano il filo con un messaggio.
        let mut m: MSG = std::mem::zeroed();
        PeekMessageW(&mut m, std::ptr::null_mut(), WM_APP, WM_APP, PM_NOREMOVE);
        let (tid, (tx2, orders)) = (GetCurrentThreadId(), std::sync::mpsc::channel());
        std::thread::spawn(move || {
            for c in rx {
                let stop = matches!(c, Cmd::Stop);
                if tx2.send(c).is_err() || PostThreadMessageW(tid, WM_APP, 0, 0) == 0 || stop {
                    return;
                }
            }
        });
        // Prima dell'accensione c'era già qualcosa: non si manda.
        let mut seen = GetClipboardSequenceNumber();
        'on: while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.hwnd.is_null() && m.message == WM_APP {
                while let Ok(o) = orders.try_recv() {
                    match o {
                        Cmd::Stop => break 'on,
                        Cmd::Set(c) => {
                            offer(h, &f, c);
                            seen = GetClipboardSequenceNumber();
                        }
                    }
                }
            } else if m.hwnd == h && m.message == WM_TIMER {
                KillTimer(h, 1);
                let n = GetClipboardSequenceNumber();
                if n != seen {
                    seen = n;
                    if let Some(c) = read(h, &f, images) {
                        copied(c);
                    }
                }
            } else {
                DispatchMessageW(&m);
            }
        }
        RemoveClipboardFormatListener(h);
        DestroyWindow(h);
        Ok(())
    }
}

fn read(h: HWND, f: &Formats, images: bool) -> Option<Content> {
    let o = Open::new(h)?;
    // SAFETY: interroga solo la disponibilità di un formato.
    let has = |x: u32| unsafe { IsClipboardFormatAvailable(x) } != 0;
    let no = |x: u32| o.bytes(x).is_some_and(|b| b.len() >= 4 && b[..4] == [0; 4]);
    // Nostre, oppure segnate come riservate (gestori di password).
    if has(f.ours) || has(f.no_monitor) || has(f.ignore) || no(f.history) || no(f.cloud) {
        return None;
    }
    if has(CF_HDROP) {
        let files = files();
        if !files.is_empty() {
            return Some(Content { formats: vec![], files });
        }
    }
    let mut c = Content::default();
    if let Some(b) = o.bytes(CF_UNICODETEXT) {
        let u: Vec<u16> = b.chunks_exact(2).map(|x| u16::from_le_bytes([x[0], x[1]])).take_while(|&x| x != 0).collect();
        if !u.is_empty() {
            c.formats.push((TEXT.into(), String::from_utf16_lossy(&u).into_bytes()));
        }
    }
    let text = !c.formats.is_empty();
    if let Some(b) = o.bytes(f.html).and_then(|b| super::from_cf_html(&b)) {
        c.formats.push((HTML.into(), b));
    }
    if let Some(mut b) = o.bytes(f.rtf) {
        while b.last() == Some(&0) {
            b.pop();
        }
        c.formats.push((RTF.into(), b));
    }
    // Con il testo (celle di Excel) l'immagine è solo un doppione pesante.
    let mut dib = None;
    if images && !text {
        if let Some(b) = o.bytes(f.png) {
            c.formats.push((PNG.into(), b));
        } else {
            dib = o.bytes(CF_DIB);
        }
    }
    drop(o);
    // La conversione a appunti già chiusi, per non farli aspettare a nessuno.
    if let Some(p) = dib.and_then(|d| super::dib_to_png(&d)) {
        c.formats.push((PNG.into(), p));
    }
    Some(c)
}

fn files() -> Vec<PathBuf> {
    // SAFETY: appunti aperti dal chiamante; le misure le dà Windows.
    unsafe {
        let d = GetClipboardData(CF_HDROP);
        if d.is_null() {
            return vec![];
        }
        let n = DragQueryFileW(d, u32::MAX, std::ptr::null_mut(), 0);
        (0..n)
            .map(|i| {
                let len = DragQueryFileW(d, i, std::ptr::null_mut(), 0);
                let mut b = vec![0u16; len as usize + 1];
                let k = DragQueryFileW(d, i, b.as_mut_ptr(), b.len() as u32);
                PathBuf::from(std::ffi::OsString::from_wide(&b[..k as usize]))
            })
            .collect()
    }
}

fn offer(h: HWND, f: &Formats, c: Content) {
    // Le conversioni prima di aprire gli appunti.
    let dib = c.formats.iter().find(|x| x.0 == PNG).and_then(|x| super::png_to_dib(&x.1));
    let Some(o) = Open::new(h) else {
        tracing::warn!("appunti condivisi: appunti occupati da un altro programma");
        return;
    };
    // SAFETY: appunti aperti da questo filo.
    unsafe { EmptyClipboard() };
    o.put(f.ours, &[1]);
    for (m, b) in &c.formats {
        match m.as_str() {
            TEXT => {
                // A capo come si usa su Windows.
                let t = String::from_utf8_lossy(b).replace("\r\n", "\n").replace('\n', "\r\n");
                let u: Vec<u8> = t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
                o.put(CF_UNICODETEXT, &u);
            }
            HTML => {
                let mut v = super::to_cf_html(b);
                v.push(0);
                o.put(f.html, &v);
            }
            RTF => {
                let mut v = b.clone();
                v.push(0);
                o.put(f.rtf, &v);
            }
            PNG => o.put(f.png, b),
            _ => {}
        }
    }
    if let Some(d) = dib {
        o.put(CF_DIB, &d);
    }
    if !c.files.is_empty() {
        let head = DROPFILES { pFiles: std::mem::size_of::<DROPFILES>() as u32, pt: windows_sys::Win32::Foundation::POINT { x: 0, y: 0 }, fNC: 0, fWide: 1 };
        let mut v = vec![0u8; std::mem::size_of::<DROPFILES>()];
        // SAFETY: stessa misura; DROPFILES sono solo numeri.
        unsafe { std::ptr::copy_nonoverlapping(std::ptr::from_ref(&head).cast::<u8>(), v.as_mut_ptr(), v.len()) };
        for p in &c.files {
            v.extend(p.as_os_str().encode_wide().chain([0]).flat_map(u16::to_le_bytes));
        }
        v.extend([0, 0]);
        o.put(CF_HDROP, &v);
        // Copia, non spostamento.
        o.put(f.effect, &1u32.to_le_bytes());
    }
}
