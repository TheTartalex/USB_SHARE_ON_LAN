//! **Avvenimenti** del principale: chi ha preso un dispositivo, chi lo ha
//! ceduto, chi lo chiede, lavori AutoShare finiti.
//!
//! Il principale ne tiene gli ultimi in memoria; le postazioni li leggono
//! (attesa lunga su `/api/v1/events`) per due cose:
//! * la striscia "Attività recente" della finestra;
//! * le **notifiche di sistema** per gli avvenimenti che le riguardano
//!   (lavoro finito, scansione che aspetta l'originale…).
//!
//! Gli avvenimenti viaggiano come dati, non come frasi: ogni postazione li
//! scrive nella propria lingua.

use lanusb_core::arbiter::RevokeReason;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

/// Quanti avvenimenti tiene il principale.
const KEEP: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: u64,
    /// Millisecondi dal 1970 (ora del principale).
    pub at: u64,
    pub device: String,
    pub device_name: String,
    #[serde(flatten)]
    pub kind: EventKind,
    /// Riguarda chi legge (calcolato dal principale per ogni postazione).
    #[serde(default)]
    pub mine: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum EventKind {
    /// `from`: chi lo aveva prima (passaggio).
    Granted { client: String, from: Option<String> },
    Revoked { client: String, reason: RevokeReason },
    HandoffRequested { client: String, to: String },
    JobWaitingConfirm { client: String, job: String, title: String },
    JobDone { client: String, job: String, title: String, scan: bool },
    JobFailed { client: String, job: String, title: String, error: String },
    /// La stampante segnala un problema (carta finita, consumabile...).
    /// `client`: chi ha stampato per ultimo, se si sa.
    PrinterAlert { client: String, reason: String, text: String },
    /// Dispositivo collegato al server, o staccato (dalla 0.4.4).
    Plugged,
    Unplugged,
    /// Qualcosa si è mosso davanti alla webcam (dalla 0.4.4). `client`: chi
    /// ha acceso la registrazione.
    Motion { client: String },
    /// Un cliente ha mandato (`chosen`: ha scelto) delle foto dal telefono
    /// (dalla 0.4.4). `client`: il PC che ha preparato il collegamento.
    Guest { client: String, name: String, count: u32, chosen: bool },
    /// Il server raccoglie i log di tutti i PC (dalla 0.4.3): l'agente
    /// risponde con i suoi (vedi [`crate::logpack`]).
    LogRequest { pack: String },
    /// Avvenimento di un principale più nuovo: si ignora (le postazioni non
    /// smettono di leggere gli altri).
    #[serde(other)]
    Other,
}

impl EventKind {
    /// La postazione a cui l'avvenimento interessa di più.
    pub fn client(&self) -> &str {
        match self {
            EventKind::Granted { client, .. }
            | EventKind::Revoked { client, .. }
            | EventKind::HandoffRequested { client, .. }
            | EventKind::JobWaitingConfirm { client, .. }
            | EventKind::JobDone { client, .. }
            | EventKind::JobFailed { client, .. }
            | EventKind::Motion { client }
            | EventKind::Guest { client, .. }
            | EventKind::PrinterAlert { client, .. } => client,
            EventKind::Plugged | EventKind::Unplugged | EventKind::LogRequest { .. } | EventKind::Other => "",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct EventPage {
    pub events: Vec<Event>,
    /// Ultimo identificativo dato (da ripassare come `since`).
    pub last: u64,
}

#[derive(Default)]
pub struct EventLog {
    inner: Mutex<(u64, VecDeque<Event>)>,
    changed: tokio::sync::Notify,
    /// Statistiche d'uso, alimentate dagli stessi avvenimenti.
    pub usage: crate::usage::Usage,
}

impl EventLog {
    pub fn with_usage(path: std::path::PathBuf) -> Self {
        Self { usage: crate::usage::Usage::open(path), ..Self::default() }
    }

    pub fn push(&self, device: &str, device_name: &str, kind: EventKind) {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        {
            let mut g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // Rilascio e nuova assegnazione arrivano in due momenti: se lo
            // stesso dispositivo è stato appena lasciato, è un passaggio.
            let kind = match kind {
                EventKind::Granted { client, from: None } => {
                    let from = g.1.iter().rev().take_while(|e| at.saturating_sub(e.at) <= 15_000).find(|e| e.device == device).and_then(|e| match &e.kind {
                        EventKind::Revoked { client: c, .. } if !c.eq_ignore_ascii_case(&client) => Some(c.clone()),
                        _ => None,
                    });
                    EventKind::Granted { client, from }
                }
                k => k,
            };
            g.0 += 1;
            let id = g.0;
            let ev = Event { id, at, device: device.into(), device_name: device_name.into(), kind, mine: false };
            tracing::info!("evento: {} [{device}]", describe(&ev));
            self.usage.note(&crate::usage::today(), at, device, device_name, &ev.kind);
            g.1.push_back(ev);
            while g.1.len() > KEEP {
                g.1.pop_front();
            }
        }
        self.changed.notify_waiters();
    }

    /// Avvenimenti dopo `since`; con `wait` aspetta che ne arrivi almeno uno.
    /// `since` più grande dell'ultimo (principale riavviato): si riparte da 0.
    pub async fn since(&self, since: u64, wait: Duration, me: Option<&str>) -> EventPage {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.changed.notified();
            {
                let g = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let since = if since > g.0 { 0 } else { since };
                let events: Vec<Event> = g
                    .1
                    .iter()
                    .filter(|e| e.id > since)
                    .cloned()
                    .map(|mut e| {
                        e.mine = me.is_some_and(|m| e.kind.client().eq_ignore_ascii_case(m));
                        e
                    })
                    .collect();
                if !events.is_empty() || wait.is_zero() {
                    return EventPage { events, last: g.0 };
                }
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                let last = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0;
                return EventPage { events: vec![], last };
            }
        }
    }
}

/// Riga breve per la cronologia ("V700 passato da Banco-1 a Ritocco-2").
pub fn describe(e: &Event) -> String {
    let d = &e.device_name;
    match &e.kind {
        EventKind::Granted { client, from: Some(f) } => tr!(format!("{d} passato da {f} a {client}"), format!("{d} passed from {f} to {client}")),
        EventKind::Granted { client, from: None } => tr!(format!("{d} preso da {client}"), format!("{d} taken by {client}")),
        EventKind::Revoked { client, reason: RevokeReason::Released } => tr!(format!("{d} rilasciato da {client}"), format!("{d} released by {client}")),
        EventKind::Revoked { client, reason } => tr!(format!("{d} tolto a {client} ({})", reason.label_it()), format!("{d} taken from {client} ({})", reason.label_it())),
        EventKind::HandoffRequested { client, to } => tr!(format!("{to} chiede {d} a {client}"), format!("{to} asks {client} for {d}")),
        EventKind::JobWaitingConfirm { client, title, .. } => tr!(format!("{d}: «{title}» di {client} aspetta l'originale"), format!("{d}: “{title}” from {client} waits for the original")),
        EventKind::JobDone { client, title, .. } => tr!(format!("{d}: «{title}» di {client} completato"), format!("{d}: “{title}” from {client} done")),
        EventKind::JobFailed { client, title, error, .. } => tr!(format!("{d}: «{title}» di {client} non riuscito: {error}"), format!("{d}: “{title}” from {client} failed: {error}")),
        EventKind::PrinterAlert { text, .. } => format!("{d}: {text}"),
        EventKind::Plugged => tr!(format!("{d} collegato al server"), format!("{d} plugged into the server")),
        EventKind::Unplugged => tr!(format!("{d} staccato dal server"), format!("{d} unplugged from the server")),
        EventKind::Motion { .. } => tr!(format!("{d}: qualcosa si è mosso"), format!("{d}: something moved")),
        EventKind::Guest { name, count, chosen, .. } => guest_text(name, *count, *chosen),
        EventKind::LogRequest { .. } => tr!("raccolta dei log", "log collection").into(),
        EventKind::Other => d.clone(),
    }
}

fn guest_text(name: &str, n: u32, chosen: bool) -> String {
    let who = if name.is_empty() { tr!("Un cliente", "A customer") } else { name };
    match (chosen, n) {
        (true, 1) => tr!(format!("{who} ha scelto una foto"), format!("{who} chose one photo")),
        (true, _) => tr!(format!("{who} ha scelto {n} foto"), format!("{who} chose {n} photos")),
        (false, 1) => tr!(format!("{who} ha mandato un file"), format!("{who} sent one file")),
        (false, _) => tr!(format!("{who} ha mandato {n} file"), format!("{who} sent {n} files")),
    }
}

/// Notifica per la postazione a cui l'avvenimento interessa. Gli
/// avvenimenti dell'uso in USB fisico li notifica già il comando `use`
/// (ha la sessione per i pulsanti "Cedi ora" e "Mi serve ancora").
pub fn notification(e: &Event, server: &str) -> Option<crate::notify::Note> {
    use crate::notify::{Note, NoteAction};
    if !e.mine {
        return None;
    }
    let d = &e.device_name;
    let open_jobs = NoteAction { label: tr!("Apri", "Open").into(), url: crate::notify::url("open", &[("page", "attivita"), ("server", server)]) };
    Some(match &e.kind {
        EventKind::JobWaitingConfirm { title, .. } => Note {
            title: tr!(format!("Tocca a te su {d}"), format!("Your turn on {d}")),
            body: tr!(format!("«{title}»: metti l'originale sullo scanner e conferma in LanUSB."), format!("“{title}”: place the original on the scanner and confirm in LanUSB.")),
            actions: vec![open_jobs],
        },
        EventKind::JobDone { title, scan: true, .. } => Note {
            title: tr!(format!("Scansione pronta su {d}"), format!("Scan ready on {d}")),
            body: tr!(format!("«{title}» è pronta da scaricare."), format!("“{title}” is ready to download.")),
            actions: vec![open_jobs],
        },
        EventKind::JobDone { title, job, scan: false, .. } if job.starts_with("bt-") => Note {
            title: tr!("File inviato via Bluetooth", "File sent over Bluetooth").into(),
            body: tr!(format!("«{title}»"), format!("“{title}”")),
            actions: vec![],
        },
        EventKind::JobFailed { title, job, error, .. } if job.starts_with("bt-") => Note {
            title: tr!("Invio Bluetooth non riuscito", "Bluetooth send failed").into(),
            body: tr!(format!("«{title}»: {error}"), format!("“{title}”: {error}")),
            actions: vec![],
        },
        EventKind::JobDone { title, scan: false, .. } => Note {
            title: tr!(format!("Stampa completata su {d}"), format!("Print completed on {d}")),
            body: tr!(format!("«{title}»"), format!("“{title}”")),
            actions: vec![],
        },
        EventKind::Guest { name, count, chosen, .. } => Note {
            title: guest_text(name, *count, *chosen),
            body: tr!(format!("«{d}»"), format!("“{d}”")),
            actions: vec![NoteAction { label: tr!("Apri", "Open").into(), url: crate::notify::url("open", &[("page", if *chosen { "lanchoice" } else { "clienti" }), ("server", server)]) }],
        },
        EventKind::Motion { .. } => Note {
            title: tr!(format!("Movimento davanti a {d}"), format!("Movement in front of {d}")),
            body: tr!("La registrazione è partita da sola sul server.", "Recording has started by itself on the server.").into(),
            actions: vec![],
        },
        EventKind::PrinterAlert { text, .. } => Note {
            title: format!("{d}: {text}"),
            body: tr!("La stampante del server chiede attenzione: le stampe aspettano.", "The server's printer needs attention: prints are waiting.").into(),
            actions: vec![open_jobs],
        },
        EventKind::JobFailed { title, error, .. } => Note {
            title: tr!(format!("Lavoro non riuscito su {d}"), format!("Job failed on {d}")),
            body: tr!(format!("«{title}»: {error}"), format!("“{title}”: {error}")),
            actions: vec![open_jobs],
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn waits_and_marks_mine() {
        let log = std::sync::Arc::new(EventLog::default());
        let page = log.since(0, Duration::ZERO, None).await;
        assert!(page.events.is_empty());
        let l2 = log.clone();
        let waiter = tokio::spawn(async move { l2.since(0, Duration::from_secs(5), Some("banco-1")).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        log.push("k", "V700", EventKind::Granted { client: "Banco-1".into(), from: Some("Ritocco-2".into()) });
        let page = waiter.await.unwrap();
        assert_eq!(page.events.len(), 1);
        assert!(page.events[0].mine);
        assert_eq!(page.last, 1);
        // Principale riavviato: `since` oltre l'ultimo riparte da capo.
        assert_eq!(log.since(99, Duration::ZERO, None).await.events.len(), 1);
        // Serializzazione piatta.
        let j = serde_json::to_value(&page.events[0]).unwrap();
        assert_eq!(j["event"], "granted");
        let other: Event = serde_json::from_str(r#"{"id":1,"at":0,"device":"k","device_name":"X","event":"del_futuro","campo":3}"#).unwrap();
        assert_eq!(other.kind, EventKind::Other);
        assert_eq!(j["from"], "Ritocco-2");
    }

    #[tokio::test]
    async fn release_then_grant_is_a_handover() {
        let log = EventLog::default();
        log.push("k", "V700", EventKind::Revoked { client: "Banco-1".into(), reason: RevokeReason::Released });
        log.push("other", "DS620", EventKind::Granted { client: "X".into(), from: None });
        log.push("k", "V700", EventKind::Granted { client: "Reception".into(), from: None });
        let p = log.since(0, Duration::ZERO, Some("Reception")).await;
        assert_eq!(p.events[1].kind, EventKind::Granted { client: "X".into(), from: None });
        assert_eq!(p.events[2].kind, EventKind::Granted { client: "Reception".into(), from: Some("Banco-1".into()) });
        assert!(describe(&p.events[2]).contains("Banco-1"));
        // Notifiche solo per i lavori della postazione.
        assert!(notification(&p.events[2], "h").is_none());
        log.push("k", "V700", EventKind::JobDone { client: "Reception".into(), job: "j".into(), title: "Scansione".into(), scan: true });
        let p = log.since(3, Duration::ZERO, Some("reception")).await;
        let n = notification(&p.events[0], "pc:7340").unwrap();
        assert!(n.actions[0].url.starts_with("lanusb://open?page=attivita&server=pc%3A7340"));
        let p = log.since(3, Duration::ZERO, Some("Banco-1")).await;
        assert!(notification(&p.events[0], "pc:7340").is_none());
    }

    #[test]
    fn keeps_the_last_ones() {
        let log = EventLog::default();
        for i in 0..(KEEP + 10) {
            log.push("k", "D", EventKind::Revoked { client: format!("c{i}"), reason: RevokeReason::Released });
        }
        let g = log.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        assert_eq!(g.1.len(), KEEP);
        assert_eq!(g.1.front().unwrap().id, 11);
    }
}
