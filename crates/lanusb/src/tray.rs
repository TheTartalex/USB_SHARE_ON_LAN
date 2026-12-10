//! Icona di LanUSB nell'area di notifica (Windows): clic = apre la finestra
//! di LanUSB; tasto destro = menu (Apri, Scollega tutto, Diagnostica,
//! Impostazioni). «Scollega tutto» anche con una combinazione di tasti, da
//! qualunque programma, se scelta nelle Impostazioni (di default nessuna).
//! Sugli altri sistemi non fa niente (Debian e macOS: collegamento
//! «LanUSB» nel menu delle applicazioni).

use std::path::PathBuf;

/// Avvia l'icona su un thread suo (resta finché il processo vive).
pub fn spawn(launcher: PathBuf) {
    #[cfg(windows)]
    {
        std::thread::Builder::new().name("tray".into()).spawn(move || imp::run(launcher)).ok();
    }
    #[cfg(not(windows))]
    let _ = launcher;
}

#[cfg(windows)]
mod imp {
    use std::path::PathBuf;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const WM_TRAY: u32 = WM_APP + 1;
    const CMD_OPEN: usize = 1;
    const CMD_DOCTOR: usize = 2;
    const CMD_SETTINGS: usize = 3;
    const CMD_DISCONNECT_ALL: usize = 4;
    const HOTKEY_DISCONNECT_ALL: i32 = 1;

    static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();
    /// Combinazione registrata adesso (None = nessuna).
    static HOTKEY: std::sync::Mutex<Option<crate::client_shortcuts::Hotkey>> = std::sync::Mutex::new(None);
    const HOTKEY_TIMER: usize = 2;

    /// Registra la combinazione scelta nelle Impostazioni (se è cambiata).
    unsafe fn update_hotkey(hwnd: HWND) {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_NOREPEAT};
        let wanted = crate::client_shortcuts::disconnect_all_hotkey(&crate::client_shortcuts::load());
        let mut cur = HOTKEY.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if *cur == wanted {
            return;
        }
        if cur.is_some() {
            UnregisterHotKey(hwnd, HOTKEY_DISCONNECT_ALL);
        }
        *cur = None;
        if let Some(h) = wanted {
            let (mods, vk) = h.windows_codes();
            // Se un altro programma usa già la combinazione, resta la voce del menu.
            if RegisterHotKey(hwnd, HOTKEY_DISCONNECT_ALL, mods | MOD_NOREPEAT, vk) != 0 {
                *cur = Some(h);
                tracing::info!("«Scollega tutto» con {}", h.canonical());
            } else {
                tracing::warn!("combinazione {} già usata da un altro programma", h.canonical());
            }
        }
    }
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
    static ICON: OnceLock<isize> = OnceLock::new();

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn open(page: &str) {
        if let Some(l) = LAUNCHER.get() {
            let _ = std::process::Command::new(l).args(["gui", "--page", page]).spawn();
        }
    }

    /// «Scollega tutto» in un processo a sé (la finestra dell'icona non aspetta).
    fn disconnect_all() {
        if let Some(l) = LAUNCHER.get() {
            let mut c = std::process::Command::new(l);
            c.arg("disconnect-all");
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000);
            }
            let _ = c.spawn();
        }
    }

    fn data(hwnd: HWND) -> NOTIFYICONDATAW {
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid
    }

    /// Vero se l'icona è stata messa (all'accesso la barra delle applicazioni
    /// può non essere ancora pronta: si riprova ogni 2 secondi).
    fn add(hwnd: HWND) -> bool {
        let mut nid = data(hwnd);
        nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = *ICON.get().unwrap_or(&0) as HICON;
        let tip = w(lanusb_core::tr!("LanUSB · dispositivi USB in rete", "LanUSB · USB devices over the network"));
        let n = tip.len().min(nid.szTip.len());
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        nid.szTip[nid.szTip.len() - 1] = 0;
        // Già presente (Esplora risorse non riavviato): va bene lo stesso.
        unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 || Shell_NotifyIconW(windows_sys::Win32::UI::Shell::NIM_MODIFY, &nid) != 0 }
    }

    const RETRY_TIMER: usize = 1;

    unsafe fn menu(hwnd: HWND) {
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let mut disconnect = lanusb_core::tr!("Scollega tutto", "Disconnect all").to_string();
        if let Some(h) = *HOTKEY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            disconnect = format!("{disconnect}\t{}", h.label(lanusb_core::i18n::italian()));
        }
        let items = [
            (CMD_OPEN, lanusb_core::tr!("Apri LanUSB", "Open LanUSB").to_string()),
            (CMD_DISCONNECT_ALL, disconnect),
            (CMD_DOCTOR, lanusb_core::tr!("Diagnostica", "Diagnostics").to_string()),
            (CMD_SETTINGS, lanusb_core::tr!("Impostazioni", "Settings").to_string()),
        ];
        for (id, label) in items {
            let t = w(&label);
            AppendMenuW(m, MF_STRING, id, t.as_ptr());
        }
        SetMenuDefaultItem(m, CMD_OPEN as u32, 0);
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        // Senza questo il menu non si chiude cliccando altrove.
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, 0, hwnd, std::ptr::null()) as usize;
        DestroyMenu(m);
        match cmd {
            CMD_OPEN => open("dispositivi"),
            CMD_DOCTOR => open("diagnostica"),
            CMD_SETTINGS => open("impostazioni"),
            CMD_DISCONNECT_ALL => disconnect_all(),
            _ => {}
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_TRAY {
            match (lp & 0xffff) as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => open("dispositivi"),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(hwnd),
                _ => {}
            }
            return 0;
        }
        if msg == WM_HOTKEY && wp as i32 == HOTKEY_DISCONNECT_ALL {
            disconnect_all();
            return 0;
        }
        if Some(&msg) == TASKBAR_CREATED.get() {
            // Esplora risorse riavviato: l'icona va rimessa.
            if !add(hwnd) {
                SetTimer(hwnd, RETRY_TIMER, 2000, None);
            }
            return 0;
        }
        if msg == WM_TIMER && wp == HOTKEY_TIMER {
            update_hotkey(hwnd);
            return 0;
        }
        if msg == WM_TIMER && wp == RETRY_TIMER {
            if add(hwnd) {
                KillTimer(hwnd, RETRY_TIMER);
                tracing::info!("icona nell'area di notifica aggiunta");
            }
            return 0;
        }
        if msg == WM_DESTROY {
            Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            PostQuitMessage(0);
            return 0;
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    pub fn run(launcher: PathBuf) {
        let _ = LAUNCHER.set(launcher.clone());
        unsafe {
            let inst = GetModuleHandleW(std::ptr::null());
            let ico = w(&launcher.with_file_name("lanusb.ico").to_string_lossy());
            let mut icon = LoadImageW(std::ptr::null_mut(), ico.as_ptr(), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_LOADFROMFILE);
            if icon.is_null() {
                icon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) as _;
            }
            let _ = ICON.set(icon as isize);
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w("TaskbarCreated").as_ptr()));
            let class = w("LanUSBTray");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wc);
            let title = w("LanUSB");
            let hwnd = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
            if hwnd.is_null() {
                tracing::warn!("icona nell'area di notifica: finestra non creata");
                return;
            }
            if add(hwnd) {
                tracing::info!("icona nell'area di notifica aggiunta");
            } else {
                tracing::info!("area di notifica non ancora pronta: riprovo");
                SetTimer(hwnd, RETRY_TIMER, 2000, None);
            }
            // Combinazione scelta nelle Impostazioni: si ricontrolla ogni 3 s.
            update_hotkey(hwnd);
            SetTimer(hwnd, HOTKEY_TIMER, 3000, None);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}
