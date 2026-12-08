//! Lingua del programma: italiano se il sistema è in italiano, inglese in
//! tutti gli altri casi.
//!
//! Si sceglie una volta all'avvio. `LANUSB_LANG=it` o `LANUSB_LANG=en`
//! forzano la scelta (utile per prove e assistenza).
//!
//! Nel codice: `tr!("testo italiano", "English text")`, anche con `format!`
//! in entrambi i rami.

use std::sync::OnceLock;

/// Lingue del programma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    It,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::It => "it",
            Lang::En => "en",
        }
    }
}

static LANG: OnceLock<Lang> = OnceLock::new();

/// Lingua in uso.
pub fn lang() -> Lang {
    *LANG.get_or_init(detect)
}

/// Il programma parla italiano.
pub fn italian() -> bool {
    lang() == Lang::It
}

/// Lingua da una stringa di impostazioni locali (`it_IT.UTF-8`, `it-CH`,
/// `en_US`, `C`...).
pub fn from_locale(s: &str) -> Option<Lang> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let primary = lower.split(['_', '-', '.', '@', ':']).next().unwrap_or("");
    match primary {
        "" => None,
        "it" | "italian" | "italiano" => Some(Lang::It),
        _ => Some(Lang::En),
    }
}

fn detect() -> Lang {
    if let Ok(v) = std::env::var("LANUSB_LANG") {
        if let Some(l) = from_locale(&v) {
            return l;
        }
    }
    system().unwrap_or(Lang::En)
}

#[cfg(windows)]
fn system() -> Option<Lang> {
    use windows_sys::Win32::Globalization::{GetSystemDefaultUILanguage, GetUserDefaultUILanguage};
    // LANGID: i 10 bit bassi sono la lingua principale (0x10 = italiano).
    let user = unsafe { GetUserDefaultUILanguage() };
    let id = if user != 0 { user } else { unsafe { GetSystemDefaultUILanguage() } };
    Some(if id & 0x3ff == 0x10 { Lang::It } else { Lang::En })
}

#[cfg(not(windows))]
fn system() -> Option<Lang> {
    // Ordine di precedenza POSIX; LANGUAGE è una lista, conta la prima.
    for var in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
        if let Ok(v) = std::env::var(var) {
            let first = v.split(':').next().unwrap_or("");
            if first == "C" || first == "POSIX" || first.starts_with("C.") {
                continue;
            }
            if let Some(l) = from_locale(first) {
                return Some(l);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        // Le app avviate dal Finder spesso non hanno LANG.
        for key in ["AppleLanguages", "AppleLocale"] {
            if let Ok(o) = std::process::Command::new("defaults").args(["read", "-g", key]).output() {
                let s = String::from_utf8_lossy(&o.stdout);
                let first = s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).find(|t| !t.is_empty());
                if let Some(l) = first.and_then(from_locale) {
                    return Some(l);
                }
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        // Servizi di sistema: niente LANG nell'ambiente, si legge quella del PC.
        for f in ["/etc/default/locale", "/etc/locale.conf"] {
            if let Ok(s) = std::fs::read_to_string(f) {
                for line in s.lines() {
                    if let Some(v) = line.strip_prefix("LANG=") {
                        if let Some(l) = from_locale(v.trim_matches('"')) {
                            return Some(l);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Testo nella lingua del programma.
#[macro_export]
macro_rules! tr {
    ($it:expr, $en:expr $(,)?) => {
        if $crate::i18n::italian() {
            $it
        } else {
            $en
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales() {
        assert_eq!(from_locale("it_IT.UTF-8"), Some(Lang::It));
        assert_eq!(from_locale("it-CH"), Some(Lang::It));
        assert_eq!(from_locale("IT"), Some(Lang::It));
        assert_eq!(from_locale("de_DE.UTF-8"), Some(Lang::En));
        assert_eq!(from_locale("en_US"), Some(Lang::En));
        assert_eq!(from_locale("fr"), Some(Lang::En));
        assert_eq!(from_locale(""), None);
    }
}
