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
//! Windows non espone i livelli in modo uniforme: lì l'elenco resta vuoto.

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
    let mut v = vec![2, 0, 0x00, 0x0B, 0, 0, 0, 1, TAG_OPERATION];
    attr(&mut v, TAG_CHARSET, "attributes-charset", b"utf-8");
    attr(&mut v, TAG_LANGUAGE, "attributes-natural-language", b"en");
    attr(&mut v, TAG_URI, "printer-uri", uri.as_bytes());
    for (i, w) in WANTED.iter().enumerate() {
        // I valori in più dello stesso attributo hanno il nome vuoto.
        attr(&mut v, TAG_KEYWORD, if i == 0 { "requested-attributes" } else { "" }, w.as_bytes());
    }
    v.push(TAG_END);
    v
}

/// Un valore IPP: testo o numero.
#[derive(Debug, Clone, PartialEq)]
enum Val {
    Int(i32),
    Text(String),
}

/// Attributi di una risposta IPP (nome → valori), oltre al codice di stato.
fn parse(b: &[u8]) -> Option<(u16, HashMap<String, Vec<Val>>)> {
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

#[cfg(test)]
mod tests {
    use super::*;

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
