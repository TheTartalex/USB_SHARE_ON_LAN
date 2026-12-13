//! **Consumabili e stato delle stampanti** (dalla 0.3.9): inchiostro,
//! toner, nastro e carta come li riporta la coda di stampa del server.
//!
//! Debian e macOS: si chiede a CUPS (`localhost:631`) l'operazione IPP
//! Get-Printer-Attributes della coda; i driver e i backend scrivono lì i
//! livelli (`marker-*`) e lo stato (`printer-state-reasons`). Le stampanti
//! fotografiche DNP e Citizen, le Epson con il driver ESC/P-R e molte laser
//! li riportano così. Il protocollo IPP è uno standard aperto (RFC 8011): la
//! codifica qui sotto è nostra.
//!
//! Windows non espone i livelli in modo uniforme: si legge lo stato della coda
//! (carta o nastro finiti, inceppamento, sportello aperto, spenta) e, per le
//! stampanti di rete su porta TCP/IP, si chiedono i livelli in IPP alla
//! stampante stessa. Le stampanti USB su Windows (es. DNP con il suo driver)
//! non riportano i livelli: lì si vede solo lo stato.

use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;

/// Un consumabile della stampante.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Supply {
    pub name: String,
    /// Livello 0–100; None se la stampante non lo sa (valori IPP negativi).
    pub level: Option<u8>,
    /// Colore in esadecimale (`#00FFFF`), se noto.
    pub color: Option<String>,
    /// Tipo IPP: ink-cartridge, toner, ribbon-wax, media...
    pub kind: Option<String>,
    /// Sotto la soglia di «quasi finito» indicata dalla stampante.
    pub low: bool,
}

/// Stato della stampante con i consumabili.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PrinterStatus {
    /// idle, processing, stopped.
    pub state: Option<String>,
    /// Motivi diversi da «none»: media-empty, marker-supply-low, offline...
    pub reasons: Vec<String>,
    pub message: Option<String>,
    pub supplies: Vec<Supply>,
}

// Etichette dei valori IPP (RFC 8010).
const TAG_OPERATION: u8 = 0x01;
const TAG_END: u8 = 0x03;
const TAG_INTEGER: u8 = 0x21;
const TAG_ENUM: u8 = 0x23;
const TAG_URI: u8 = 0x45;
const TAG_CHARSET: u8 = 0x47;
const TAG_LANGUAGE: u8 = 0x48;
const TAG_KEYWORD: u8 = 0x44;

const WANTED: &[&str] = &["printer-state", "printer-state-reasons", "printer-state-message", "marker-names", "marker-levels", "marker-colors", "marker-types", "marker-low-levels"];

fn attr(out: &mut Vec<u8>, tag: u8, name: &str, value: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&(name.len() as u16).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(value);
}

/// Richiesta Get-Printer-Attributes per la coda `uri`.
pub fn get_printer_attributes(uri: &str) -> Vec<u8> {
    ipp_request(uri, WANTED)
}

/// Get-Printer-Attributes con gli attributi `wanted`.
pub(crate) fn ipp_request(uri: &str, wanted: &[&str]) -> Vec<u8> {
    let mut v = vec![2, 0, 0x00, 0x0B, 0, 0, 0, 1, TAG_OPERATION];
    attr(&mut v, TAG_CHARSET, "attributes-charset", b"utf-8");
    attr(&mut v, TAG_LANGUAGE, "attributes-natural-language", b"en");
    attr(&mut v, TAG_URI, "printer-uri", uri.as_bytes());
    for (i, w) in wanted.iter().enumerate() {
        // I valori in più dello stesso attributo hanno il nome vuoto.
        attr(&mut v, TAG_KEYWORD, if i == 0 { "requested-attributes" } else { "" }, w.as_bytes());
    }
    v.push(TAG_END);
    v
}

/// Un valore IPP: testo o numero.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Int(i32),
    Text(String),
}

/// Attributi di una risposta IPP (nome → valori), oltre al codice di stato.
pub(crate) fn parse(b: &[u8]) -> Option<(u16, HashMap<String, Vec<Val>>)> {
    if b.len() < 8 {
        return None;
    }
    let status = u16::from_be_bytes([b[2], b[3]]);
    let mut i = 8;
    let mut out: HashMap<String, Vec<Val>> = HashMap::new();
    let mut name = String::new();
    while i < b.len() {
        let tag = b[i];
        i += 1;
        if tag == TAG_END {
            break;
        }
        // Inizio di un gruppo di attributi.
        if tag < 0x10 {
            continue;
        }
        let nl = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        i += 2;
        let n = std::str::from_utf8(b.get(i..i + nl)?).ok()?;
        i += nl;
        let vl = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        i += 2;
        let raw = b.get(i..i + vl)?;
        i += vl;
        if !n.is_empty() {
            name = n.to_string();
        }
        let v = match tag {
            TAG_INTEGER | TAG_ENUM if vl == 4 => Val::Int(i32::from_be_bytes(raw.try_into().ok()?)),
            _ => Val::Text(String::from_utf8_lossy(raw).into_owned()),
        };
        out.entry(name.clone()).or_default().push(v);
    }
    Some((status, out))
}

/// Stato e consumabili da una risposta IPP.
pub fn status_from(b: &[u8]) -> Option<PrinterStatus> {
    let (code, a) = parse(b)?;
    // 0x0000–0x00FF: riuscita (anche con attributi ignorati).
    if code > 0x00FF {
        return None;
    }
    let texts = |k: &str| -> Vec<String> { a.get(k).map(|v| v.iter().filter_map(|x| if let Val::Text(t) = x { Some(t.clone()) } else { None }).collect()).unwrap_or_default() };
    let ints = |k: &str| -> Vec<i32> { a.get(k).map(|v| v.iter().filter_map(|x| if let Val::Int(n) = x { Some(*n) } else { None }).collect()).unwrap_or_default() };
    let state = ints("printer-state").first().map(|s| match s {
        3 => "idle".to_string(),
        4 => "processing".into(),
        5 => "stopped".into(),
        n => n.to_string(),
    });
    let reasons: Vec<String> = texts("printer-state-reasons").into_iter().filter(|r| r != "none").collect();
    let message = texts("printer-state-message").into_iter().find(|m| !m.trim().is_empty());
    let (names, levels, colors, kinds, lows) = (texts("marker-names"), ints("marker-levels"), texts("marker-colors"), texts("marker-types"), ints("marker-low-levels"));
    let supplies = names
        .iter()
        .enumerate()
        .map(|(n, name)| {
            let level = levels.get(n).copied().filter(|l| (0..=100).contains(l)).map(|l| l as u8);
            let low = match (level, lows.get(n)) {
                (Some(l), Some(&t)) if t > 0 => i32::from(l) <= t,
                (Some(l), _) => l <= 10,
                _ => false,
            };
            Supply {
                name: name.clone(),
                level,
                // Un colore solo (i nastri a più colori hanno «#00FFFF#FF00FF...»).
                color: colors.get(n).filter(|c| c.starts_with('#') && c.len() >= 7).map(|c| c[..7].to_uppercase()),
                kind: kinds.get(n).cloned(),
                low,
            }
        })
        .collect();
    Some(PrinterStatus { state, reasons, message, supplies })
}

/// Avvisi che meritano una notifica: motivo di base (senza «-report»,
/// «-warning», «-error») e testo. I «-report» sono solo informativi.
pub fn alerts(st: &PrinterStatus) -> std::collections::BTreeMap<String, String> {
    st.reasons
        .iter()
        .filter(|r| !r.ends_with("-report"))
        .filter_map(|r| {
            let base = r.trim_end_matches("-warning").trim_end_matches("-error");
            alert_text(base).map(|t| (base.to_string(), t))
        })
        .collect()
}

fn alert_text(base: &str) -> Option<String> {
    let t = match base {
        "media-empty" | "media-needed" => lanusb_core::tr!("carta o supporto finito", "out of paper or media"),
        "media-jam" => lanusb_core::tr!("carta inceppata", "paper jam"),
        "marker-supply-empty" | "toner-empty" => lanusb_core::tr!("consumabile finito (inchiostro, nastro o toner)", "supply empty (ink, ribbon or toner)"),
        "marker-supply-low" | "toner-low" => lanusb_core::tr!("consumabile quasi finito", "supply running low"),
        "cover-open" | "door-open" => lanusb_core::tr!("coperchio o sportello aperto", "cover or door open"),
        "offline" => lanusb_core::tr!("stampante spenta o non raggiungibile", "printer off or unreachable"),
        _ => return None,
    };
    Some(t.to_string())
}

/// Stato della coda `queue` sul CUPS locale (None se CUPS non risponde o la
/// coda non c'è).
pub async fn cups_status(queue: &str) -> Option<PrinterStatus> {
    if cfg!(windows) || queue.trim().is_empty() {
        return None;
    }
    let q: String = queue.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@')).collect();
    let body = get_printer_attributes(&format!("ipp://localhost/printers/{q}"));
    let http = reqwest::Client::builder().timeout(Duration::from_secs(3)).no_proxy().build().ok()?;
    let r = http.post(format!("http://127.0.0.1:631/printers/{q}")).header("content-type", "application/ipp").body(body).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    status_from(&r.bytes().await.ok()?)
}

/// Stato e consumabili della coda `queue` del server: CUPS su Debian e macOS,
/// coda di Windows (più IPP verso la stampante di rete) su Windows.
pub async fn printer_status(queue: &str) -> Option<PrinterStatus> {
    if !cfg!(windows) {
        return cups_status(queue).await;
    }
    let q = queue.to_string();
    let w = tokio::task::spawn_blocking(move || lanusb_core::spooler::windows_queue_state(&q)).await.ok()??;
    let mut st = PrinterStatus { state: w.state, reasons: w.reasons, ..Default::default() };
    // Stampanti USB: i livelli dal driver (comunicazione bidirezionale di Windows).
    #[cfg(windows)]
    {
        let q = queue.to_string();
        let job = tokio::task::spawn_blocking(move || bidi::consumables(&q));
        if let Ok(Ok(Some(values))) = tokio::time::timeout(Duration::from_secs(8), job).await {
            st.supplies = supplies_from_bidi(&values);
        }
    }
    if let Some(host) = w.network_host {
        if let Some(net) = ipp_status(&host).await {
            if !net.supplies.is_empty() {
                st.supplies = net.supplies;
            }
            for r in net.reasons {
                if !st.reasons.contains(&r) {
                    st.reasons.push(r);
                }
            }
            st.message = net.message;
        }
    }
    Some(st)
}

/// Un valore della comunicazione bidirezionale di Windows (Bidi).
#[derive(Debug, Clone, PartialEq)]
pub enum BidiVal {
    Int(i32),
    Float(f32),
    Bool(bool),
    Text(String),
}

/// Consumabili dallo schema Bidi standard di Windows:
/// `\Printer.Consumables.<Nome>:Level|Color|Type|MaxLevel|DisplayName`.
/// Livello in percentuale; con `MaxLevel` (o un valore oltre 100, come le
/// stampe rimaste sul nastro di una fotografica) si mostra anche il numero.
pub fn supplies_from_bidi(values: &[(String, BidiVal)]) -> Vec<Supply> {
    let mut order: Vec<String> = Vec::new();
    let mut props: HashMap<String, HashMap<String, BidiVal>> = HashMap::new();
    for (schema, v) in values {
        let Some(rest) = schema.strip_prefix(r"\Printer.Consumables.") else { continue };
        let Some((name, prop)) = rest.rsplit_once(':') else { continue };
        if !order.iter().any(|n| n == name) {
            order.push(name.to_string());
        }
        props.entry(name.to_string()).or_default().insert(prop.to_ascii_lowercase(), v.clone());
    }
    let num = |v: Option<&BidiVal>| match v {
        Some(BidiVal::Int(n)) => Some(f64::from(*n)),
        Some(BidiVal::Float(f)) => Some(f64::from(*f)),
        Some(BidiVal::Text(t)) => t.trim().trim_end_matches('%').trim().parse().ok(),
        _ => None,
    };
    let text = |v: Option<&BidiVal>| match v {
        Some(BidiVal::Text(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        _ => None,
    };
    order
        .into_iter()
        .filter_map(|id| {
            let p = props.get(&id)?;
            let raw = num(p.get("level"));
            let max = num(p.get("maxlevel")).or(num(p.get("maxcapacity"))).filter(|m| *m > 0.0);
            if raw.is_none() && !p.contains_key("type") && !p.contains_key("color") {
                return None;
            }
            let (level, count) = match (raw, max) {
                (Some(r), Some(m)) if r >= 0.0 => (Some((r / m * 100.0).round().clamp(0.0, 100.0) as u8), Some(r as i64)),
                (Some(r), None) if (0.0..=100.0).contains(&r) => (Some(r.round() as u8), None),
                (Some(r), None) if r > 100.0 => (None, Some(r as i64)),
                _ => (None, None),
            };
            let mut name = text(p.get("displayname")).unwrap_or_else(|| id.clone());
            if let Some(c) = count {
                name = lanusb_core::tr!(format!("{name} · {c} rimaste"), format!("{name} · {c} left"));
            }
            let kind = text(p.get("type")).map(|t| t.to_ascii_lowercase());
            let color = text(p.get("color")).and_then(|c| color_hex(&c)).or_else(|| color_hex(&id));
            Some(Supply { name, level, color, kind, low: level.is_some_and(|l| l <= 10) })
        })
        .collect()
}

/// Colore da un nome («Cyan», «PhotoBlack», «#00FFFF»).
fn color_hex(c: &str) -> Option<String> {
    let c = c.trim();
    if c.starts_with('#') && c.len() >= 7 {
        return Some(c[..7].to_uppercase());
    }
    let l = c.to_ascii_lowercase();
    let hex = if l.contains("lightcyan") || l.contains("light cyan") {
        "#7FFFFF"
    } else if l.contains("lightmagenta") || l.contains("light magenta") {
        "#FF7FFF"
    } else if l.contains("cyan") {
        "#00FFFF"
    } else if l.contains("magenta") {
        "#FF00FF"
    } else if l.contains("yellow") {
        "#FFFF00"
    } else if l.contains("black") {
        "#000000"
    } else if l.contains("gray") || l.contains("grey") {
        "#808080"
    } else if l.contains("red") {
        "#FF0000"
    } else if l.contains("blue") {
        "#0000FF"
    } else {
        return None;
    };
    Some(hex.into())
}

/// Comunicazione bidirezionale di Windows (IBidiSpl): i driver delle
/// stampanti USB riportano qui i livelli dei consumabili.
#[cfg(windows)]
mod bidi {
    use super::BidiVal;
    use core::ffi::c_void;
    use windows_sys::core::{GUID, HRESULT, PCWSTR, PWSTR};
    use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};

    const CLSID_BIDI_SPL: GUID = GUID::from_u128(0x2a614240_a4c5_4c33_bd87_1bc709331639);
    const IID_IBIDI_SPL: GUID = GUID::from_u128(0xd580dc0e_de39_4649_baa8_bf0b85a03a97);
    const CLSID_BIDI_REQUEST: GUID = GUID::from_u128(0xb9162a23_45f9_47cc_80f5_fe0fe9b9e1a2);
    const IID_IBIDI_REQUEST: GUID = GUID::from_u128(0x8f348bd7_4b47_4755_8a9d_0f422df3dc89);
    const BIDI_ACCESS_USER: u32 = 0x2;
    const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106_u32 as HRESULT;

    type Release = unsafe extern "system" fn(*mut c_void) -> u32;

    #[repr(C)]
    struct SplVtbl {
        _query: usize,
        _add_ref: usize,
        _release: usize,
        bind_device: unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HRESULT,
        unbind_device: unsafe extern "system" fn(*mut c_void) -> HRESULT,
        send_recv: unsafe extern "system" fn(*mut c_void, PCWSTR, *mut c_void) -> HRESULT,
        _multi_send_recv: usize,
    }

    #[repr(C)]
    struct ReqVtbl {
        _query: usize,
        _add_ref: usize,
        _release: usize,
        set_schema: unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT,
        _set_input_data: usize,
        get_result: unsafe extern "system" fn(*mut c_void, *mut HRESULT) -> HRESULT,
        get_output_data: unsafe extern "system" fn(*mut c_void, u32, *mut PWSTR, *mut u32, *mut *mut u8, *mut u32) -> HRESULT,
        get_enum_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> HRESULT,
    }

    fn wz(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Oggetto COM rilasciato quando esce di scena.
    struct Com<V>(*mut *const V);
    impl<V> Com<V> {
        fn vt(&self) -> &V {
            // SAFETY: oggetto COM valido: il primo campo punta alla tabella.
            unsafe { &**self.0 }
        }
    }
    impl<V> Drop for Com<V> {
        fn drop(&mut self) {
            // SAFETY: ogni tabella COM inizia con QueryInterface, AddRef, Release.
            unsafe {
                let release = *(*self.0 as *const usize).add(2);
                let release: Release = std::mem::transmute(release);
                release(self.0.cast());
            }
        }
    }

    fn create<V>(clsid: &GUID, iid: &GUID) -> Option<Com<V>> {
        let mut p: *mut c_void = std::ptr::null_mut();
        // SAFETY: GUID validi, p riceve l'interfaccia richiesta.
        let hr = unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_INPROC_SERVER, iid, &mut p) };
        (hr >= 0 && !p.is_null()).then(|| Com(p.cast()))
    }

    fn wide(p: *const u16) -> String {
        if p.is_null() {
            return String::new();
        }
        let mut n = 0;
        // SAFETY: stringa terminata da zero scritta dallo spooler.
        while unsafe { *p.add(n) } != 0 {
            n += 1;
        }
        String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, n) })
    }

    /// Valori `\Printer.Consumables…` della coda (None se il driver non li dà).
    pub fn consumables(queue: &str) -> Option<Vec<(String, BidiVal)>> {
        // SAFETY: inizializzazione COM del thread (pool di tokio, si chiude sotto).
        let init = unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) };
        if init < 0 && init != RPC_E_CHANGED_MODE {
            return None;
        }
        let out = read(queue);
        if init >= 0 {
            unsafe { CoUninitialize() };
        }
        out
    }

    fn read(queue: &str) -> Option<Vec<(String, BidiVal)>> {
        let spl: Com<SplVtbl> = create(&CLSID_BIDI_SPL, &IID_IBIDI_SPL)?;
        let req: Com<ReqVtbl> = create(&CLSID_BIDI_REQUEST, &IID_IBIDI_REQUEST)?;
        let name = wz(queue);
        // SAFETY: chiamate sulle tabelle delle interfacce appena create.
        unsafe {
            if (spl.vt().bind_device)(spl.0.cast(), name.as_ptr(), BIDI_ACCESS_USER) < 0 {
                tracing::debug!("Bidi: coda {queue} non collegabile");
                return None;
            }
            let schema = wz(r"\Printer.Consumables");
            let action = wz("GetAll");
            let ok = (req.vt().set_schema)(req.0.cast(), schema.as_ptr()) >= 0 && (spl.vt().send_recv)(spl.0.cast(), action.as_ptr(), req.0.cast()) >= 0;
            let mut result: HRESULT = 0;
            let ok = ok && (req.vt().get_result)(req.0.cast(), &mut result) >= 0 && result >= 0;
            let mut values = Vec::new();
            if ok {
                let mut count = 0u32;
                (req.vt().get_enum_count)(req.0.cast(), &mut count);
                for i in 0..count.min(256) {
                    let (mut sch, mut ty, mut data, mut size): (PWSTR, u32, *mut u8, u32) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
                    if (req.vt().get_output_data)(req.0.cast(), i, &mut sch, &mut ty, &mut data, &mut size) < 0 {
                        continue;
                    }
                    let key = wide(sch);
                    let val = match ty {
                        1 if size >= 4 && !data.is_null() => Some(BidiVal::Int(data.cast::<i32>().read_unaligned())),
                        2 if size >= 4 && !data.is_null() => Some(BidiVal::Float(data.cast::<f32>().read_unaligned())),
                        3 if size >= 4 && !data.is_null() => Some(BidiVal::Bool(data.cast::<i32>().read_unaligned() != 0)),
                        4..=6 if !data.is_null() => Some(BidiVal::Text(wide(data.cast()))),
                        _ => None,
                    };
                    if !sch.is_null() {
                        CoTaskMemFree(sch.cast());
                    }
                    if !data.is_null() {
                        CoTaskMemFree(data.cast());
                    }
                    if let Some(v) = val {
                        values.push((key, v));
                    }
                }
            }
            (spl.vt().unbind_device)(spl.0.cast());
            tracing::debug!("Bidi {queue}: {values:?}");
            (!values.is_empty()).then_some(values)
        }
    }
}

/// Livelli e stato chiesti in IPP direttamente a una stampante di rete
/// (percorso standard `/ipp/print`).
async fn ipp_status(host: &str) -> Option<PrinterStatus> {
    let h: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_')).collect();
    if h.is_empty() {
        return None;
    }
    let h = if h.contains(':') { format!("[{h}]") } else { h };
    let body = get_printer_attributes(&format!("ipp://{h}/ipp/print"));
    let http = reqwest::Client::builder().timeout(Duration::from_secs(3)).no_proxy().build().ok()?;
    let r = http.post(format!("http://{h}:631/ipp/print")).header("content-type", "application/ipp").body(body).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    status_from(&r.bytes().await.ok()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_bidi_consumables() {
        let v = |k: &str, x: BidiVal| (format!(r"\Printer.Consumables.{k}"), x);
        let vals = vec![
            v("CyanInk:Level", BidiVal::Int(64)),
            v("CyanInk:Type", BidiVal::Text("Ink".into())),
            v("BlackInk:Level", BidiVal::Int(8)),
            v("Ribbon:Level", BidiVal::Int(350)),
            v("Ribbon:MaxLevel", BidiVal::Int(400)),
            v("Media:Level", BidiVal::Int(120)),
            (r"\Printer.Configuration.Duplex:Installed".into(), BidiVal::Bool(true)),
        ];
        let s = supplies_from_bidi(&vals);
        assert_eq!(s.len(), 4);
        assert_eq!((s[0].level, s[0].color.as_deref(), s[0].kind.as_deref()), (Some(64), Some("#00FFFF"), Some("ink")));
        assert!(s[1].low);
        assert_eq!(s[2].level, Some(88));
        assert!(s[2].name.contains("350"));
        assert_eq!(s[3].level, None);
        assert!(s[3].name.contains("120"));
    }

    /// Risposta come quella di CUPS per una DNP DS620 e una Epson.
    fn reply() -> Vec<u8> {
        let mut v = vec![2, 0, 0, 0, 0, 0, 0, 1, TAG_OPERATION];
        attr(&mut v, TAG_CHARSET, "attributes-charset", b"utf-8");
        v.push(0x04); // attributi della stampante
        attr(&mut v, TAG_ENUM, "printer-state", &3i32.to_be_bytes());
        attr(&mut v, TAG_KEYWORD, "printer-state-reasons", b"marker-supply-low-warning");
        attr(&mut v, 0x41, "printer-state-message", b"");
        attr(&mut v, 0x42, "marker-names", b"Ribbon 15x20");
        attr(&mut v, 0x42, "", b"Cyan");
        attr(&mut v, 0x42, "", b"Black");
        attr(&mut v, TAG_INTEGER, "marker-levels", &37i32.to_be_bytes());
        attr(&mut v, TAG_INTEGER, "", &8i32.to_be_bytes());
        attr(&mut v, TAG_INTEGER, "", &(-1i32).to_be_bytes());
        attr(&mut v, 0x42, "marker-colors", b"#00FFFF#FF00FF#FFFF00");
        attr(&mut v, 0x42, "", b"#00ffff");
        attr(&mut v, 0x42, "", b"#000000");
        attr(&mut v, TAG_KEYWORD, "marker-types", b"ribbon-wax");
        attr(&mut v, TAG_KEYWORD, "", b"ink-cartridge");
        attr(&mut v, TAG_KEYWORD, "", b"ink-cartridge");
        attr(&mut v, TAG_INTEGER, "marker-low-levels", &10i32.to_be_bytes());
        attr(&mut v, TAG_INTEGER, "", &15i32.to_be_bytes());
        attr(&mut v, TAG_INTEGER, "", &15i32.to_be_bytes());
        v.push(TAG_END);
        v
    }

    #[test]
    fn reads_levels_and_state() {
        let s = status_from(&reply()).unwrap();
        assert_eq!(s.state.as_deref(), Some("idle"));
        assert_eq!(s.reasons, vec!["marker-supply-low-warning".to_string()]);
        let a = alerts(&PrinterStatus { reasons: vec!["media-empty-error".into(), "marker-supply-low-report".into(), "paused".into()], ..Default::default() });
        assert_eq!(a.keys().collect::<Vec<_>>(), vec!["media-empty"]);
        assert_eq!(s.message, None);
        assert_eq!(s.supplies.len(), 3);
        assert_eq!(s.supplies[0], Supply { name: "Ribbon 15x20".into(), level: Some(37), color: Some("#00FFFF".into()), kind: Some("ribbon-wax".into()), low: false });
        assert!(s.supplies[1].low, "8% sotto la soglia del 15%");
        assert_eq!(s.supplies[2].level, None);
        assert!(!s.supplies[2].low);
    }

    #[test]
    fn request_is_well_formed() {
        let r = get_printer_attributes("ipp://localhost/printers/DNP_DS620");
        assert_eq!(&r[..9], &[2, 0, 0, 0x0B, 0, 0, 0, 1, TAG_OPERATION]);
        assert_eq!(*r.last().unwrap(), TAG_END);
        // La richiesta si rilegge con lo stesso lettore.
        let (_, a) = parse(&r).unwrap();
        assert_eq!(a["printer-uri"], vec![Val::Text("ipp://localhost/printers/DNP_DS620".into())]);
        assert_eq!(a["requested-attributes"].len(), WANTED.len());
        // Errore IPP (es. coda inesistente): nessuno stato.
        let mut bad = reply();
        bad[2] = 0x04;
        bad[3] = 0x06;
        assert!(status_from(&bad).is_none());
        assert!(status_from(&[1, 2]).is_none());
    }
}

/// Prova con il CUPS vero: serve una coda «Prova_DNP» con i livelli (vedi
/// il backend di prova nel resoconto della 0.3.9). `cargo test -- --ignored`.
#[cfg(test)]
#[tokio::test]
#[ignore]
async fn real_cups() {
    let s = cups_status("Prova_DNP").await.expect("CUPS non risponde");
    println!("{s:?}");
    assert!(s.state.is_some());
    assert_eq!(s.supplies.iter().map(|x| x.level).collect::<Vec<_>>(), vec![Some(42), Some(7)]);
    assert!(s.supplies[1].low);
    assert_eq!(s.supplies[0].color.as_deref(), Some("#00FFFF"));
    assert!(cups_status("Coda_che_non_esiste").await.is_none());
}
