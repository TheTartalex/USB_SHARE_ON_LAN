//! Scrittura dei file di LanUSB.

use std::io::Write;
use std::path::Path;

/// Scrive `data` in `path` senza mai lasciare un file a metà: prima un file
/// temporaneo nella stessa cartella (scritto fino in fondo sul disco), poi
/// lo scambio con quello vecchio. Se qualcosa va storto (disco pieno,
/// spegnimento) resta la versione di prima. Su Unix il file nuovo prende i
/// permessi di quello vecchio (se non c'era: solo il proprietario).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d)?;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let r = (|| {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        // Un file nuovo nasce leggibile solo dal proprietario (c'è anche il
        // token dell'API locale): mai visibile ad altri nemmeno per un attimo.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        if let Ok(m) = std::fs::metadata(path) {
            std::fs::set_permissions(&tmp, m.permissions())?;
        }
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

#[cfg(test)]
mod tests {
    #[test]
    fn replaces_whole_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub/conf.json");
        super::write_atomic(&p, b"uno").unwrap();
        super::write_atomic(&p, b"due").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"due");
        // Nessun temporaneo rimasto.
        assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
            super::write_atomic(&p, b"tre").unwrap();
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
