//! «Stampa con LanUSB» nel menu contestuale breve di Windows 11.
//!
//! Esplora file di Windows 11 mostra nel menu breve solo le voci dei
//! programmi con un'identità di pacchetto: LanUSB registra un pacchetto
//! «sparse» (`packaging/windows/shell/AppxManifest.xml`) che indica questa
//! DLL come gestore (`IExplorerCommand`) per le immagini. Al clic avvia
//! `lanusbw.exe gui --print "<file>"`, come la voce del menu classico.
//!
//! COM scritto a mano sopra `windows-sys` (niente crate `windows`): una
//! classe, una fabbrica, le due funzioni esportate.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
    use windows_sys::core::{GUID, HRESULT, PWSTR};
    use windows_sys::Win32::Foundation::{CloseHandle, CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    use windows_sys::Win32::System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};
    use windows_sys::Win32::UI::Shell::SHStrDupW;

    /// Deve coincidere con `Clsid` in AppxManifest.xml.
    pub const CLSID_PRINT: GUID = GUID::from_u128(0x7710b4db_5ce8_4c10_92b1_b77bfe0a3317);
    const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
    const IID_ICLASSFACTORY: GUID = GUID::from_u128(0x00000001_0000_0000_c000_000000000046);
    const IID_IEXPLORERCOMMAND: GUID = GUID::from_u128(0xa08ce4d0_fa25_44ab_b57c_c7b1c323e0b9);
    const SIGDN_FILESYSPATH: i32 = 0x8005_8000_u32 as i32;
    const ECS_ENABLED: u32 = 0;
    const ECS_HIDDEN: u32 = 2;
    /// Come `printmenu::MAX_FILES`.
    const MAX_FILES: u32 = 200;

    /// Oggetti vivi + LockServer: con zero la DLL si può scaricare.
    static LIVE: AtomicI32 = AtomicI32::new(0);

    fn same(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    /// Funzione `n` della vtable di un oggetto COM.
    unsafe fn slot<F: Copy>(obj: *mut c_void, n: usize) -> F {
        let vt = *(obj as *const *const usize);
        std::mem::transmute_copy(&*vt.add(n))
    }

    unsafe fn release(obj: *mut c_void) {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 = slot(obj, 2);
        f(obj);
    }

    // ---------------------------------------------------------- selezione

    /// Numero di elementi selezionati (IShellItemArray::GetCount).
    unsafe fn count(items: *mut c_void) -> u32 {
        if items.is_null() {
            return 0;
        }
        let f: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT = slot(items, 7);
        let mut n = 0;
        if f(items, &mut n) < 0 {
            0
        } else {
            n
        }
    }

    /// Percorso del file `i` (GetItemAt + IShellItem::GetDisplayName).
    unsafe fn path_at(items: *mut c_void, i: u32) -> Option<Vec<u16>> {
        let get: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT = slot(items, 8);
        let mut item = std::ptr::null_mut();
        if get(items, i, &mut item) < 0 || item.is_null() {
            return None;
        }
        let name: unsafe extern "system" fn(*mut c_void, i32, *mut PWSTR) -> HRESULT = slot(item, 5);
        let mut p: PWSTR = std::ptr::null_mut();
        let hr = name(item, SIGDN_FILESYSPATH, &mut p);
        release(item);
        if hr < 0 || p.is_null() {
            return None;
        }
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        let v = std::slice::from_raw_parts(p, len).to_vec();
        CoTaskMemFree(p as *const c_void);
        Some(v)
    }

    // ------------------------------------------------------------- aiuti

    fn italian() -> bool {
        // SAFETY: nessun argomento.
        (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == 0x10
    }

    /// Cartella di questa DLL (quella di LanUSB), senza la barra finale.
    fn module_dir() -> Option<Vec<u16>> {
        let mut h = std::ptr::null_mut();
        let mut buf = vec![0u16; 1024];
        // SAFETY: l'indirizzo è di una funzione di questa DLL; buffer e lunghezza coincidono.
        let n = unsafe {
            if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, module_dir as *const u16, &mut h) == 0 {
                return None;
            }
            GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) as usize
        };
        if n == 0 || n >= buf.len() {
            return None;
        }
        buf.truncate(n);
        let cut = buf.iter().rposition(|&c| c == u16::from(b'\\'))?;
        buf.truncate(cut);
        Some(buf)
    }

    fn lanusbw() -> Option<Vec<u16>> {
        let mut p = module_dir()?;
        p.extend("\\lanusbw.exe".encode_utf16());
        Some(p)
    }

    /// Elenco delle foto nella cartella temporanea dell'utente, una per riga
    /// (lo toglie LanUSB dopo averlo letto).
    fn write_list(files: &[Vec<u16>]) -> Option<Vec<u16>> {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
        let p = std::env::temp_dir().join(format!("lanusb-stampa-{}-{t}.txt", std::process::id()));
        let text: String = files.iter().map(|f| String::from_utf16_lossy(f) + "\r\n").collect();
        std::fs::write(&p, text).ok()?;
        Some(p.to_string_lossy().encode_utf16().collect())
    }

    unsafe fn dup(s: &[u16], out: *mut PWSTR) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        let mut z = s.to_vec();
        z.push(0);
        SHStrDupW(z.as_ptr(), out)
    }

    // ----------------------------------------------------- IExplorerCommand

    #[repr(C)]
    struct Command {
        vtbl: *const CommandVtbl,
        refs: AtomicU32,
    }

    #[repr(C)]
    struct CommandVtbl {
        query_interface: unsafe extern "system" fn(*mut Command, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut Command) -> u32,
        release: unsafe extern "system" fn(*mut Command) -> u32,
        get_title: unsafe extern "system" fn(*mut Command, *mut c_void, *mut PWSTR) -> HRESULT,
        get_icon: unsafe extern "system" fn(*mut Command, *mut c_void, *mut PWSTR) -> HRESULT,
        get_tool_tip: unsafe extern "system" fn(*mut Command, *mut c_void, *mut PWSTR) -> HRESULT,
        get_canonical_name: unsafe extern "system" fn(*mut Command, *mut GUID) -> HRESULT,
        get_state: unsafe extern "system" fn(*mut Command, *mut c_void, i32, *mut u32) -> HRESULT,
        invoke: unsafe extern "system" fn(*mut Command, *mut c_void, *mut c_void) -> HRESULT,
        get_flags: unsafe extern "system" fn(*mut Command, *mut u32) -> HRESULT,
        enum_sub_commands: unsafe extern "system" fn(*mut Command, *mut *mut c_void) -> HRESULT,
    }

    static COMMAND_VTBL: CommandVtbl = CommandVtbl {
        query_interface: cmd_qi,
        add_ref: cmd_add_ref,
        release: cmd_release,
        get_title,
        get_icon,
        get_tool_tip,
        get_canonical_name,
        get_state,
        invoke,
        get_flags,
        enum_sub_commands,
    };

    unsafe extern "system" fn cmd_qi(this: *mut Command, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() || riid.is_null() {
            return E_POINTER;
        }
        if same(&*riid, &IID_IUNKNOWN) || same(&*riid, &IID_IEXPLORERCOMMAND) {
            cmd_add_ref(this);
            *out = this as *mut c_void;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }

    unsafe extern "system" fn cmd_add_ref(this: *mut Command) -> u32 {
        (*this).refs.fetch_add(1, Ordering::Relaxed) + 1
    }

    unsafe extern "system" fn cmd_release(this: *mut Command) -> u32 {
        let n = (*this).refs.fetch_sub(1, Ordering::AcqRel) - 1;
        if n == 0 {
            drop(Box::from_raw(this));
            LIVE.fetch_sub(1, Ordering::AcqRel);
        }
        n
    }

    unsafe extern "system" fn get_title(_: *mut Command, _: *mut c_void, out: *mut PWSTR) -> HRESULT {
        let t = if italian() { "Stampa con LanUSB" } else { "Print with LanUSB" };
        dup(&t.encode_utf16().collect::<Vec<_>>(), out)
    }

    // L'icona di LanUSB accanto alla DLL (i programmi non ne hanno una:
    // con «lanusbw.exe,0» Windows mostrava l'icona generica).
    unsafe extern "system" fn get_icon(_: *mut Command, _: *mut c_void, out: *mut PWSTR) -> HRESULT {
        match module_dir() {
            Some(mut p) => {
                p.extend("\\lanusb.ico".encode_utf16());
                dup(&p, out)
            }
            None => E_FAIL,
        }
    }

    unsafe extern "system" fn get_tool_tip(_: *mut Command, _: *mut c_void, out: *mut PWSTR) -> HRESULT {
        if !out.is_null() {
            *out = std::ptr::null_mut();
        }
        E_NOTIMPL
    }

    unsafe extern "system" fn get_canonical_name(_: *mut Command, out: *mut GUID) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        *out = CLSID_PRINT;
        S_OK
    }

    unsafe extern "system" fn get_state(_: *mut Command, items: *mut c_void, _slow: i32, out: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        *out = if (1..=MAX_FILES).contains(&count(items)) { ECS_ENABLED } else { ECS_HIDDEN };
        S_OK
    }

    unsafe extern "system" fn invoke(_: *mut Command, items: *mut c_void, _: *mut c_void) -> HRESULT {
        let files: Vec<Vec<u16>> = (0..count(items).min(MAX_FILES)).filter_map(|i| path_at(items, i)).collect();
        // Più foto: i percorsi in un file (la riga di comando ha un limite).
        let (verb, file) = match files.len() {
            0 => return E_FAIL,
            1 => (" gui --print ", files[0].clone()),
            _ => match write_list(&files) {
                Some(l) => (" gui --print-list ", l),
                None => return E_FAIL,
            },
        };
        let Some(exe) = lanusbw() else { return E_FAIL };
        let q = u16::from(b'"');
        let mut cmd = vec![q];
        cmd.extend(&exe);
        cmd.push(q);
        cmd.extend(verb.encode_utf16());
        cmd.push(q);
        cmd.extend(&file);
        cmd.push(q);
        cmd.push(0);
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut exe_z = exe.clone();
        exe_z.push(0);
        if CreateProcessW(exe_z.as_ptr(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), &si, &mut pi) == 0 {
            return E_FAIL;
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        S_OK
    }

    unsafe extern "system" fn get_flags(_: *mut Command, out: *mut u32) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        *out = 0; // ECF_DEFAULT
        S_OK
    }

    unsafe extern "system" fn enum_sub_commands(_: *mut Command, out: *mut *mut c_void) -> HRESULT {
        if !out.is_null() {
            *out = std::ptr::null_mut();
        }
        E_NOTIMPL
    }

    // ------------------------------------------------------- IClassFactory

    #[repr(C)]
    struct Factory {
        vtbl: *const FactoryVtbl,
    }
    // SAFETY: la fabbrica è immutabile (solo il puntatore alla vtable statica).
    unsafe impl Sync for Factory {}

    #[repr(C)]
    struct FactoryVtbl {
        query_interface: unsafe extern "system" fn(*mut Factory, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut Factory) -> u32,
        release: unsafe extern "system" fn(*mut Factory) -> u32,
        create_instance: unsafe extern "system" fn(*mut Factory, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        lock_server: unsafe extern "system" fn(*mut Factory, i32) -> HRESULT,
    }

    static FACTORY_VTBL: FactoryVtbl = FactoryVtbl { query_interface: fac_qi, add_ref: fac_add_ref, release: fac_release, create_instance, lock_server };
    static FACTORY: Factory = Factory { vtbl: &FACTORY_VTBL };

    unsafe extern "system" fn fac_qi(this: *mut Factory, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() || riid.is_null() {
            return E_POINTER;
        }
        if same(&*riid, &IID_IUNKNOWN) || same(&*riid, &IID_ICLASSFACTORY) {
            *out = this as *mut c_void;
            S_OK
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }

    // La fabbrica è statica: il conteggio non serve.
    unsafe extern "system" fn fac_add_ref(_: *mut Factory) -> u32 {
        2
    }

    unsafe extern "system" fn fac_release(_: *mut Factory) -> u32 {
        1
    }

    unsafe extern "system" fn create_instance(_: *mut Factory, outer: *mut c_void, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() {
            return E_POINTER;
        }
        *out = std::ptr::null_mut();
        if !outer.is_null() {
            return CLASS_E_NOAGGREGATION;
        }
        LIVE.fetch_add(1, Ordering::AcqRel);
        let obj = Box::into_raw(Box::new(Command { vtbl: &COMMAND_VTBL, refs: AtomicU32::new(1) }));
        let hr = cmd_qi(obj, riid, out);
        cmd_release(obj);
        hr
    }

    unsafe extern "system" fn lock_server(_: *mut Factory, lock: i32) -> HRESULT {
        if lock != 0 {
            LIVE.fetch_add(1, Ordering::AcqRel);
        } else {
            LIVE.fetch_sub(1, Ordering::AcqRel);
        }
        S_OK
    }

    /// # Safety
    /// Chiamata da COM con puntatori validi.
    #[no_mangle]
    pub unsafe extern "system" fn DllGetClassObject(clsid: *const GUID, riid: *const GUID, out: *mut *mut c_void) -> HRESULT {
        if out.is_null() || clsid.is_null() {
            return E_POINTER;
        }
        *out = std::ptr::null_mut();
        if !same(&*clsid, &CLSID_PRINT) {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        fac_qi(&FACTORY as *const Factory as *mut Factory, riid, out)
    }

    #[no_mangle]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        if LIVE.load(Ordering::Acquire) == 0 {
            S_OK
        } else {
            S_FALSE
        }
    }
}
