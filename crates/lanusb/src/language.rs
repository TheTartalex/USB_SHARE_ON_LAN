//! Lingua scelta su questo PC e lingua di chi chiede qualcosa al server.
//!
//! La scelta sta accanto al tema, nella cartella dell'utente: ogni PC ha la
//! sua. Il server risponde a ciascuno nella lingua che dichiara
//! (`Accept-Language`): il client LanUSB la sua, un telefono quella del browser.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::SystemTime;

use axum::extract::Request;
use axum::http::header::ACCEPT_LANGUAGE;
use axum::middleware::Next;
use axum::response::Response;
use lanusb_core::i18n::{self, Lang};

tokio::task_local! {
    static ASKING: Lang;
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("language.json")
}

/// Lingua scelta nelle Impostazioni; `None` = come il sistema.
pub fn chosen() -> Option<Lang> {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).flatten()
}

/// Fa `f` in quella lingua: un documento per un cliente straniero.
pub fn speaking<T>(l: Lang, f: impl FnOnce() -> T) -> T {
    ASKING.sync_scope(l, f)
}

/// All'avvio di ogni processo di LanUSB.
pub fn init() {
    i18n::follow(|| ASKING.try_with(|l| *l).ok());
    refresh();
}

/// Se la scelta è cambiata (l'ha cambiata la finestra, un altro processo).
pub fn refresh() {
    static SEEN: Mutex<Option<Option<SystemTime>>> = Mutex::new(None);
    let now = std::fs::metadata(file()).and_then(|m| m.modified()).ok();
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if *seen != Some(now) {
        *seen = Some(now);
        i18n::choose(chosen());
    }
}

pub fn choose(l: Option<Lang>) -> std::io::Result<()> {
    std::fs::create_dir_all(crate::gui::user_dir())?;
    lanusb_core::fsutil::write_atomic(&file(), &serde_json::to_vec(&l)?)?;
    refresh();
    // Due scelte nello stesso istante: vale comunque questa.
    i18n::choose(l);
    Ok(())
}

/// Sul server: messaggi ed errori nella lingua di chi ha fatto la richiesta.
pub async fn layer(req: Request, next: Next) -> Response {
    match req.headers().get(ACCEPT_LANGUAGE).and_then(|v| v.to_str().ok()).and_then(Lang::accepted) {
        Some(l) => ASKING.scope(l, next.run(req)).await,
        None => next.run(req).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn who_asks_reads_their_language() {
        init();
        let t = || lanusb_core::tr!("Annulla", "Cancel");
        assert_eq!(ASKING.scope(Lang::De, async { t() }).await, "Abbrechen");
        assert_eq!(ASKING.scope(Lang::It, async { t() }).await, "Annulla");
        assert_eq!(ASKING.scope(Lang::En, async { t() }).await, "Cancel");
    }
}
