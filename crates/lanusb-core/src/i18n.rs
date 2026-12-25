//! Lingua del programma: quella scelta nelle Impostazioni, altrimenti quella
//! del sistema se LanUSB la parla, altrimenti inglese.
//!
//! `LANUSB_LANG=de` (o it, en, fr, es, pt, nl, pl) forza la scelta: utile per
//! prove e assistenza.
//!
//! Nel codice: `tr!("testo italiano", "English text")`, anche con `format!`
//! in entrambi i rami. Le altre lingue partono dal testo inglese e stanno in
//! `lingue/<codice>.tsv`; un testo che manca resta in inglese. I testi li
//! raccoglie e controlla `.github/scripts/lingue.js`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

/// Lingue del programma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lang {
    It,
    En,
    De,
    Fr,
    Es,
    Pt,
    Nl,
    Pl,
}

impl Lang {
    pub const ALL: [Lang; 8] = [Lang::It, Lang::En, Lang::De, Lang::Fr, Lang::Es, Lang::Pt, Lang::Nl, Lang::Pl];

    pub fn code(self) -> &'static str {
        match self {
            Lang::It => "it",
            Lang::En => "en",
            Lang::De => "de",
            Lang::Fr => "fr",
            Lang::Es => "es",
            Lang::Pt => "pt",
            Lang::Nl => "nl",
            Lang::Pl => "pl",
        }
    }

    /// Solo il codice, senza ripieghi (`de-AT` va bene, `sv` no).
    pub fn known(code: &str) -> Option<Lang> {
        let c = code.trim().get(..2)?.to_ascii_lowercase();
        let alone = code.trim().as_bytes().get(2).is_none_or(|b| !b.is_ascii_alphabetic());
        Lang::ALL.into_iter().find(|l| alone && l.code() == c)
    }

    /// La prima lingua che LanUSB parla in un'intestazione `Accept-Language`.
    pub fn accepted(header: &str) -> Option<Lang> {
        header.split(',').find_map(|p| Lang::known(p.split(';').next().unwrap_or("")))
    }

    fn catalog(self) -> Option<&'static Catalog> {
        static ALL: [OnceLock<Catalog>; 8] = [const { OnceLock::new() }; 8];
        let text = match self {
            Lang::It | Lang::En => return None,
            Lang::De => include_str!("../lingue/de.tsv"),
            Lang::Fr => include_str!("../lingue/fr.tsv"),
            Lang::Es => include_str!("../lingue/es.tsv"),
            Lang::Pt => include_str!("../lingue/pt.tsv"),
            Lang::Nl => include_str!("../lingue/nl.tsv"),
            Lang::Pl => include_str!("../lingue/pl.tsv"),
        };
        Some(ALL[self as usize].get_or_init(|| Catalog::read(text)))
    }
}

/// Lingua del programma, `lang as u8 + 1`; 0 = non ancora decisa.
static LANG: AtomicU8 = AtomicU8::new(0);
type Here = fn() -> Option<Lang>;
/// Lingua di chi ha fatto la richiesta in corso (la conosce il server).
static HERE: OnceLock<Here> = OnceLock::new();

/// Lingua in uso.
pub fn lang() -> Lang {
    if let Some(l) = HERE.get().and_then(|f| f()) {
        return l;
    }
    match LANG.load(Ordering::Relaxed) {
        0 => {
            let l = detect();
            LANG.store(l as u8 + 1, Ordering::Relaxed);
            l
        }
        n => Lang::ALL[usize::from(n - 1)],
    }
}

/// Lingua scelta nelle Impostazioni; `None` = quella del sistema.
/// `LANUSB_LANG` vince sempre.
pub fn choose(l: Option<Lang>) {
    let l = match forced() {
        Some(f) => f,
        None => l.unwrap_or_else(|| system().unwrap_or(Lang::En)),
    };
    LANG.store(l as u8 + 1, Ordering::Relaxed);
}

/// Da dove si sa la lingua di chi ha fatto la richiesta in corso.
pub fn follow(f: Here) {
    let _ = HERE.set(f);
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
        "italian" | "italiano" => Some(Lang::It),
        p => Some(Lang::ALL.into_iter().find(|l| l.code() == p).unwrap_or(Lang::En)),
    }
}

fn forced() -> Option<Lang> {
    std::env::var("LANUSB_LANG").ok().and_then(|v| from_locale(&v))
}

fn detect() -> Lang {
    forced().or_else(system).unwrap_or(Lang::En)
}

// ------------------------------------------------------------------ cataloghi

/// Un testo con parti variabili: «{} photos» diventa `["", " photos"]`.
struct Pattern {
    parts: Vec<&'static str>,
    weight: usize,
    to: String,
}

struct Catalog {
    exact: HashMap<&'static str, String>,
    patterns: Vec<Pattern>,
    text: &'static str,
}

/// `\n`, `\t`, `\\` e `\=`, che divide l'inglese dal testo italiano quando la
/// stessa parola inglese ha più significati («left»: sinistro o ancora).
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut c = s.chars();
    while let Some(x) = c.next() {
        if x != '\\' {
            out.push(x);
            continue;
        }
        match c.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('=') => out.push('\u{1}'),
            Some(o) => out.push(o),
            None => out.push('\\'),
        }
    }
    out
}

impl Catalog {
    /// Righe «inglese TAB traduzione», divise in sezioni: `# programma` per i
    /// testi di Rust, `# finestra` e `# telefono` per quelli delle pagine.
    fn read(text: &'static str) -> Catalog {
        let mut c = Catalog { exact: HashMap::new(), patterns: Vec::new(), text };
        for (en, to) in section(text, "programma") {
            // Un testo su più righe si scrive con \n: la chiave è quella vera.
            let en: &'static str = if en.contains('\\') { Box::leak(unescape(en).into_boxed_str()) } else { en };
            if en.contains("{}") {
                let parts: Vec<&str> = en.split("{}").collect();
                c.patterns.push(Pattern { weight: parts.iter().map(|p| p.len()).sum(), parts, to: unescape(to) });
            }
            c.exact.insert(en, unescape(to));
        }
        c
    }

    fn find(&self, text: &str) -> Option<String> {
        if let Some(t) = self.exact.get(text) {
            return Some(t.clone());
        }
        let (p, vals) = self.patterns.iter().filter_map(|p| fits(&p.parts, text).map(|v| (p, v))).max_by_key(|(p, _)| p.weight)?;
        Some(fill(&p.to, &vals.iter().map(|v| self.exact.get(v).map_or(*v, String::as_str)).collect::<Vec<_>>()))
    }
}

fn section(text: &'static str, name: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    let name = format!("# {name}");
    text.lines().skip_while(move |l| *l != name).skip(1).take_while(|l| !l.starts_with("# ")).filter_map(|l| l.split_once('\t'))
}

/// Le parti variabili di `text`, se ha la forma di `parts`.
fn fits<'t>(parts: &[&str], text: &'t str) -> Option<Vec<&'t str>> {
    let (first, rest) = parts.split_first()?;
    let (last, middle) = rest.split_last()?;
    let mut t = text.strip_prefix(first)?;
    let end = t.len().checked_sub(last.len())?;
    if !t.ends_with(last) {
        return None;
    }
    t = &t[..end];
    let mut out = Vec::with_capacity(rest.len());
    for m in middle {
        let at = if m.is_empty() { 0 } else { t.find(m)? };
        out.push(&t[..at]);
        t = &t[at + m.len()..];
    }
    out.push(t);
    Some(out)
}

/// `{}` = la prossima parte, `{2}` = la seconda, `{2|a|b}` = «a» se la seconda
/// è vuota (il singolare inglese), altrimenti «b».
fn fill(to: &str, vals: &[&str]) -> String {
    let (mut out, mut rest, mut next) = (String::new(), to, 0);
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let Some((what, tail)) = after.split_once('}') else {
            out.push('{');
            rest = after;
            continue;
        };
        let mut w = what.split('|');
        let n = w.next().unwrap_or("");
        let i = if n.is_empty() {
            next += 1;
            Some(next)
        } else {
            n.parse().ok()
        };
        match (i.and_then(|i: usize| vals.get(i.wrapping_sub(1))), w.next(), w.next()) {
            (Some(v), Some(one), Some(many)) => out.push_str(if v.is_empty() { one } else { many }),
            (Some(v), ..) => out.push_str(v),
            _ => {
                out.push('{');
                out.push_str(what);
                out.push('}');
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Un testo inglese nella lingua in uso. Lo usa `tr!`.
pub trait Say: Sized {
    fn say(self) -> Self;
}

impl Say for &str {
    fn say(self) -> Self {
        match lang().catalog() {
            // Il catalogo vive quanto il programma.
            Some(c) => c.exact.get(self).map_or(self, String::as_str),
            None => self,
        }
    }
}

impl<T: Say, const N: usize> Say for [T; N] {
    fn say(self) -> Self {
        self.map(Say::say)
    }
}

impl Say for String {
    fn say(self) -> Self {
        match lang().catalog().and_then(|c| c.find(&self)) {
            Some(t) => t,
            None => self,
        }
    }
}

/// Lo script delle lingue per una pagina («finestra» o «telefono»).
pub fn script(l: Lang, page: &str) -> String {
    let words: serde_json::Map<String, serde_json::Value> =
        l.catalog().map(|c| section(c.text, page).map(|(en, to)| (unescape(en), unescape(to).into())).collect()).unwrap_or_default();
    // «</» non può chiudere niente: è un file a parte, ma così sta bene ovunque.
    let words = serde_json::Value::Object(words).to_string().replace("</", "<\\/");
    include_str!("../lingue/lingue.js").replace("'LINGUA'", &format!("'{}'", l.code())).replace("{ /* TESTI */ }", &words)
}

#[cfg(windows)]
fn system() -> Option<Lang> {
    use windows_sys::Win32::Globalization::{GetSystemDefaultUILanguage, GetUserDefaultUILanguage};
    // LANGID: i 10 bit bassi sono la lingua principale.
    let user = unsafe { GetUserDefaultUILanguage() };
    let id = if user != 0 { user } else { unsafe { GetSystemDefaultUILanguage() } };
    Some(match id & 0x3ff {
        0x10 => Lang::It,
        0x07 => Lang::De,
        0x0c => Lang::Fr,
        0x0a => Lang::Es,
        0x16 => Lang::Pt,
        0x13 => Lang::Nl,
        0x15 => Lang::Pl,
        _ => Lang::En,
    })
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
                let s = crate::text::decode(&o.stdout);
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
            $crate::i18n::Say::say($en)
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
        assert_eq!(from_locale("de_DE.UTF-8"), Some(Lang::De));
        assert_eq!(from_locale("sv_SE.UTF-8"), Some(Lang::En));
        assert_eq!(from_locale("en_US"), Some(Lang::En));
        assert_eq!(from_locale("fr"), Some(Lang::Fr));
        assert_eq!(Lang::accepted("sv-SE, de-AT;q=0.8, en;q=0.5"), Some(Lang::De));
        assert_eq!(Lang::accepted("gsw, *"), None);
        assert_eq!(from_locale(""), None);
    }

    #[test]
    fn variable_parts() {
        let t = |parts: &str, text: &str, to: &str| fits(&parts.split("{}").collect::<Vec<_>>(), text).map(|v| fill(to, &v));
        assert_eq!(t("{} photo{} sent", "3 photos sent", "{} {2|Foto|Fotos} gesendet").unwrap(), "3 Fotos gesendet");
        assert_eq!(t("{} photo{} sent", "1 photo sent", "{} {2|Foto|Fotos} gesendet").unwrap(), "1 Foto gesendet");
        assert_eq!(t("cannot open {}: {}", "cannot open C:\\a: b: no", "{2} ({1})").unwrap(), "b: no (C:\\a)");
        assert_eq!(t("a {} b", "a b", "x"), None);
        assert_eq!(t("{} of {}", "3 of 5", "{} von {}").unwrap(), "3 von 5");
        assert_eq!(unescape(r"a\nb\\n\tc\=d"), "a\nb\\n\tc\u{1}d");
    }

    #[test]
    fn catalogs() {
        for l in Lang::ALL {
            let js = script(l, "finestra");
            assert!(js.contains(&format!("'{}'", l.code())) && !js.contains("/* TESTI */"), "{l:?}");
            if let Some(c) = l.catalog() {
                assert!(c.exact.len() > 500 && c.patterns.len() > 100, "{l:?}: {}", c.exact.len());
            }
        }
    }
}
