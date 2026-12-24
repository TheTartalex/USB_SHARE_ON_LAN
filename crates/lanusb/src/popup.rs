//! **Finestre di richiesta** dell'agente («nuovo telefono», «aggiornamento
//! disponibile»): su Windows le disegna LanUSB, con i suoi colori e il tema
//! chiaro o scuro del PC. Prima passavano da PowerShell, che apriva anche una
//! finestra nera di terminale.

/// Un pezzo del testo, in ordine.
#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    /// La prima frase, grande.
    Head(String),
    /// «Indirizzo: 192.0.2.7».
    Row(String, String),
    /// Il codice da confrontare, in evidenza.
    Code(String, String),
    Text(String),
    /// Tra parentesi: più piccolo.
    Small(String),
}

/// Divide il testo di una richiesta: paragrafi separati da una riga vuota.
pub fn parts(text: &str) -> Vec<Part> {
    let mut out = Vec::new();
    for (i, p) in text.replace("\\n", "\n").split("\n\n").map(str::trim).filter(|p| !p.is_empty()).enumerate() {
        if i == 0 {
            out.push(Part::Head(p.replace('\n', " ")));
            continue;
        }
        for l in p.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let row = l.split_once(": ").filter(|(k, v)| k.chars().count() <= 24 && !k.contains(['.', '?', '(']) && !v.trim().is_empty());
            match row {
                Some((k, v)) if v.trim().chars().all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-')) && v.trim().len() >= 4 => out.push(Part::Code(k.into(), v.trim().into())),
                Some((k, v)) => out.push(Part::Row(k.into(), v.trim().into())),
                None if l.starts_with('(') && l.ends_with(')') => out.push(Part::Small(l[1..l.len() - 1].into())),
                None => out.push(Part::Text(l.into())),
            }
        }
    }
    out
}

/// Mostra la richiesta e aspetta. `no: None`: un solo pulsante.
/// `None`: chiusa senza rispondere, o finestra non disponibile.
#[cfg(windows)]
pub fn show(title: &str, text: &str, yes: &str, no: Option<&str>) -> Option<bool> {
    win::show(title, text, yes, no)
}

#[cfg(windows)]
mod win {
    use super::{parts, Part};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const YES: usize = 1; // IDOK
    const NO: usize = 7; // IDNO
    const WIDTH: i32 = 430;
    const PAD: i32 = 24;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    const fn rgb(c: u32) -> COLORREF {
        (c >> 16 & 0xFF) | (c & 0xFF00) | ((c & 0xFF) << 16)
    }

    struct Theme {
        panel: u32,
        line: u32,
        text: u32,
        muted: u32,
        soft: u32,
        accent: u32,
        on_accent: u32,
        code: u32,
    }

    fn theme() -> Theme {
        let (key, name) = (w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), w("AppsUseLightTheme"));
        let (mut v, mut n) = (1u32, 4u32);
        // SAFETY: legge un DWORD in una variabile di 4 byte.
        unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), std::ptr::from_mut(&mut v).cast(), &mut n) };
        if v == 0 {
            Theme { panel: 0x2B2B2B, line: 0x454545, text: 0xF2F2F2, muted: 0xB5B5B5, soft: 0x203445, accent: 0x4CC2FF, on_accent: 0x0A0A0A, code: 0x7FD3FF }
        } else {
            Theme { panel: 0xFFFFFF, line: 0xDADADA, text: 0x1B1B1B, muted: 0x5C5C5C, soft: 0xEAF2FB, accent: 0x005FB8, on_accent: 0xFFFFFF, code: 0x005FB8 }
        }
    }

    /// Un pezzo già misurato.
    struct Placed {
        text: Vec<u16>,
        rect: RECT,
        font: HFONT,
        color: u32,
        flags: u32,
        /// Riquadro colorato dietro (codice).
        back: Option<RECT>,
    }

    struct Box_ {
        theme: Theme,
        items: Vec<Placed>,
        fonts: [HFONT; 5],
        icon: HICON,
        dpi: i32,
        answer: Option<bool>,
        yes: Vec<u16>,
        no: Vec<u16>,
    }

    impl Box_ {
        fn px(&self, v: i32) -> i32 {
            v * self.dpi / 96
        }
    }

    /// Rettangolo con gli angoli tondi e il bordo sfumato, senza GDI+.
    unsafe fn round(dc: HDC, r: RECT, radius: i32, fill: u32, border: u32, behind: u32) {
        let (bw, bh) = (r.right - r.left, r.bottom - r.top);
        if bw <= 0 || bh <= 0 {
            return;
        }
        let mut px = vec![0u32; (bw * bh) as usize];
        let (fw, fh, rad) = (bw as f32 / 2.0, bh as f32 / 2.0, radius as f32);
        let mix = |a: u32, b: u32, t: f32| [16u32, 8, 0].iter().fold(0, |acc, s| acc | (((a >> s & 0xFF) as f32 * (1.0 - t) + (b >> s & 0xFF) as f32 * t).round() as u32) << s);
        for y in 0..bh {
            for x in 0..bw {
                let dx = ((x as f32 + 0.5 - fw).abs() - (fw - rad)).max(0.0);
                let dy = ((y as f32 + 0.5 - fh).abs() - (fh - rad)).max(0.0);
                let edge = (x.min(bw - 1 - x).min(y).min(bh - 1 - y)) as f32 + 0.5;
                // Distanza dal bordo: positiva dentro.
                let d = if dx > 0.0 && dy > 0.0 { rad - (dx * dx + dy * dy).sqrt() } else { edge };
                let c = mix(border, fill, (d - 0.5).clamp(0.0, 1.0));
                px[(y * bw + x) as usize] = mix(behind, c, (d + 0.5).clamp(0.0, 1.0));
            }
        }
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: bw, biHeight: -bh, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        SetDIBitsToDevice(dc, r.left, r.top, bw as u32, bh as u32, 0, 0, 0, bh as u32, px.as_ptr().cast(), &bi, DIB_RGB_COLORS);
    }

    unsafe fn write(dc: HDC, s: &[u16], mut r: RECT, font: HFONT, color: u32, flags: u32) {
        let was = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, rgb(color));
        DrawTextW(dc, s.as_ptr(), s.len() as i32 - 1, &mut r, flags | DT_NOPREFIX);
        SelectObject(dc, was);
    }

    /// Dispone i pezzi e torna l'altezza occupata.
    unsafe fn layout(b: &mut Box_, title: &str, text: &str) -> i32 {
        let dc = GetDC(null_mut());
        let (p, width) = (b.px(PAD), b.px(WIDTH));
        let [head, body, bold, small, big] = b.fonts;
        let measure = |s: &[u16], font: HFONT, wide: i32| -> i32 {
            let was = SelectObject(dc, font);
            let mut r = RECT { left: 0, top: 0, right: wide, bottom: 0 };
            DrawTextW(dc, s.as_ptr(), s.len() as i32 - 1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
            SelectObject(dc, was);
            r.bottom
        };
        let (text_c, muted, code) = (b.theme.text, b.theme.muted, b.theme.code);
        let icon = b.px(32);
        let mut y = p;
        b.items.push(Placed { text: w(title), rect: RECT { left: p + icon + b.px(12), top: y, right: width - p, bottom: y + icon }, font: body, color: muted, flags: DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS, back: None });
        y += icon + b.px(16);
        // Le etichette in colonna, larghe quanto la più lunga.
        let all = parts(text);
        let mut col = 0;
        for a in &all {
            if let Part::Row(k, _) = a {
                let t = w(k);
                let was = SelectObject(dc, body);
                let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
                DrawTextW(dc, t.as_ptr(), t.len() as i32 - 1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
                SelectObject(dc, was);
                col = col.max(r.right);
            }
        }
        for a in all {
            let one = |s: &str, font, color, y: i32| -> (Placed, i32) {
                let t = w(s);
                let h = measure(&t, font, width - 2 * p);
                (Placed { text: t, rect: RECT { left: p, top: y, right: width - p, bottom: y + h }, font, color, flags: DT_WORDBREAK, back: None }, y + h)
            };
            match a {
                Part::Head(s) => {
                    let (i, to) = one(&s, head, text_c, y);
                    b.items.push(i);
                    y = to + b.px(14);
                }
                Part::Text(s) => {
                    let (i, to) = one(&s, body, text_c, y);
                    b.items.push(i);
                    y = to + b.px(8);
                }
                Part::Small(s) => {
                    let (i, to) = one(&s, small, muted, y);
                    b.items.push(i);
                    y = to + b.px(8);
                }
                Part::Row(k, v) => {
                    let (l, t) = (p + col + b.px(14), w(&v));
                    let h = measure(&t, bold, width - p - l);
                    b.items.push(Placed { text: w(&k), rect: RECT { left: p, top: y, right: l, bottom: y + h }, font: body, color: muted, flags: DT_SINGLELINE, back: None });
                    b.items.push(Placed { text: t, rect: RECT { left: l, top: y, right: width - p, bottom: y + h }, font: bold, color: text_c, flags: DT_WORDBREAK, back: None });
                    y += h + b.px(6);
                }
                Part::Code(k, v) => {
                    y += b.px(6);
                    let r = RECT { left: p, top: y, right: width - p, bottom: y + b.px(58) };
                    b.items.push(Placed { text: w(&k), rect: RECT { left: r.left + b.px(16), ..r }, font: body, color: muted, flags: DT_SINGLELINE | DT_VCENTER, back: Some(r) });
                    b.items.push(Placed { text: w(&v), rect: RECT { right: r.right - b.px(16), ..r }, font: big, color: code, flags: DT_SINGLELINE | DT_VCENTER | DT_RIGHT, back: None });
                    y = r.bottom + b.px(14);
                }
            }
        }
        ReleaseDC(null_mut(), dc);
        y
    }

    unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: il puntatore lo mette `show` e vive quanto la finestra.
        let b = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut Box_;
        if b.is_null() {
            return DefWindowProcW(h, msg, wp, lp);
        }
        match msg {
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                let b = &*b;
                let mut ps: PAINTSTRUCT = std::mem::zeroed();
                let dc = BeginPaint(h, &mut ps);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(h, &mut r);
                let brush = CreateSolidBrush(rgb(b.theme.panel));
                FillRect(dc, &r, brush);
                DeleteObject(brush);
                let line = CreateSolidBrush(rgb(b.theme.line));
                FrameRect(dc, &r, line);
                DeleteObject(line);
                let (p, i) = (b.px(PAD), b.px(32));
                if b.icon.is_null() {
                    round(dc, RECT { left: p, top: p, right: p + i, bottom: p + i }, b.px(7), 0x005FB8, 0x005FB8, b.theme.panel);
                } else {
                    DrawIconEx(dc, p, p, b.icon, i, i, 0, null_mut(), DI_NORMAL);
                }
                for t in &b.items {
                    if let Some(k) = t.back {
                        round(dc, k, b.px(10), b.theme.soft, b.theme.soft, b.theme.panel);
                    }
                    write(dc, &t.text, t.rect, t.font, t.color, t.flags);
                }
                EndPaint(h, &ps);
                0
            }
            WM_DRAWITEM => {
                let (b, d) = (&*b, &*(lp as *const DRAWITEMSTRUCT));
                let main = d.CtlID as usize == YES;
                let t = &b.theme;
                let press = d.itemState & ODS_SELECTED != 0;
                let (fill, edge, ink) = if main { (t.accent, t.accent, t.on_accent) } else { (t.panel, t.line, t.text) };
                let fill = if press { [16u32, 8, 0].iter().fold(0, |a, s| a | ((fill >> s & 0xFF) * 88 / 100) << s) } else { fill };
                round(d.hDC, d.rcItem, b.px(7), fill, edge, t.panel);
                write(d.hDC, if main { &b.yes } else { &b.no }, d.rcItem, b.fonts[2], ink, DT_SINGLELINE | DT_CENTER | DT_VCENTER);
                if d.itemState & ODS_FOCUS != 0 && SendMessageW(h, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0 {
                    let g = b.px(4);
                    DrawFocusRect(d.hDC, &RECT { left: d.rcItem.left + g, top: d.rcItem.top + g, right: d.rcItem.right - g, bottom: d.rcItem.bottom - g });
                }
                1
            }
            // La finestra si sposta prendendola ovunque.
            WM_NCHITTEST => match DefWindowProcW(h, msg, wp, lp) {
                x if x == HTCLIENT as isize => HTCAPTION as isize,
                x => x,
            },
            WM_COMMAND => {
                match wp & 0xFFFF {
                    YES => (*b).answer = Some(true),
                    NO => (*b).answer = Some(false),
                    // Esc: nessuna risposta, si richiede più tardi.
                    2 => {}
                    _ => return 0,
                }
                DestroyWindow(h);
                0
            }
            WM_CLOSE => {
                DestroyWindow(h);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(h, msg, wp, lp),
        }
    }

    pub fn show(title: &str, text: &str, yes: &str, no: Option<&str>) -> Option<bool> {
        // SAFETY: finestra, caratteri e icona nascono e finiscono qui, nello
        // stesso thread che ne gestisce i messaggi.
        unsafe {
            let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let r = run(title, text, yes, no);
            if !old.is_null() {
                SetThreadDpiAwarenessContext(old);
            }
            r
        }
    }

    unsafe fn run(title: &str, text: &str, yes: &str, no: Option<&str>) -> Option<bool> {
        let dpi = (GetDpiForSystem() as i32).clamp(96, 480);
        let face = w("Segoe UI");
        let font = |pt: i32, weight: u32| CreateFontW(-(pt * dpi / 96), 0, 0, 0, weight as i32, 0, 0, 0, u32::from(DEFAULT_CHARSET), u32::from(OUT_DEFAULT_PRECIS), u32::from(CLIP_DEFAULT_PRECIS), u32::from(CLEARTYPE_QUALITY), 0, face.as_ptr());
        let icon = std::env::current_exe().ok().map(|e| e.with_file_name("lanusb.ico")).filter(|p| p.exists()).map_or(null_mut(), |p| LoadImageW(null_mut(), w(&p.to_string_lossy()).as_ptr(), IMAGE_ICON, 32 * dpi / 96, 32 * dpi / 96, LR_LOADFROMFILE));
        let mut b = Box::new(Box_ {
            theme: theme(),
            items: Vec::new(),
            fonts: [font(18, FW_SEMIBOLD), font(14, FW_NORMAL), font(14, FW_SEMIBOLD), font(12, FW_NORMAL), font(28, FW_BOLD)],
            icon,
            dpi,
            answer: None,
            yes: w(yes),
            no: w(no.unwrap_or_default()),
        });
        let y = layout(&mut b, title, text) + b.px(12);
        let (width, btn, pad) = (b.px(WIDTH), b.px(36), b.px(PAD));
        let height = y + btn + pad;
        let (inst, class) = (GetModuleHandleW(null()), w("LanUSBRichiesta"));
        // Già registrata alla seconda richiesta: va bene lo stesso.
        RegisterClassW(&WNDCLASSW { style: CS_DROPSHADOW, lpfnWndProc: Some(proc), hInstance: inst, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), hIcon: icon, ..std::mem::zeroed() });
        let mut area: RECT = std::mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, std::ptr::from_mut(&mut area).cast(), 0);
        let m = b.px(16);
        let name = w(&format!("{title}. {}", text.replace("\\n", " ").replace('\n', " ")));
        // In basso a destra, sopra a tutto, senza rubare la tastiera a chi scrive.
        let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class.as_ptr(), name.as_ptr(), WS_POPUP | WS_CLIPCHILDREN, area.right - width - m, (area.bottom - height - m).max(area.top), width, height, null_mut(), null_mut(), inst, null());
        let mut answer = None;
        if !h.is_null() {
            let round_ = DWMWCP_ROUND;
            DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE as u32, std::ptr::from_ref(&round_).cast(), 4);
            let line = rgb(b.theme.line);
            DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as u32, std::ptr::from_ref(&line).cast(), 4);
            let wide = b.px(116);
            let mut x = width - pad - wide;
            let mut make = |id: usize, label: &[u16]| {
                CreateWindowExW(0, w("BUTTON").as_ptr(), label.as_ptr(), WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32, x, y, wide, btn, h, id as HMENU, inst, null());
                x -= wide + b.px(10);
            };
            // Nell'ordine del tasto Tab: prima «sì», disegnato a destra.
            make(YES, &b.yes);
            if no.is_some() {
                make(NO, &b.no);
            }
            SetWindowLongPtrW(h, GWLP_USERDATA, std::ptr::from_mut(&mut *b) as isize);
            ShowWindow(h, SW_SHOWNOACTIVATE);
            UpdateWindow(h);
            windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if IsDialogMessageW(h, &msg) == 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            answer = b.answer;
        }
        for f in b.fonts {
            DeleteObject(f);
        }
        if !b.icon.is_null() {
            DestroyIcon(b.icon);
        }
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_split_into_parts() {
        let p = parts("Il telefono «Prova» chiede di usare la pagina.\n\nModello: Android 14\nIndirizzo: 192.0.2.7\nCodice: 2307\n\nAccettarlo? Il codice deve essere lo stesso.\n(Per un ospite: usa la pagina Client.)");
        assert_eq!(p[0], Part::Head("Il telefono «Prova» chiede di usare la pagina.".into()));
        assert_eq!(p[1], Part::Row("Modello".into(), "Android 14".into()));
        assert_eq!(p[2], Part::Row("Indirizzo".into(), "192.0.2.7".into()));
        assert_eq!(p[3], Part::Code("Codice".into(), "2307".into()));
        assert_eq!(p[4], Part::Text("Accettarlo? Il codice deve essere lo stesso.".into()));
        assert_eq!(p[5], Part::Small("Per un ospite: usa la pagina Client.".into()));
        assert_eq!(parts("Fatto"), [Part::Head("Fatto".into())]);
        assert!(parts("").is_empty());
    }
}
