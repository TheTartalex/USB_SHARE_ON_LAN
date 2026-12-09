//! Carica la DLL come fa Esplora file e prova la voce del menu.
#![cfg(windows)]

use std::ffi::c_void;
use windows_sys::core::{GUID, HRESULT, PWSTR};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::Shell::{SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem};

const CLSID: GUID = GUID::from_u128(0x7710b4db_5ce8_4c10_92b1_b77bfe0a3317);
const IID_ICLASSFACTORY: GUID = GUID::from_u128(0x00000001_0000_0000_c000_000000000046);
const IID_IEXPLORERCOMMAND: GUID = GUID::from_u128(0xa08ce4d0_fa25_44ab_b57c_c7b1c323e0b9);
const IID_ISHELLITEM: GUID = GUID::from_u128(0x43826d1e_e718_42ee_bc55_a1e261c37bfe);
const IID_ISHELLITEMARRAY: GUID = GUID::from_u128(0xb63ea76d_1f85_456f_a19c_48159efa858b);

unsafe fn slot<F: Copy>(obj: *mut c_void, n: usize) -> F {
    let vt = *(obj as *const *const usize);
    std::mem::transmute_copy(&*vt.add(n))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

unsafe fn take(p: PWSTR) -> String {
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
    CoTaskMemFree(p as *const c_void);
    s
}

#[test]
fn explorer_command() {
    unsafe {
        CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        let exe = std::env::current_exe().unwrap();
        // target\debug\lanusb_shell.dll: la prova può essere in target\debug\deps
        // o, con le versioni nuove di Cargo, in target\debug\build\...
        let dll = exe.ancestors().map(|d| d.join("lanusb_shell.dll")).find(|p| p.is_file()).expect("lanusb_shell.dll non trovata: prima cargo build -p lanusb-shell");
        let h = LoadLibraryW(wide(&dll.to_string_lossy()).as_ptr());
        assert!(!h.is_null(), "{} non caricata", dll.display());
        let get = GetProcAddress(h, c"DllGetClassObject".as_ptr() as *const u8).expect("DllGetClassObject");
        let get: unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT = std::mem::transmute(get);
        let mut fac = std::ptr::null_mut();
        assert_eq!(get(&CLSID, &IID_ICLASSFACTORY, &mut fac), 0);
        let create: unsafe extern "system" fn(*mut c_void, *mut c_void, *const GUID, *mut *mut c_void) -> HRESULT = slot(fac, 3);
        let mut cmd = std::ptr::null_mut();
        assert_eq!(create(fac, std::ptr::null_mut(), &IID_IEXPLORERCOMMAND, &mut cmd), 0);

        let title: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut PWSTR) -> HRESULT = slot(cmd, 3);
        let mut p = std::ptr::null_mut();
        assert_eq!(title(cmd, std::ptr::null_mut(), &mut p), 0);
        let t = take(p);
        assert!(t == "Stampa con LanUSB" || t == "Print with LanUSB", "{t}");

        let icon: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut PWSTR) -> HRESULT = slot(cmd, 4);
        assert_eq!(icon(cmd, std::ptr::null_mut(), &mut p), 0);
        let i = take(p);
        assert!(i.ends_with("\\lanusbw.exe,0"), "{i}");

        // Nessuna selezione: voce nascosta. Una foto (con lettere accentate): attiva.
        let state: unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut u32) -> HRESULT = slot(cmd, 7);
        let mut st = 9;
        assert_eq!(state(cmd, std::ptr::null_mut(), 0, &mut st), 0);
        assert_eq!(st, 2);
        let dir = std::env::temp_dir().join("lanusb shell àè");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("Foto è già.jpg");
        std::fs::write(&file, [0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
        let mut item = std::ptr::null_mut();
        assert_eq!(SHCreateItemFromParsingName(wide(&file.to_string_lossy()).as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEM, &mut item), 0);
        let mut arr = std::ptr::null_mut();
        assert_eq!(SHCreateShellItemArrayFromShellItem(item, &IID_ISHELLITEMARRAY, &mut arr), 0);
        assert_eq!(state(cmd, arr, 0, &mut st), 0);
        assert_eq!(st, 0);

        let release: unsafe extern "system" fn(*mut c_void) -> u32 = slot(cmd, 2);
        assert_eq!(release(cmd), 0);
        let unload = GetProcAddress(h, c"DllCanUnloadNow".as_ptr() as *const u8).unwrap();
        let unload: unsafe extern "system" fn() -> HRESULT = std::mem::transmute(unload);
        assert_eq!(unload(), 0);
    }
}
