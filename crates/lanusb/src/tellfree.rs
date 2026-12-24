//! «Avvisami quando si libera» (dalla 0.4.5): una notifica, una volta sola,
//! quando nessuno usa più il dispositivo o quando torna collegato al server.
//! Al contrario della coda non lo prende: decide chi legge l'avviso.

use crate::events::{Event, EventKind};
use crate::notify::{Note, NoteAction};
use lanusb_core::tr;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Dopo un giorno la richiesta non interessa più.
const KEEP: u64 = 86_400;

fn file() -> PathBuf {
    crate::gui::user_dir().join("tell-free.json")
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Dispositivo → quando è stato chiesto.
fn load_from(p: &Path, now: u64) -> BTreeMap<String, u64> {
    let mut v: BTreeMap<String, u64> = std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.retain(|_, at| now < at.saturating_add(KEEP));
    v
}

fn set_in(p: &Path, key: &str, on: bool, now: u64) -> std::io::Result<bool> {
    let mut v = load_from(p, now);
    let had = if on { v.insert(key.into(), now).is_some() } else { v.remove(key).is_some() };
    if on || had {
        lanusb_core::fsutil::write_atomic(p, &serde_json::to_vec(&v).unwrap_or_default())?;
    }
    Ok(had)
}

pub fn set(key: &str, on: bool) -> std::io::Result<bool> {
    set_in(&file(), key, on, now())
}

pub fn list() -> Vec<String> {
    load_from(&file(), now()).into_keys().collect()
}

/// L'avvenimento può aver liberato un dispositivo che qualcuno qui aspetta.
fn may_free(e: &Event) -> bool {
    matches!(e.kind, EventKind::Revoked { .. } | EventKind::Plugged)
}

/// Guarda l'avvenimento; se il dispositivo è davvero libero avvisa.
pub fn seen(e: &Event, api: &crate::client::ApiClient, server: &str) {
    if !may_free(e) || !list().contains(&e.device) {
        return;
    }
    let (api, key, server) = (api.clone(), e.device.clone(), server.to_string());
    tokio::spawn(async move {
        // Chi era in coda lo prende subito: in quel caso si aspetta ancora.
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let Ok(devices) = api.devices().await else { return };
        let Some(d) = devices.into_iter().find(|d| d.key.0 == key) else { return };
        if !d.online || d.closed || d.state.holder.is_some() || !d.state.queue.is_empty() {
            return;
        }
        if set(&key, false).unwrap_or(false) {
            crate::notify::show(Note {
                title: tr!(format!("{} è libero", d.name), format!("{} is free", d.name)),
                body: tr!("Ora puoi usarlo. L'avviso valeva una volta sola.", "You can use it now. This alert was for one time only.").into(),
                actions: vec![NoteAction { label: tr!("Apri", "Open").into(), url: crate::notify::url("open", &[("page", "dispositivi"), ("server", &server)]) }],
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_once_and_forgotten_after_a_day() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.json");
        assert!(!set_in(&p, "k1", true, 1000).unwrap());
        assert!(!set_in(&p, "k2", true, 2000).unwrap());
        assert_eq!(load_from(&p, 2000).len(), 2);
        assert!(set_in(&p, "k1", false, 2000).unwrap(), "la prima volta avvisa");
        assert!(!set_in(&p, "k1", false, 2000).unwrap(), "la seconda no");
        assert!(load_from(&p, 2000 + KEEP).is_empty());
        std::fs::write(&p, "rovinato").unwrap();
        assert!(load_from(&p, 0).is_empty());
    }

    #[test]
    fn only_when_it_may_be_free() {
        let e = |kind| Event { id: 1, at: 0, device: "k".into(), device_name: "V700".into(), kind, mine: false };
        assert!(may_free(&e(EventKind::Plugged)));
        assert!(!may_free(&e(EventKind::Granted { client: "a".into(), from: None })) && !may_free(&e(EventKind::Unplugged)));
    }
}
