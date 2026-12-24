//! «Stampa con LanUSB» con **più foto scelte insieme**. Il menu classico di
//! Windows avvia un programma per ogni file: qui si riuniscono, e si apre una
//! finestra sola. Il menu di Windows 11 passa invece un elenco in un file.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Oltre, è un errore di selezione (tutta una cartella).
pub const MAX_FILES: usize = 200;
/// Quanto aspettare gli altri dopo l'ultimo arrivato.
const QUIET: Duration = Duration::from_millis(350);
/// Un capofila fermo da tanto è morto.
const STALE: Duration = Duration::from_secs(10);

/// Riunisce le foto passate a più processi avviati insieme. `None`: le apre
/// un altro processo, questo ha finito.
pub fn gather(files: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    gather_in(&crate::gui::user_dir().join("stampa-in-arrivo"), files)
}

fn gather_in(dir: &Path, files: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    let lead = dir.join("capofila");
    if std::fs::create_dir_all(dir).is_err() {
        return Some(files);
    }
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mine = dir.join(format!("{t:030}-{}.json", std::process::id()));
    let tmp = mine.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec(&files).unwrap_or_default()).and_then(|()| std::fs::rename(&tmp, &mine)).is_err() {
        return Some(files);
    }
    if std::fs::metadata(&lead).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e > STALE)) {
        let _ = std::fs::remove_file(&lead);
    }
    if std::fs::OpenOptions::new().write(true).create_new(true).open(&lead).is_err() {
        return None;
    }
    let entries = || -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        v.sort();
        v
    };
    let (start, mut last, mut n) = (Instant::now(), Instant::now(), entries().len());
    while last.elapsed() < QUIET && start.elapsed() < STALE / 2 {
        std::thread::sleep(Duration::from_millis(40));
        let k = entries().len();
        if k != n {
            (n, last) = (k, Instant::now());
        }
    }
    // Prima si lascia il posto, poi si raccoglie: chi arriva adesso o viene
    // raccolto o diventa capofila lui.
    let _ = std::fs::remove_file(&lead);
    let mut out: Vec<PathBuf> = Vec::new();
    for e in entries() {
        let got = std::fs::read(&e);
        if std::fs::remove_file(&e).is_ok() {
            out.extend(got.ok().and_then(|b| serde_json::from_slice::<Vec<PathBuf>>(&b).ok()).unwrap_or_default());
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Elenco scritto dal menu di Windows 11: un percorso per riga.
pub fn read_list(list: &Path) -> std::io::Result<Vec<PathBuf>> {
    let t = std::fs::read_to_string(list)?;
    let _ = std::fs::remove_file(list);
    Ok(t.lines().map(str::trim).filter(|l| !l.is_empty()).map(PathBuf::from).collect())
}

/// Percorsi completi delle foto che ci sono davvero, senza doppioni.
pub fn real_files(files: &[PathBuf]) -> anyhow::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut last = None;
    for f in files {
        match std::fs::canonicalize(f) {
            Ok(p) if p.is_file() && !out.contains(&p) => out.push(p),
            Ok(_) => {}
            Err(e) => last = Some(anyhow::anyhow!("{}: {e}", f.display())),
        }
    }
    if out.is_empty() {
        return Err(last.unwrap_or_else(|| anyhow::anyhow!(lanusb_core::tr!("nessun file da usare (le cartelle vanno compresse prima)", "no usable files (compress folders first)"))));
    }
    anyhow::ensure!(out.len() <= MAX_FILES, "{}", lanusb_core::tr!(format!("troppi file insieme (massimo {MAX_FILES})"), format!("too many files at once ({MAX_FILES} at most)")));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_window_for_many_files() {
        let d = tempfile::tempdir().unwrap();
        let hs: Vec<_> = (0..12)
            .map(|i| {
                let dir = d.path().to_path_buf();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(i * 25));
                    gather_in(&dir, vec![PathBuf::from(format!("{i:02}.jpg"))])
                })
            })
            .collect();
        let got: Vec<Vec<PathBuf>> = hs.into_iter().filter_map(|h| h.join().unwrap()).collect();
        assert_eq!(got.len(), 1, "{got:?}");
        let mut all = got[0].clone();
        all.sort();
        assert_eq!(all, (0..12).map(|i| PathBuf::from(format!("{i:02}.jpg"))).collect::<Vec<_>>());
        // La volta dopo si riparte puliti.
        assert_eq!(gather_in(d.path(), vec!["b.jpg".into()]), Some(vec![PathBuf::from("b.jpg")]));
    }

    #[test]
    fn list_and_real_files() {
        let d = tempfile::tempdir().unwrap();
        let (a, l) = (d.path().join("a è.jpg"), d.path().join("elenco.txt"));
        std::fs::write(&a, b"x").unwrap();
        std::fs::write(&l, format!("{}\r\n{}\r\n/manca.jpg\r\n", a.display(), a.display())).unwrap();
        let v = read_list(&l).unwrap();
        assert_eq!(v.len(), 3);
        assert!(!l.exists());
        assert_eq!(real_files(&v).unwrap(), vec![std::fs::canonicalize(&a).unwrap()]);
        assert!(real_files(&["/manca.jpg".into()]).is_err());
    }
}
