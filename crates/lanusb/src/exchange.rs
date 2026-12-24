//! **Cartelle di scambio**: sul principale una cartella per postazione dove
//! i programmi remoti aprono e salvano i file. Dalla finestra dell'App remota
//! la postazione ci carica i suoi file e scarica quelli prodotti dal
//! programma (scansioni, esportazioni...).
//!
//! Dove sta (raggiungibile anche dai programmi aperti nella sessione
//! dell'utente):
//! - Windows: `Documenti pubblici\LanUSB\<postazione>` (C:\Users\Public\Documents)
//! - macOS: `/Users/Shared/LanUSB/<postazione>`
//! - Debian: `/srv/lanusb/<postazione>`

use serde::Serialize;
use std::path::{Path, PathBuf};

/// Dimensione massima di un file caricato.
pub const MAX_UPLOAD: usize = 1 << 30;
/// Lo stesso, mandato a blocchi (TIFF e poster enormi).
pub const MAX_CHUNKED: u64 = 8 << 30;

const BATCH: &str = "Stampa-";
/// Una stampa dimenticata si toglie dopo un giorno.
const BATCH_KEEP: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

/// Cartella delle foto di una stampa, dentro quella del client. Le vecchie
/// si tolgono qui (di solito le toglie la finestra di stampa quando si chiude).
pub fn batch_dir(client_dir: &Path, id: &str) -> std::io::Result<PathBuf> {
    let d = client_dir.join(format!("{BATCH}{id}"));
    if !d.is_dir() {
        for e in std::fs::read_dir(client_dir)?.flatten() {
            // Solo cartelle con un identificativo nostro, mai quelle del client.
            let ours = e.file_name().to_string_lossy().strip_prefix(BATCH).is_some_and(|i| i.len() == 32 && i.bytes().all(|c| c.is_ascii_hexdigit()));
            let old = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|a| a > BATCH_KEEP));
            if ours && old && e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    dir_for(client_dir, &format!("{BATCH}{id}"))
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub size: u64,
    /// Secondi dal 1970 (ultima modifica).
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    /// Cartella sul principale (da scegliere nelle finestre Apri/Salva del programma).
    pub path: String,
    pub files: Vec<FileEntry>,
}

/// Cartella che contiene quelle delle postazioni.
pub fn root(data_dir: &Path) -> PathBuf {
    if let Ok(r) = std::env::var("LANUSB_EXCHANGE_DIR") {
        return PathBuf::from(r);
    }
    if cfg!(windows) {
        let public = std::env::var_os("PUBLIC").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Users\Public"));
        return public.join("Documents").join("LanUSB");
    }
    if cfg!(target_os = "macos") {
        return PathBuf::from("/Users/Shared/LanUSB");
    }
    let srv = PathBuf::from("/srv/lanusb");
    if std::fs::create_dir_all(&srv).is_ok() {
        return srv;
    }
    data_dir.join("scambio")
}

/// Nome di cartella sicuro per una postazione.
pub fn folder_name(client: &str) -> String {
    let s: String = client.chars().map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "client".into() } else { s }
}

/// Nome di file accettato (niente percorsi, niente nascosti).
pub fn safe_file_name(name: &str) -> Option<&str> {
    // Nomi che Windows non accetta: caratteri vietati e di controllo, punto
    // o spazio in fondo, nomi di periferica (CON, NUL, COM1, LPT1…) anche
    // con estensione. Le lettere accentate e gli altri caratteri Unicode vanno bene.
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    let ok = !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.chars().any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        && name.trim() == name
        && !device;
    ok.then_some(name)
}

/// Nome accettabile da [`safe_file_name`] ricavato da uno qualsiasi (per i
/// file che arrivano da Linux o macOS con caratteri che Windows non vuole).
pub fn fix_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut s: String = base.chars().map(|c| if c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).to_string();
    while s.len() > 200 {
        // Accorcia il nome tenendo l'estensione.
        let (stem, ext) = s.rsplit_once('.').filter(|(_, e)| e.len() <= 10).map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((s.clone(), String::new()));
        let mut stem = stem;
        while stem.len() + ext.len() > 200 {
            stem.pop();
        }
        s = format!("{}{ext}", stem.trim_end());
    }
    if safe_file_name(&s).is_some() {
        s
    } else if s.is_empty() {
        "file".into()
    } else {
        format!("_{s}")
    }
}

/// Cartella della postazione (creata se manca; scrivibile da tutti gli
/// utenti del principale, perché il programma può girare come un altro utente).
pub fn dir_for(root: &Path, client: &str) -> std::io::Result<PathBuf> {
    let d = root.join(folder_name(client));
    std::fs::create_dir_all(&d)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o755));
        let _ = std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o777));
    }
    Ok(d)
}

pub fn list(dir: &Path) -> std::io::Result<Vec<FileEntry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)?.flatten() {
        let Ok(m) = e.metadata() else { continue };
        if !m.is_file() {
            continue;
        }
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let modified = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
        out.push(FileEntry { name, size: m.len(), modified });
    }
    // Più recenti in alto (di solito è il file appena salvato dal programma).
    out.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.name.cmp(&b.name)));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(folder_name("Banco-1"), "Banco-1");
        assert_eq!(folder_name("../../etc"), "_.._etc");
        assert_eq!(folder_name(""), "client");
        assert!(safe_file_name("scansione 1.tif").is_some());
        assert!(safe_file_name("Foto è già (1) – «mare» 日本.jpg").is_some());
        for bad in ["", "../x", "a/b", "a\\b", ".nascosto", "C:x", " spazio", "fine.", "a\tb", "CON", "nul.txt", "com1.jpg", "LPT9"] {
            assert!(safe_file_name(bad).is_none(), "{bad}");
        }
        assert!(safe_file_name("CONTO.pdf").is_some() && safe_file_name("com10.txt").is_some());
        for (raw, want) in [("che?ora:è.jpg", "che_ora_è.jpg"), (" .x. ", "x"), ("NUL.png", "_NUL.png"), ("", "file"), ("a\nb.png", "a_b.png")] {
            assert_eq!(fix_file_name(raw), want, "{raw}");
            assert!(safe_file_name(&fix_file_name(raw)).is_some());
        }
        let long = format!("{}.jpeg", "à".repeat(150));
        let f = fix_file_name(&long);
        assert!(f.len() <= 200 && f.ends_with(".jpeg"), "{f}");
    }

    #[test]
    fn listing_newest_first() {
        let t = tempfile::tempdir().unwrap();
        let d = dir_for(t.path(), "Banco 2").unwrap();
        std::fs::write(d.join("a.jpg"), b"12").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(d.join("b.jpg"), b"345").unwrap();
        std::fs::write(d.join(".tmp"), b"").unwrap();
        let l = list(&d).unwrap();
        assert_eq!(l.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["b.jpg", "a.jpg"]);
        assert_eq!(l[0].size, 3);
    }
}
