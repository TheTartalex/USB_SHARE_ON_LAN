//! Testo prodotto dai comandi esterni.
//!
//! Su Windows, quando l'output è rediretto, `powershell.exe`, `pnputil`,
//! `usbipd`, `netsh` e gli altri programmi da console scrivono nella codifica
//! OEM del sistema (850 su Windows in italiano), non in UTF-8: «è», «à», «ù»
//! nei nomi dei dispositivi e nei messaggi d'errore diventerebbero «�».
//! [`decode`] prende l'UTF-8 quando è valido, altrimenti la codifica OEM.

use std::borrow::Cow;

/// Decodifica l'output di un comando esterno (stdout o stderr).
pub fn decode(bytes: &[u8]) -> Cow<'_, str> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => legacy(bytes).map(Cow::Owned).unwrap_or_else(|| String::from_utf8_lossy(bytes)),
    }
}

#[cfg(windows)]
fn legacy(bytes: &[u8]) -> Option<String> {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};
    let len = i32::try_from(bytes.len()).ok()?;
    // SAFETY: i buffer e le lunghezze passati corrispondono.
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0) };
    if n <= 0 {
        return None;
    }
    let mut wide = vec![0u16; n as usize];
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), n) };
    (n > 0).then(|| String::from_utf16_lossy(&wide[..n as usize]))
}

#[cfg(not(windows))]
fn legacy(_: &[u8]) -> Option<String> {
    None
}

/// Contenuto di una stringa PowerShell tra apici singoli. PowerShell prende
/// come apice anche ‘ ’ ‚ ‛: vanno raddoppiati tutti, altrimenti un nome con
/// un apice tipografico chiude la stringa e il resto diventa un comando.
pub fn ps_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// Stringa PowerShell tra apici singoli (vedi [`ps_escape`]).
pub fn ps_quote(s: &str) -> String {
    format!("'{}'", ps_escape(s))
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn utf8_passes_through() {
        assert_eq!(decode("Unità è già".as_bytes()), "Unità è già");
    }

    #[test]
    fn invalid_bytes_do_not_panic() {
        // «Unità» in CP850 (à = 0x85): su Windows torna «Unità», altrove «Unit�».
        let s = decode(b"Unit\x85");
        assert!(s.starts_with("Unit"));
        #[cfg(windows)]
        assert_eq!(s, "Unità");
    }

    #[test]
    fn powershell_quotes_cover_typographic_apostrophes() {
        assert_eq!(super::ps_quote("O'Brien"), "'O''Brien'");
        assert_eq!(super::ps_quote("a\u{2019}); calc; (\u{2018}"), "'a\u{2019}\u{2019}); calc; (\u{2018}\u{2018}'");
        assert_eq!(super::ps_escape("x\u{201A}\u{201B}\0y"), "x\u{201A}\u{201A}\u{201B}\u{201B}y");
    }
}
