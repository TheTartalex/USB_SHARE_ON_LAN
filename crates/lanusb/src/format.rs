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
        return lanusb_core::tr!("scollegato dal server", "unplugged from the server").into();
    }
    let st = &d.state;
    let mut parts = Vec::new();
    match &st.holder {
        Some(h) => {
            let mut s = lanusb_core::tr!(format!("in uso da {} da {}", h.client, dur(h.held_for)), format!("in use by {} for {}", h.client, dur(h.held_for)));
            if let Some(b) = &h.busy {
                s.push_str(&format!(" ({b})"));
            } else if h.idle_for.0 >= 10_000 {
                s.push_str(&lanusb_core::tr!(format!(" (fermo da {})", dur(h.idle_for)), format!(" (idle for {})", dur(h.idle_for))));
            }
            parts.push(s);
        }
        None if st.shared_busy => parts.push(lanusb_core::tr!("lavoro in corso", "job in progress").into()),
        None if d.mode == lanusb_core::model::Mode::Disabled => parts.push(lanusb_core::tr!("non condiviso", "not shared").into()),
        None => parts.push(lanusb_core::tr!("libero, sul server", "free, on the server").into()),
    }
    if !st.queue.is_empty() {
        let names: Vec<String> = st.queue.iter().map(|w| if w.urgent { lanusb_core::tr!(format!("{} (urgente)", w.client), format!("{} (urgent)", w.client)) } else { w.client.clone() }).collect();
        parts.push(lanusb_core::tr!(format!("in coda: {}", names.join(", ")), format!("queued: {}", names.join(", "))));
    }
    if st.shared_paused {
        parts.push(lanusb_core::tr!("coda di stampa in pausa", "print queue paused").into());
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
    let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Tipo: {} ({})", s(&p["kind_label"]), s(&p["kind_reason"])), format!("  Type: {} ({})", s(&p["kind_label"]), s(&p["kind_reason"]))));
    let protos: Vec<String> = p["protocol_labels"].as_array().into_iter().flatten().map(s).collect();
    let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Protocolli USB: {}", if protos.is_empty() { lanusb_core::tr!("non noti", "unknown").into() } else { protos.join(", ") }), format!("  USB protocols: {}", if protos.is_empty() { lanusb_core::tr!("non noti", "unknown").into() } else { protos.join(", ") })));
    for d in p["drivers"].as_array().into_iter().flatten() {
        let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Driver: {} · classe {} · servizio {}", s(&d["name"]), s(&d["class"]), s(&d["service"])), format!("  Driver: {} · class {} · service {}", s(&d["name"]), s(&d["class"]), s(&d["service"]))));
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
    let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Il sistema lo usa tramite: {}", if access.is_empty() { "nulla (manca il driver?)".into() } else { access.join(", ") }), format!("  The system uses it through: {}", if access.is_empty() { "nothing (driver missing?)".into() } else { access.join(", ") })));
    let r = &p["recommendation"];
    let methods: Vec<String> = r["autoshare"].as_array().into_iter().flatten().map(s).collect();
    let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Consigliato: {} — {}", s(&r["mode_label"]), s(&r["why"])), format!("  Recommended: {} — {}", s(&r["mode_label"]), s(&r["why"]))));
    if !methods.is_empty() {
        let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  AutoShare possibile: {}", methods.join(", ")), format!("  AutoShare possible: {}", methods.join(", "))));
    }
    let apps: Vec<String> = p["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| a["installed"].as_bool() == Some(true))
        .map(|a| format!("{}{}", s(&a["name"]), a["version"].as_str().map(|v| format!(" {v}")).unwrap_or_default()))
        .collect();
    let _ = writeln!(o, "{}", lanusb_core::tr!(format!("  Programmi installati sul server: {}", if apps.is_empty() { "nessuno del catalogo".into() } else { apps.join(", ") }), format!("  Programs installed on the server: {}", if apps.is_empty() { "none from the catalogue".into() } else { apps.join(", ") })));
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

/// Stato degli aggiornamenti, in italiano.
pub fn update_status(st: &lanusb_core::update::UpdateStatus) -> String {
    let mut out = String::new();
    let v = |v: Option<lanusb_core::update::Version>| v.map(|v| v.to_string()).unwrap_or_else(|| "-".into());
    out.push_str(&lanusb_core::tr!(format!("Versione installata: {}\n", v(st.current)), format!("Installed version: {}\n", v(st.current))));
    match (st.latest, st.current) {
        (Some(l), Some(c)) if l > c => out.push_str(&lanusb_core::tr!(format!("Disponibile: {l}{}\n", if st.waiting_for_user { lanusb_core::tr!(" (in attesa di conferma)", " (waiting for confirmation)") } else { "" }), format!("Available: {l}{}\n", if st.waiting_for_user { lanusb_core::tr!(" (in attesa di conferma)", " (waiting for confirmation)") } else { "" }))),
        _ => match st.official {
            Some(o) => out.push_str(&lanusb_core::tr!(format!("Versione di prova, più avanti dell'ultima ufficiale ({o})\n"), format!("Test version, ahead of the latest official one ({o})\n"))),
            None => out.push_str(lanusb_core::tr!("Aggiornato all'ultima versione\n", "Up to date\n")),
        },
    }
    if st.installing {
        out.push_str(lanusb_core::tr!("Installazione in corso…\n", "Installing…\n"));
    }
    if let Some(s) = &st.settings {
        out.push_str(&lanusb_core::tr!(format!(
            "Controllo automatico: {} · {} · ogni {} ore · {} · repository {}{}\n",
            if s.enabled { lanusb_core::tr!("attivo", "on") } else { lanusb_core::tr!("spento", "off") },
            match s.mode {
                lanusb_core::update::UpdateMode::Automatic => lanusb_core::tr!("installa da solo", "installs on its own"),
                lanusb_core::update::UpdateMode::Ask => lanusb_core::tr!("chiede prima", "asks first"),
            },
            s.check_every_hours,
            if s.only_when_idle { lanusb_core::tr!("solo a dispositivi liberi", "only to free devices") } else { lanusb_core::tr!("anche durante l'uso", "even while in use") },
            s.repo,
            if st.token_set { lanusb_core::tr!(" (token impostato)", " (token set)") } else { "" }
        ), format!(
            "Automatic check: {} · {} · every {} hours · {} · repository {}{}\n",
            if s.enabled { lanusb_core::tr!("attivo", "on") } else { lanusb_core::tr!("spento", "off") },
            match s.mode {
                lanusb_core::update::UpdateMode::Automatic => lanusb_core::tr!("installa da solo", "installs on its own"),
                lanusb_core::update::UpdateMode::Ask => lanusb_core::tr!("chiede prima", "asks first"),
            },
            s.check_every_hours,
            if s.only_when_idle { lanusb_core::tr!("solo a dispositivi liberi", "only to free devices") } else { lanusb_core::tr!("anche durante l'uso", "even while in use") },
            s.repo,
            if st.token_set { lanusb_core::tr!(" (token impostato)", " (token set)") } else { "" }
        )));
    }
    if !st.packages.is_empty() {
        let names: Vec<_> = st.packages.values().map(|(n, _)| n.as_str()).collect();
        out.push_str(&lanusb_core::tr!(format!("Pacchetti per i client: {}\n", names.join(", ")), format!("Packages for the clients: {}\n", names.join(", "))));
    }
    if let Some(t) = &st.last_check {
        out.push_str(&lanusb_core::tr!(format!("Ultimo controllo: {t}\n"), format!("Last check: {t}\n")));
    }
    if let Some(e) = &st.last_error {
        out.push_str(&lanusb_core::tr!(format!("Ultimo errore: {e}\n"), format!("Last error: {e}\n")));
    }
    out
}

/// Stato di un lavoro AutoShare, in breve.
pub fn job_state(j: &crate::jobs::JobView) -> String {
    use lanusb_core::autoshare::jobs::JobState;
    match &j.state {
        JobState::Queued => match j.position {
            Some(p) => lanusb_core::tr!(format!("in coda ({p}°)"), format!("queued (#{p})")),
            None => lanusb_core::tr!("in coda", "queued").into(),
        },
        JobState::WaitingConfirm => lanusb_core::tr!("tocca a lui: aspetta l'originale sullo scanner", "their turn: waiting for the original on the scanner").into(),
        JobState::Running => lanusb_core::tr!("in corso", "in progress").into(),
        JobState::Done => if j.has_result { lanusb_core::tr!("pronto da scaricare", "ready to download").into() } else { lanusb_core::tr!("fatto", "done").into() },
        JobState::Failed { error } => lanusb_core::tr!(format!("non riuscito: {error}"), format!("failed: {error}")),
        JobState::Cancelled => lanusb_core::tr!("annullato", "cancelled").into(),
    }
}

/// Misura leggibile: 512 B, 34 KB, 5.8 MB, 1.20 GB.
pub fn size(n: u64) -> String {
    let s = match n {
        0..1024 => format!("{n} B"),
        1024..1_048_576 => format!("{} KB", n / 1024),
        1_048_576..1_073_741_824 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.0),
    };
    lanusb_core::tr!(s.replace('.', ","), s)
}

/// Nome di file arrivato da un altro PC, sicuro da salvare qui: niente
/// cartelle, niente caratteri vietati su Windows.
pub fn safe_file_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() {
        "file".into()
    } else {
        s
    }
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
