//! Icona di LanUSB nell'area di notifica (Windows): clic = apre la finestra
//! di LanUSB; tasto destro = menu (dispositivi con il loro stato, Apri,
//! Scollega tutto, Diagnostica, Impostazioni, Chiudi, Ferma il server). «Scollega tutto» anche con una combinazione di tasti, da
//! qualunque programma, se scelta nelle Impostazioni (di default nessuna).
//! Sugli altri sistemi non fa niente (Debian e macOS: collegamento
//! «LanUSB» nel menu delle applicazioni).

use std::path::PathBuf;

/// Righe del menu con i dispositivi del server: nome e come sta.
pub type Devices = std::sync::Arc<dyn Fn() -> Vec<(String, String)> + Send + Sync>;

/// I dispositivi condivisi e il loro stato, per il menu dell'icona.
pub fn lines(devices: &[lanusb_core::api::DeviceView], me: &str) -> Vec<(String, String)> {
    use lanusb_core::tr;
    let mut out: Vec<_> = devices
        .iter()
        .filter(|d| d.online && d.mode != lanusb_core::model::Mode::Disabled)
        .map(|d| {
            let place = d.state.queue.iter().position(|w| w.client.to_string().eq_ignore_ascii_case(me));
            let how = match (&d.state.holder, place) {
                (Some(h), _) if h.client.to_string().eq_ignore_ascii_case(me) => tr!("in uso qui", "in use here").to_string(),
                (Some(_), Some(n)) => tr!(format!("sei {}° in coda", n + 1), format!("you are #{} in the queue", n + 1)),
                (Some(h), None) => tr!(format!("in uso da {}", h.client), format!("in use by {}", h.client)),
                (None, _) if d.state.shared_busy => tr!("al lavoro", "working").to_string(),
                (None, _) => tr!("libero", "free").to_string(),
            };
            (d.name.clone(), how)
        })
        .collect();
    out.truncate(12);
    out
}

/// Avvia l'icona su un thread suo (resta finché il processo vive).
pub fn spawn(launcher: PathBuf, devices: Devices) {
    #[cfg(windows)]
    {
        std::thread::Builder::new().name("tray".into()).spawn(move || imp::run(launcher, devices)).ok();
    }
    #[cfg(not(windows))]
    let _ = (launcher, devices);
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
    const CMD_CLIP: usize = 90;
    const CMD_DISCONNECT_ALL: usize = 4;
    const CMD_CLOSE: usize = 5;
    const CMD_STOP_ALL: usize = 6;
    const HOTKEY_DISCONNECT_ALL: i32 = 1;

    static LAUNCHER: OnceLock<PathBuf> = OnceLock::new();
    static DEVICES: OnceLock<super::Devices> = OnceLock::new();
    /// Voci dei dispositivi nel menu: da qui in su.
    const CMD_DEVICE: usize = 100;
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

    /// Questo PC è un server con il servizio che parte da solo?
    fn runs_server() -> bool {
        let c = crate::config::InstallConfig::load();
        c.role.as_ref().is_some_and(|r| r.server()) && c.starts_server()
    }

    /// Chiude finestre e icona (e, con `server`, anche il servizio).
    fn close(hwnd: HWND, server: bool) {
        let hwnd = hwnd as isize;
        std::thread::spawn(move || {
            use lanusb_core::tr;
            if server {
                let text = tr!(
                    "Chiudere LanUSB e fermare il server?\n\nI client non potranno più usare i dispositivi di questo PC. Riparte aprendo LanUSB o alla prossima accensione.",
                    "Close LanUSB and stop the server?\n\nClients will no longer be able to use the devices of this PC. It starts again when you open LanUSB or at the next power on."
                );
                if crate::shortcuts_sync::ask("LanUSB", text, tr!("Chiudi e ferma", "Close and stop"), tr!("Annulla", "Cancel")) != Some(true) {
                    return;
                }
            }
            tracing::info!("chiusura chiesta dall'icona (server: {server})");
            // Prima il segno: l'attività pianificata rilancia l'agente ogni minuto.
            if let Err(e) = crate::closed::leave() {
                tracing::warn!("chiusura: {e}");
            }
            let stopped = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string()).and_then(|rt| {
                rt.block_on(async {
                    crate::favorites::disconnect_all().await;
                    crate::gui::close_running_instance().await;
                    if server { crate::closed::stop_server().await } else { Ok(()) }
                })
            });
            if let Err(e) = stopped {
                tracing::warn!("server non fermato: {e}");
                crate::popup::show("LanUSB", &tr!(format!("Il server non si è fermato: {e}"), format!("The server did not stop: {e}")), "OK", None);
            }
            // SAFETY: la finestra dell'icona è di questo processo.
            unsafe { Shell_NotifyIconW(NIM_DELETE, &data(hwnd as HWND)) };
            std::process::exit(0);
        });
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
        crate::language::refresh();
        let m = CreatePopupMenu();
        if m.is_null() {
            return;
        }
        let mut disconnect = lanusb_core::tr!("Scollega tutto", "Disconnect all").to_string();
        if let Some(h) = *HOTKEY.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            disconnect = format!("{disconnect}\t{}", h.label(lanusb_core::i18n::italian()));
        }
        // I dispositivi del server, chiesti ora (mezzo secondo al massimo).
        // Il tabulatore mette lo stato a destra.
        let list = DEVICES.get().map(|f| f()).unwrap_or_default();
        for (i, (name, how)) in list.iter().enumerate() {
            // «&» nei menu sottolinea la lettera dopo: si raddoppia.
            let t = w(&format!("{}\t{how}", name.replace('&', "&&")));
            AppendMenuW(m, MF_STRING, CMD_DEVICE + i, t.as_ptr());
        }
        if !list.is_empty() {
            AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        }
        let items = [
            (CMD_OPEN, lanusb_core::tr!("Apri LanUSB", "Open LanUSB").to_string()),
            (CMD_DISCONNECT_ALL, disconnect),
            (CMD_CLIP, lanusb_core::tr!("Appunti condivisi", "Shared clipboard").to_string()),
            (CMD_DOCTOR, lanusb_core::tr!("Diagnostica", "Diagnostics").to_string()),
            (CMD_SETTINGS, lanusb_core::tr!("Impostazioni", "Settings").to_string()),
        ];
        for (id, label) in items {
            let t = w(&label);
            // La spunta dice se gli appunti condivisi sono accesi.
            let tick = if id == CMD_CLIP && crate::clip::load().on { MF_CHECKED } else { 0 };
            AppendMenuW(m, MF_STRING | tick, id, t.as_ptr());
        }
        AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
        let server = runs_server();
        let t = w(if server { lanusb_core::tr!("Chiudi LanUSB (il server resta acceso)", "Close LanUSB (the server stays on)") } else { lanusb_core::tr!("Chiudi LanUSB", "Close LanUSB") });
        AppendMenuW(m, MF_STRING, CMD_CLOSE, t.as_ptr());
        if server {
            let t = w(lanusb_core::tr!("Chiudi LanUSB e ferma il server", "Close LanUSB and stop the server"));
            AppendMenuW(m, MF_STRING, CMD_STOP_ALL, t.as_ptr());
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
            c if c >= CMD_DEVICE => open("dispositivi"),
            CMD_DOCTOR => open("diagnostica"),
            CMD_SETTINGS => open("impostazioni"),
            CMD_DISCONNECT_ALL => disconnect_all(),
            CMD_CLOSE => close(hwnd, false),
            CMD_STOP_ALL => close(hwnd, true),
            CMD_CLIP => {
                let mut s = crate::clip::load();
                s.on = !s.on;
                if let Err(e) = crate::clip::save(&s) {
                    tracing::warn!("appunti condivisi: {e}");
                }
            }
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

    pub fn run(launcher: PathBuf, devices: super::Devices) {
        let _ = DEVICES.set(devices);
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

#[cfg(test)]
mod tests {
    use lanusb_core::api::DeviceView;

    fn view(name: &str, state: serde_json::Value) -> DeviceView {
        serde_json::from_value(serde_json::json!({ "key": name, "busid": "1-1", "name": name, "description": name, "kind": "printer", "kind_reason": "", "mode": "auto_share", "online": true,
            "attached_client": null, "printer_queue": null, "state": state, "vid": 1, "pid": 1, "serial": null, "services": [], "functions": [], "special": null, "usage": "standard", "image": null }))
        .unwrap()
    }

    #[test]
    fn menu_says_how_devices_are() {
        let free = serde_json::json!({ "mode": "auto_share", "holder": null, "queue": [], "shared_busy": false, "shared_paused": false });
        let mut held = free.clone();
        held["holder"] = serde_json::json!({ "client": "RITOCCO", "held_for": 5, "busy": null, "idle_for": 0, "handoff": null });
        let l = super::lines(&[view("A", free), view("B", held.clone())], "RECEPTION");
        assert_eq!(l[0].0, "A");
        assert!(l[1].1.contains("RITOCCO"), "{l:?}");
        assert!(!super::lines(&[view("B", held)], "ritocco")[0].1.contains("RITOCCO"));
    }
}
