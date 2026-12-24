//! «Stampa immagini» di Windows per una o più foto, dentro questo processo.
//!
//! È la stessa finestra di clic destro → Stampa su una foto: il componente
//! di Windows (photowiz.dll) riceve i file come se ci fossero stati
//! trascinati sopra. Restando nel nostro processo, la cattura delle
//! finestre dei programmi remoti la trova e la trasmette al client.

use std::path::PathBuf;

/// Apre la finestra e aspetta che venga chiusa. Con `clean` toglie poi le
/// foto e la loro cartella: erano copie mandate dal client solo per questo.
/// Una cartella vale per tutte le foto che contiene (centinaia di nomi non
/// stanno in una riga di comando di Windows).
pub fn run(files: &[PathBuf], clean: bool) -> anyhow::Result<()> {
    let files = &expand(files);
    if let Some(f) = files.iter().find(|f| !f.is_file()) {
        anyhow::bail!("{}: {}", f.display(), lanusb_core::tr!("file non trovato", "file not found"));
    }
    anyhow::ensure!(!files.is_empty(), lanusb_core::tr!("nessuna foto", "no photos"));
    let r = imp::run(files);
    if clean {
        files.iter().for_each(|f| drop(std::fs::remove_file(f)));
        // Solo se è rimasta vuota.
        let _ = files[0].parent().map(std::fs::remove_dir);
    }
    r
}

fn expand(files: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for f in files {
        if f.is_dir() {
            let mut v: Vec<PathBuf> = std::fs::read_dir(f).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
            v.sort();
            out.append(&mut v);
        } else {
            out.push(f.clone());
        }
    }
    out
}

#[cfg(not(windows))]
mod imp {
    pub fn run(_files: &[std::path::PathBuf]) -> anyhow::Result<()> {
        anyhow::bail!(lanusb_core::tr!("«Stampa immagini» esiste solo su Windows", "\"Print Pictures\" only exists on Windows"))
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, Instant};
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM, POINTL};
    use windows_sys::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows_sys::Win32::System::Ole::OleInitialize;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHCreateShellItemArrayFromIDLists, ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, SW_SHOWNORMAL};

    const fn guid(d1: u32, d2: u16, d3: u16, d4: [u8; 8]) -> GUID {
        GUID { data1: d1, data2: d2, data3: d3, data4: d4 }
    }
    /// Photo Printing Wizard (photowiz.dll), il «print» delle immagini.
    const CLSID_PRINT_PHOTOS: GUID = guid(0x60fd46de, 0xf830, 0x4894, [0xa6, 0x28, 0x6f, 0xa8, 0x1b, 0xc0, 0x19, 0x0d]);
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

    /// Le foto «trascinate» sul componente di stampa.
    unsafe fn drop_on_wizard(files: &[PathBuf]) -> Result<(), String> {
        let ids: Vec<_> = files.iter().map(|f| ILCreateFromPathW(wide(f.as_os_str()).as_ptr())).collect();
        let mut item: *mut c_void = std::ptr::null_mut();
        let hr = if ids.iter().any(|i| i.is_null()) {
            i32::MIN
        } else {
            let refs: Vec<*const _> = ids.iter().map(|i| *i as *const _).collect();
            SHCreateShellItemArrayFromIDLists(refs.len() as u32, refs.as_ptr(), &mut item)
        };
        ids.iter().filter(|i| !i.is_null()).for_each(|i| ILFree(*i));
        if hr < 0 {
            return Err(format!("SHCreateShellItemArrayFromIDLists 0x{hr:08x}"));
        }
        let mut data: *mut c_void = std::ptr::null_mut();
        // IShellItemArray::BindToHandler: stesso posto e stessa forma di IShellItem.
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

    pub fn run(files: &[PathBuf]) -> anyhow::Result<()> {
        unsafe {
            OleInitialize(std::ptr::null_mut());
            if let Err(e) = drop_on_wizard(files) {
                tracing::warn!("Stampa immagini diretta non riuscita ({e}): si usa il comando Stampa del file");
                for f in files {
                    shell_print(f).map_err(|e2| anyhow::anyhow!("{e}; {e2}"))?;
                }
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_stands_for_its_photos() {
        let d = tempfile::tempdir().unwrap();
        for n in ["b.jpg", "a.jpg", ".c.jpg.part"] {
            std::fs::write(d.path().join(n), b"x").unwrap();
        }
        assert_eq!(super::expand(&[d.path().into()]), [d.path().join("a.jpg"), d.path().join("b.jpg")]);
    }
}
