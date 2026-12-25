//! «Chiudi LanUSB» dall'icona: il sistema rilancia l'agente ogni minuto, ma
//! se l'utente l'ha chiuso deve restare chiuso fino al prossimo accesso o
//! finché LanUSB non viene riaperto.

use std::path::PathBuf;

fn file() -> PathBuf {
    crate::gui::user_dir().join("chiuso")
}

/// L'utente ha chiuso LanUSB in questo accesso?
pub fn closed() -> bool {
    is_closed(std::fs::read_to_string(file()).ok().as_deref(), crate::signin::current().as_deref())
}

fn is_closed(saved: Option<&str>, now: Option<&str>) -> bool {
    matches!((saved, now), (Some(s), Some(n)) if s.trim() == n)
}

pub fn leave() -> std::io::Result<()> {
    std::fs::create_dir_all(crate::gui::user_dir())?;
    std::fs::write(file(), crate::signin::current().unwrap_or_default())
}

/// LanUSB riaperto.
pub fn came_back() {
    let _ = std::fs::remove_file(file());
}

/// Ferma il server di questo PC. L'errore è già pronto da mostrare.
pub async fn stop_server() -> Result<(), String> {
    let url = format!("http://127.0.0.1:{}/api/v1/admin/stop", crate::server_admin::local_control_port());
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(8)).no_proxy().build().map_err(|e| e.to_string())?;
    let r = match http.post(url).send().await {
        Ok(r) => r,
        // Nessuno risponde: è già fermo.
        Err(e) if e.is_connect() => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    if r.status().is_success() {
        return Ok(());
    }
    let status = r.status();
    Err(r.json::<serde_json::Value>().await.ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_else(|| status.to_string()))
}

#[cfg(test)]
mod tests {
    use super::is_closed;

    #[test]
    fn closed_only_until_the_next_sign_in() {
        assert!(!is_closed(None, Some("a")));
        assert!(is_closed(Some("a"), Some("a")));
        assert!(!is_closed(Some("a"), Some("b")), "PC riacceso");
        assert!(!is_closed(Some(""), None), "accesso non riconoscibile");
    }
}
