//! **Statistiche d'uso** del server (dalla 0.4.4): per ogni giorno,
//! dispositivo e PC, quante volte e quanto a lungo un dispositivo è stato
//! preso in USB fisico, quante stampe e scansioni AutoShare sono state fatte
//! e quante sono fallite. Solo numeri, sul disco del server, per 400 giorni.

use crate::events::EventKind;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

const KEEP_DAYS: usize = 400;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Count {
    /// Volte che è stato preso in USB fisico e secondi in tutto.
    pub uses: u32,
    pub secs: u64,
    pub prints: u32,
    pub scans: u32,
    pub failed: u32,
}

/// Giorno → dispositivo → PC → conteggi.
type Days = BTreeMap<String, BTreeMap<String, BTreeMap<String, Count>>>;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    names: BTreeMap<String, String>,
    days: Days,
}

/// Una riga delle statistiche.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub day: String,
    pub key: String,
    pub device: String,
    pub client: String,
    #[serde(flatten)]
    pub count: Count,
}

#[derive(Default)]
pub struct Usage {
    path: Option<PathBuf>,
    book: Mutex<Book>,
    /// Dispositivo → chi lo ha adesso e da quando (millisecondi dal 1970).
    open: Mutex<HashMap<String, (String, u64)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Usage {
    pub fn open(path: PathBuf) -> Self {
        let book = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path: Some(path), book: Mutex::new(book), open: Mutex::default() }
    }

    fn add(&self, day: &str, key: &str, name: &str, client: &str, f: impl FnOnce(&mut Count)) {
        let mut b = lock(&self.book);
        if !name.is_empty() {
            b.names.insert(key.into(), name.into());
        }
        f(b.days.entry(day.into()).or_default().entry(key.into()).or_default().entry(client.into()).or_default());
        while b.days.len() > KEEP_DAYS {
            b.days.pop_first();
        }
        if let Some(p) = &self.path {
            let _ = lanusb_core::fsutil::write_atomic(p, &serde_json::to_vec(&*b).unwrap_or_default());
        }
    }

    /// Un avvenimento del server. `day`: giorno locale; `at`: millisecondi.
    pub fn note(&self, day: &str, at: u64, key: &str, name: &str, kind: &EventKind) {
        match kind {
            EventKind::Granted { client, .. } => {
                let before = lock(&self.open).insert(key.into(), (client.clone(), at));
                if let Some((c, from)) = before {
                    self.add(day, key, name, &c, |n| n.secs += at.saturating_sub(from) / 1000);
                }
                self.add(day, key, name, client, |n| n.uses += 1);
            }
            EventKind::Revoked { .. } => {
                let had = lock(&self.open).remove(key);
                if let Some((c, from)) = had {
                    self.add(day, key, name, &c, |n| n.secs += at.saturating_sub(from) / 1000);
                }
            }
            EventKind::JobDone { client, scan: true, .. } => self.add(day, key, name, client, |n| n.scans += 1),
            EventKind::JobDone { client, job, title, .. } if !job.starts_with("bt-") => {
                // «foto.jpg ×3»: tre stampe.
                let copies = title.rsplit_once('×').and_then(|(_, n)| n.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 999);
                self.add(day, key, name, client, |n| n.prints += copies);
            }
            EventKind::JobFailed { client, .. } => self.add(day, key, name, client, |n| n.failed += 1),
            _ => {}
        }
    }

    /// Righe da `from` (giorno, compreso) in poi; gli usi ancora in corso
    /// contano fino a adesso.
    pub fn rows(&self, from: &str, today: &str, now: u64) -> Vec<Row> {
        let b = lock(&self.book);
        let mut days: Days = b.days.range(from.to_string()..).map(|(d, v)| (d.clone(), v.clone())).collect();
        for (key, (client, since)) in lock(&self.open).iter() {
            days.entry(today.into()).or_default().entry(key.clone()).or_default().entry(client.clone()).or_default().secs += now.saturating_sub(*since) / 1000;
        }
        let mut out = Vec::new();
        for (day, devs) in days {
            for (key, clients) in devs {
                for (client, count) in clients {
                    out.push(Row { day: day.clone(), device: b.names.get(&key).cloned().unwrap_or_else(|| key.clone()), key: key.clone(), client, count });
                }
            }
        }
        out
    }
}

/// Il giorno `back` giorni prima di `today` («2026-12-23»).
pub fn days_before(today: &str, back: u32) -> String {
    let n = |a: usize, b: usize| today.get(a..b)?.parse::<u32>().ok();
    let d = (|| time::Date::from_calendar_date(n(0, 4)? as i32, time::Month::try_from(n(5, 7)? as u8).ok()?, n(8, 10)? as u8).ok())();
    d.map(|d| d.saturating_sub(time::Duration::days(i64::from(back)))).map(|d| format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())).unwrap_or_else(|| today.into())
}

pub fn today() -> String {
    crate::logfile::local_now().chars().take(10).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanusb_core::arbiter::RevokeReason;

    #[test]
    fn counts_and_survives_a_restart() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("uso.json");
        let u = Usage::open(p.clone());
        let g = |c: &str| EventKind::Granted { client: c.into(), from: None };
        u.note("2026-12-22", 0, "k", "V700", &g("BANCO-1"));
        u.note("2026-12-22", 60_000, "k", "V700", &EventKind::Revoked { client: "BANCO-1".into(), reason: RevokeReason::Released });
        // Passaggio diretto: il tempo va a chi lo aveva prima.
        u.note("2026-12-23", 100_000, "k", "V700", &g("BANCO-1"));
        u.note("2026-12-23", 130_000, "k", "V700", &g("RECEPTION"));
        u.note("2026-12-23", 0, "p", "DS620", &EventKind::JobDone { client: "BANCO-1".into(), job: "1".into(), title: "a.jpg ×3".into(), scan: false });
        u.note("2026-12-23", 0, "p", "DS620", &EventKind::JobFailed { client: "BANCO-1".into(), job: "1".into(), title: "a".into(), error: "x".into() });
        let find = |r: &[Row], day: &str, key: &str, c: &str| r.iter().find(|x| x.day == day && x.key == key && x.client == c).map(|x| x.count.clone());
        let r = u.rows("2026-12-01", "2026-12-23", 190_000);
        assert_eq!(find(&r, "2026-12-22", "k", "BANCO-1"), Some(Count { uses: 1, secs: 60, ..Count::default() }));
        assert_eq!(find(&r, "2026-12-23", "k", "BANCO-1").unwrap().secs, 30);
        assert_eq!(find(&r, "2026-12-23", "k", "RECEPTION"), Some(Count { uses: 1, secs: 60, ..Count::default() }));
        assert_eq!(find(&r, "2026-12-23", "p", "BANCO-1"), Some(Count { prints: 3, failed: 1, ..Count::default() }));
        assert_eq!(u.rows("2026-12-23", "2026-12-23", 0).iter().filter(|r| r.day == "2026-12-22").count(), 0);
        let u = Usage::open(p);
        assert_eq!(find(&u.rows("2026-01-01", "2026-12-24", 0), "2026-12-22", "k", "BANCO-1").unwrap().secs, 60);
        assert_eq!(u.rows("2026-01-01", "2026-12-24", 0)[0].device, "V700");
        assert_eq!(days_before("2026-03-01", 1), "2026-02-28");
        assert_eq!(days_before("rotto", 1), "rotto");
    }
}
