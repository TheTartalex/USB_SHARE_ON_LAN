//! «Stampa immagini» di Windows per un file, aperto dentro questo processo.
//!
//! È la stessa finestra di clic destro → Stampa su una foto: il componente
//! di Windows (photowiz.dll) riceve il file come se ci fosse stato
//! trascinato sopra. Restando nel nostro processo, la cattura delle
//! finestre dei programmi remoti la trova e la trasmette al client.

use std::path::Path;

/// Apre la finestra e aspetta che venga chiusa.
pub fn run(file: &Path) -> anyhow::Result<()> {
    if !file.is_file() {
        anyhow::bail!("{}: {}", file.display(), lanusb_core::tr!("file non trovato", "file not found"));
    }
    imp::run(file)
}

#[cfg(not(windows))]
mod imp {
    pub fn run(_file: &std::path::Path) -> anyhow::Result<()> {
        anyhow::bail!(lanusb_core::tr!("«Stampa immagini» esiste solo su Windows", "\"Print Pictures\" only exists on Windows"))
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::time::{Duration, Instant};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINTL};
    use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows_sys::Win32::System::Ole::OleInitialize;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Shell::{SHCreateItemFromParsingName, ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNORMAL};

    const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
        GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
    }
    /// Photo Printing Wizard (photowiz.dll), il «print» delle immagini.
    const CLSID_PRINT_PHOTOS: GUID = guid(0x60fd46de, 0xf830, 0x4894, [0xa6, 0x28, 0x6f, 0xa8, 0x1b, 0xc0, 0x19, 0x0d]);
    const IID_ISHELLITEM: GUID = guid(0x43826d1e, 0xe718, 0x42ee, [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe]);
    const IID_IDATAOBJECT: GUID = guid(0x0000010e, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const IID_IDROPTARGET: GUID = guid(0x00000122, 0, 0, [0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
    const BHID_DATAOBJECT: GUID = guid(0xb8c0bd9f, 0xed24, 0x455c, [0x83, 0xe6, 0xd5, 0x39, 0x0c, 0x4f, 0xe8, 0xc4]);

    type Release = unsafe extern "system" fn(*mut c_void) -> u32;
    type BindToHandler = unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> i32;
    type DragEnter = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, POINTL, *mut u32) -> i32;

    /// Funzione `i` della tabella di un oggetto COM.
    unsafe fn slot(obj: *mut c_void, i: usize) -> *const c_void {
        let vtbl = *(obj as *const *const *const c_void);
        *vtbl.add(i)
    }

    unsafe fn release(obj: *mut c_void) {
        if !obj.is_null() {
            let f: Release = std::mem::transmute(slot(obj, 2));
            f(obj);
        }
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// Il file «trascinato» sul componente di stampa delle foto.
    unsafe fn drop_on_wizard(file: &Path) -> Result<(), String> {
        let path = wide(file.as_os_str());
        let mut item: *mut c_void = std::ptr::null_mut();
        let hr = SHCreateItemFromParsingName(path.as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM, &mut item);
        if hr < 0 {
            return Err(format!("SHCreateItemFromParsingName 0x{hr:08x}"));
        }
        let mut data: *mut c_void = std::ptr::null_mut();
        let bind: BindToHandler = std::mem::transmute(slot(item, 3));
        let hr = bind(item, std::ptr::null_mut(), &BHID_DATAOBJECT, &IID_IDATAOBJECT, &mut data);
        release(item);
        if hr < 0 {
            return Err(format!("BindToHandler 0x{hr:08x}"));
        }
        let mut target: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID_PRINT_PHOTOS, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, &IID_IDROPTARGET, &mut target);
        if hr < 0 {
            release(data);
            return Err(format!("CoCreateInstance 0x{hr:08x}"));
        }
        let pt = POINTL { x: 0, y: 0 };
        // DragEnter (3) e Drop (6), con copia/collegamento ammessi.
        let mut effect = 1 | 4;
        let enter: DragEnter = std::mem::transmute(slot(target, 3));
        let mut hr = enter(target, data, 0, pt, &mut effect);
        if hr >= 0 {
            let drop: DragEnter = std::mem::transmute(slot(target, 6));
            hr = drop(target, data, 0, pt, &mut effect);
        }
        release(target);
        release(data);
        if hr < 0 {
            return Err(format!("Drop 0x{hr:08x}"));
        }
        Ok(())
    }

    /// Ripiego: il comando «Stampa» del file, come dal menu.
    unsafe fn shell_print(file: &Path) -> Result<(), String> {
        let path = wide(file.as_os_str());
        let verb = wide(std::ffi::OsStr::new("print"));
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC;
        info.lpVerb = verb.as_ptr();
        info.lpFile = path.as_ptr();
        info.nShow = SW_SHOWNORMAL;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        Ok(())
    }

    unsafe extern "system" fn visible_cb(hwnd: HWND, l: LPARAM) -> BOOL {
        let found = &mut *(l as *mut bool);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == GetCurrentProcessId() && IsWindowVisible(hwnd) != 0 {
            *found = true;
            return 0;
        }
        1
    }

    fn has_window() -> bool {
        let mut found = false;
        unsafe { EnumWindows(Some(visible_cb), &mut found as *mut bool as LPARAM) };
        found
    }

    pub fn run(file: &Path) -> anyhow::Result<()> {
        unsafe {
            OleInitialize(std::ptr::null_mut());
            if let Err(e) = drop_on_wizard(file) {
                tracing::warn!("Stampa immagini diretta non riuscita ({e}): si usa il comando Stampa del file");
                shell_print(file).map_err(|e2| anyhow::anyhow!("{e}; {e2}"))?;
            }
        }
        // La finestra vive in questo processo: si resta finché c'è.
        let start = Instant::now();
        let mut seen = false;
        let mut gone_since: Option<Instant> = None;
        let mut msg: MSG = unsafe { std::mem::zeroed() };
        loop {
            unsafe {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if has_window() {
                seen = true;
                gone_since = None;
            } else if seen {
                let t = *gone_since.get_or_insert_with(Instant::now);
                if t.elapsed() >= Duration::from_secs(2) {
                    return Ok(());
                }
            } else if start.elapsed() >= Duration::from_secs(60) {
                anyhow::bail!(lanusb_core::tr!("la finestra «Stampa immagini» non si è aperta", "the \"Print Pictures\" window did not open"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
