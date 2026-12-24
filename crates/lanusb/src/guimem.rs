//! La memoria della finestra (dalla 0.4.4): formati di stampa preferiti, logo,
//! profili dello scanner, etichette… Il browser la terrebbe per indirizzo, e
//! la porta della finestra cambia a ogni avvio: qui resta in un file
//! dell'utente e la pagina la ritrova sempre.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// Un logo grande sta comodo; di più il browser non ne tiene comunque.
const MAX: usize = 8 << 20;

pub struct Memory {
    file: PathBuf,
    all: Mutex<BTreeMap<String, String>>,
}

impl Memory {
    pub fn load(file: PathBuf) -> Self {
        let all = match std::fs::read(&file) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                // Rovinato: si tiene da parte invece di scriverci sopra.
                tracing::warn!("memoria della finestra illeggibile ({e}): si riparte da zero");
                let _ = std::fs::rename(&file, file.with_extension("rovinata"));
                BTreeMap::new()
            }),
            Err(_) => BTreeMap::new(),
        };
        Self { file, all: Mutex::new(all) }
    }

    pub fn all(&self) -> BTreeMap<String, String> {
        self.all.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Cambia (o toglie, con `None`) delle voci e salva.
    pub fn change(&self, set: BTreeMap<String, Option<String>>) -> std::io::Result<()> {
        let mut all = self.all.lock().unwrap_or_else(PoisonError::into_inner);
        let mut new = all.clone();
        for (k, v) in set {
            match v {
                Some(v) => new.insert(k, v),
                None => new.remove(&k),
            };
        }
        if new == *all {
            return Ok(());
        }
        if new.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() > MAX {
            return Err(std::io::Error::other(lanusb_core::tr!("memoria della finestra piena", "window memory full")));
        }
        lanusb_core::fsutil::write_atomic(&self.file, &serde_json::to_vec(&new)?)?;
        // Può contenere la password del Wi‑Fi per i cartelli.
        crate::gui::restrict_to_user(&self.file);
        *all = new;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_across_starts() {
        let f = std::env::temp_dir().join(format!("lanusb-guimem-{}.json", uuid::Uuid::new_v4()));
        let m = Memory::load(f.clone());
        m.change([("a".into(), Some("1".into())), ("b".into(), Some("2".into()))].into()).unwrap();
        m.change([("a".into(), None)].into()).unwrap();
        assert!(m.change([("c".into(), Some("x".repeat(MAX)))].into()).is_err());
        let m = Memory::load(f.clone());
        assert_eq!(m.all(), [("b".to_string(), "2".to_string())].into());
        std::fs::write(&f, b"{rotto").unwrap();
        assert!(Memory::load(f.clone()).all().is_empty() && f.with_extension("rovinata").exists());
        let _ = std::fs::remove_file(f.with_extension("rovinata"));
    }
}
