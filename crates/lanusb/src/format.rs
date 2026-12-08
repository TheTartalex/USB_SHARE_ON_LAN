//! Formattazione leggibile in italiano.

use lanusb_core::api::DeviceView;
use lanusb_core::time::Dur;

pub fn dur(d: Dur) -> String {
    let s = d.0 / 1000;
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 if s.is_multiple_of(60) => format!("{} min", s / 60),
        60..=3599 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

pub fn device_status(d: &DeviceView) -> String {
    if !d.online {
        return "scollegato dal server".into();
    }
    let st = &d.state;
    let mut parts = Vec::new();
    match &st.holder {
        Some(h) => {
            let mut s = format!("in uso da {} da {}", h.client, dur(h.held_for));
            if let Some(b) = &h.busy {
                s.push_str(&format!(" ({b})"));
            } else if h.idle_for.0 >= 10_000 {
                s.push_str(&format!(" (fermo da {})", dur(h.idle_for)));
            }
            parts.push(s);
        }
        None if st.shared_busy => parts.push("lavoro in corso".into()),
        None => parts.push("libero".into()),
    }
    if !st.queue.is_empty() {
        let names: Vec<String> = st.queue.iter().map(|w| if w.urgent { format!("{} (urgente)", w.client) } else { w.client.clone() }).collect();
        parts.push(format!("in coda: {}", names.join(", ")));
    }
    if st.shared_paused {
        parts.push("coda di stampa in pausa".into());
    }
    parts.join(" · ")
}

/// Profilo di riconoscimento in testo leggibile.
pub fn profile(p: &serde_json::Value) -> String {
    use std::fmt::Write;
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    let mut o = String::new();
    let vendor = p["vendor"].as_str().map(|v| format!("{v} · ")).unwrap_or_default();
    let _ = writeln!(o, "{vendor}{}", s(&p["model"]));
    let _ = writeln!(o, "  Tipo: {} ({})", s(&p["kind_label"]), s(&p["kind_reason"]));
    let protos: Vec<String> = p["protocol_labels"].as_array().into_iter().flatten().map(s).collect();
    let _ = writeln!(o, "  Protocolli USB: {}", if protos.is_empty() { "non noti".into() } else { protos.join(", ") });
    for d in p["drivers"].as_array().into_iter().flatten() {
        let _ = writeln!(o, "  Driver: {} · classe {} · servizio {}", s(&d["name"]), s(&d["class"]), s(&d["service"]));
    }
    let access: Vec<String> = p["access"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let extra = ["name", "device", "service"].iter().find_map(|k| a[*k].as_str()).map(|x| format!(" «{x}»")).unwrap_or_default();
            format!("{}{extra}", s(&a["via"]))
        })
        .collect();
    let _ = writeln!(o, "  Il sistema lo usa tramite: {}", if access.is_empty() { "nulla (manca il driver?)".into() } else { access.join(", ") });
    let r = &p["recommendation"];
    let methods: Vec<String> = r["autoshare"].as_array().into_iter().flatten().map(s).collect();
    let _ = writeln!(o, "  Consigliato: {} — {}", s(&r["mode_label"]), s(&r["why"]));
    if !methods.is_empty() {
        let _ = writeln!(o, "  AutoShare possibile: {}", methods.join(", "));
    }
    let apps: Vec<String> = p["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["installed"].as_bool() == Some(true))
        .map(|a| format!("{}{}", s(&a["name"]), a["version"].as_str().map(|v| format!(" {v}")).unwrap_or_default()))
        .collect();
    let _ = writeln!(o, "  Programmi installati sul principale: {}", if apps.is_empty() { "nessuno del catalogo".into() } else { apps.join(", ") });
    for w in p["warnings"].as_array().into_iter().flatten() {
        let _ = writeln!(o, "  ⚠ {}", s(w));
    }
    o
}

/// Processi che indicano "in uso" secondo il catalogo (programmi principali
/// e di manutenzione: residenti e generici esclusi).
pub fn busy_patterns(p: &serde_json::Value) -> Vec<String> {
    p["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| matches!(a["role"].as_str(), Some("main" | "maintenance")))
        .flat_map(|a| a["processes"].as_array().cloned().unwrap_or_default())
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(dur(Dur::secs(5)), "5 s");
        assert_eq!(dur(Dur::secs(120)), "2 min");
        assert_eq!(dur(Dur::secs(125)), "2 min 5 s");
        assert_eq!(dur(Dur::secs(3720)), "1 h 2 min");
    }
}
