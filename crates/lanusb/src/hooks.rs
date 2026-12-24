//! **Avvisi ad altri programmi**: quando succede qualcosa (stampa finita,
//! dispositivo preso, lasciato, collegato…) il server chiama gli indirizzi
//! web scelti nella pagina «Server»: Home Assistant, ntfy, Discord, Slack,
//! Telegram, Node-RED o un programma proprio.
//!
//! Il messaggio è JSON, con la frase già pronta in `text` e i dati negli
//! altri campi; per i servizi conosciuti si usa la loro forma. Gli indirizzi
//! contengono spesso una chiave: nei log va solo il nome del sito.

use crate::events::{describe, Event, EventKind};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

/// Quanti indirizzi si possono mettere.
pub const MAX_HOOKS: usize = 20;

/// Avvenimenti che si possono scegliere.
pub const KINDS: &[&str] = &["job_done", "job_failed", "job_waiting_confirm", "printer_alert", "granted", "revoked", "handoff_requested", "plugged", "unplugged", "motion", "guest"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hook {
    pub url: String,
    /// Avvenimenti (nomi di [`KINDS`]).
    pub on: Vec<String>,
    /// Solo questo dispositivo (chiave); vuoto = tutti.
    pub device: String,
    pub active: bool,
}

impl Default for Hook {
    fn default() -> Self {
        Self { url: String::new(), on: Vec::new(), device: String::new(), active: true }
    }
}

impl Hook {
    pub fn validate(&self) -> Result<(), String> {
        let rest = self.url.strip_prefix("https://").or_else(|| self.url.strip_prefix("http://"));
        let ok = rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/')) && self.url.len() <= 2000 && !self.url.chars().any(|c| c.is_whitespace() || c.is_control()) && reqwest::Url::parse(&self.url).is_ok();
        if !ok {
            return Err(lanusb_core::tr!("avvisi: scrivi un indirizzo che inizia con http:// o https://", "alerts: write an address starting with http:// or https://").into());
        }
        if let Some(k) = self.on.iter().find(|k| !KINDS.contains(&k.as_str())) {
            return Err(lanusb_core::tr!(format!("avvenimento sconosciuto: {k}"), format!("unknown event: {k}")));
        }
        Ok(())
    }

    fn wants(&self, e: &Event) -> bool {
        self.active && kind_name(&e.kind).is_some_and(|k| self.on.iter().any(|o| o == k)) && (self.device.is_empty() || self.device == e.device)
    }
}

fn kind_name(k: &EventKind) -> Option<&'static str> {
    Some(match k {
        EventKind::Granted { .. } => "granted",
        EventKind::Revoked { .. } => "revoked",
        EventKind::HandoffRequested { .. } => "handoff_requested",
        EventKind::JobWaitingConfirm { .. } => "job_waiting_confirm",
        EventKind::JobDone { .. } => "job_done",
        EventKind::JobFailed { .. } => "job_failed",
        EventKind::PrinterAlert { .. } => "printer_alert",
        EventKind::Motion { .. } => "motion",
        EventKind::Guest { .. } => "guest",
        EventKind::Plugged => "plugged",
        EventKind::Unplugged => "unplugged",
        EventKind::LogRequest { .. } | EventKind::Other => return None,
    })
}

#[derive(Debug, PartialEq)]
enum Body {
    Json(serde_json::Value),
    Text(String),
}

/// Il messaggio nella forma che il servizio capisce.
fn body(url: &reqwest::Url, server: &str, e: &Event) -> Body {
    let text = describe(e);
    let host = url.host_str().unwrap_or_default();
    let is = |d: &str| host == d || host.strip_suffix(d).is_some_and(|r| r.ends_with('.'));
    if is("discord.com") || is("discordapp.com") {
        return Body::Json(serde_json::json!({ "content": text, "username": "LanUSB" }));
    }
    if is("slack.com") {
        return Body::Json(serde_json::json!({ "text": text }));
    }
    if is("telegram.org") {
        let chat = url.query_pairs().find(|(k, _)| k == "chat_id").map(|(_, v)| v.into_owned());
        return Body::Json(serde_json::json!({ "chat_id": chat, "text": text }));
    }
    // ntfy: anche su un server proprio, se si chiama così.
    if host.split('.').any(|p| p == "ntfy") {
        return Body::Text(text);
    }
    let mut v = serde_json::to_value(e).unwrap_or_default();
    if let Some(m) = v.as_object_mut() {
        for k in ["id", "mine"] {
            m.remove(k);
        }
        m.insert("server".into(), server.into());
        // `text` dell'avviso della stampante c'è già dentro la frase.
        m.insert("text".into(), text.into());
    }
    Body::Json(v)
}

fn http() -> reqwest::Client {
    reqwest::Client::builder().user_agent("LanUSB").timeout(Duration::from_secs(10)).redirect(reqwest::redirect::Policy::limited(3)).build().unwrap_or_default()
}

async fn once(http: &reqwest::Client, url: &reqwest::Url, server: &str, e: &Event) -> Result<(), String> {
    let rq = http.post(url.clone());
    let rq = match body(url, server, e) {
        Body::Json(j) => rq.json(&j),
        Body::Text(t) => rq.header("Title", "LanUSB").body(t),
    };
    // Mai l'indirizzo nel messaggio: può contenere la chiave.
    let r = rq.send().await.map_err(|e| {
        let e = e.without_url();
        if e.is_timeout() {
            lanusb_core::tr!("nessuna risposta in 10 secondi", "no answer in 10 seconds").to_string()
        } else {
            lanusb_core::tr!(format!("non raggiungibile ({e})"), format!("unreachable ({e})"))
        }
    })?;
    if r.status().is_success() {
        Ok(())
    } else {
        Err(lanusb_core::tr!(format!("ha risposto {}", r.status()), format!("answered {}", r.status())))
    }
}

/// Prova dalla pagina «Server».
pub async fn test(hook: &Hook, server: &str) -> Result<(), String> {
    hook.validate()?;
    let url = reqwest::Url::parse(&hook.url).map_err(|e| e.to_string())?;
    let e = Event {
        id: 0,
        at: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
        device: "prova".into(),
        device_name: "LanUSB".into(),
        kind: EventKind::PrinterAlert { client: String::new(), reason: "test".into(), text: lanusb_core::tr!("avviso di prova, funziona tutto", "test alert, everything works").into() },
        mine: false,
    };
    once(&http(), &url, server, &e).await
}

/// Manda gli avvisi finché il server è acceso. Un indirizzo che non risponde
/// non ferma gli altri né il server.
pub fn spawn(server: Arc<crate::server::Server>, stop: Arc<std::sync::atomic::AtomicBool>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let http = http();
        let busy = Arc::new(tokio::sync::Semaphore::new(16));
        let mut last = server.events().since(0, Duration::ZERO, None).await.last;
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            let page = server.events().since(last, Duration::from_secs(30), None).await;
            last = page.last;
            if page.events.is_empty() {
                continue;
            }
            let hooks = crate::server_admin::ServerSettings::load(server.data_dir()).hooks;
            for (e, h) in page.events.iter().flat_map(|e| hooks.iter().filter(|h| h.wants(e)).map(move |h| (e, h))) {
                let Ok(url) = reqwest::Url::parse(&h.url) else { continue };
                // Troppi in attesa (sito fermo e molti avvenimenti): si salta.
                let Ok(turn) = busy.clone().try_acquire_owned() else {
                    tracing::warn!("avviso a {} saltato: troppi in attesa", url.host_str().unwrap_or_default());
                    continue;
                };
                let (http, name, e) = (http.clone(), server.name(), e.clone());
                tokio::spawn(async move {
                    let _turn = turn;
                    for wait in [2, 15, 0] {
                        match once(&http, &url, &name, &e).await {
                            Ok(()) => return,
                            Err(err) if wait == 0 => tracing::warn!("avviso a {} non arrivato: {err}", url.host_str().unwrap_or_default()),
                            Err(_) => tokio::time::sleep(Duration::from_secs(wait)).await,
                        }
                    }
                });
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: EventKind) -> Event {
        Event { id: 7, at: 5, device: "k".into(), device_name: "DS620".into(), kind, mine: false }
    }

    #[test]
    fn choice_and_validation() {
        let h = Hook { url: "http://192.0.2.9:8123/api/webhook/x".into(), on: vec!["job_done".into()], ..Default::default() };
        assert!(h.validate().is_ok());
        let done = ev(EventKind::JobDone { client: "BANCO-1".into(), job: "j".into(), title: "foto".into(), scan: false });
        assert!(h.wants(&done));
        assert!(!h.wants(&ev(EventKind::Plugged)));
        assert!(!Hook { device: "altro".into(), ..h.clone() }.wants(&done));
        assert!(!Hook { active: false, ..h.clone() }.wants(&done));
        for bad in ["", "ftp://x/y", "http://", "https:// x", "file:///etc/passwd"] {
            assert!(Hook { url: bad.into(), ..h.clone() }.validate().is_err(), "{bad}");
        }
        assert!(Hook { on: vec!["boh".into()], ..h }.validate().is_err());
    }

    #[test]
    fn every_service_its_shape() {
        let e = ev(EventKind::Granted { client: "BANCO-1".into(), from: None });
        let b = |u: &str| body(&reqwest::Url::parse(u).unwrap(), "PC-SERVER", &e);
        let Body::Json(j) = b("http://ha.local:8123/api/webhook/x") else { panic!() };
        assert_eq!((j["event"].as_str(), j["client"].as_str(), j["server"].as_str()), (Some("granted"), Some("BANCO-1"), Some("PC-SERVER")));
        assert!(j["text"].as_str().unwrap().contains("DS620") && j.get("mine").is_none());
        let Body::Json(j) = b("https://discord.com/api/webhooks/1/x") else { panic!() };
        assert!(j["content"].is_string());
        let Body::Json(j) = b("https://api.telegram.org/botX/sendMessage?chat_id=-42") else { panic!() };
        assert_eq!(j["chat_id"], "-42");
        assert!(matches!(b("https://ntfy.sh/mio"), Body::Text(_)));
        assert!(matches!(b("https://notdiscord.com/x"), Body::Json(j) if j.get("content").is_none()));
    }
}
