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
