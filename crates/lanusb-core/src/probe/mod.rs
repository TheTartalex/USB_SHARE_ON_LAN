//! Sonde di attività sulla postazione che usa un dispositivo.
//!
//! Il risultato combinato ([`ActivityReport`]) viene inviato al server a ogni
//! segno di vita e decide il passaggio automatico: "lavoro in corso" non si
//! interrompe, "in uso" protegge dall'inattività, nulla = inattivo.

mod camera;
mod process;

pub use camera::CameraInUseProbe;
pub use process::ProcessProbe;

use crate::arbiter::ActivityReport;
use crate::spooler::PrintSpooler;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProbeSample {
    pub busy: Option<String>,
    pub active: bool,
}

pub trait ActivityProbe: Send {
    fn sample(&mut self) -> ProbeSample;
}

/// Unisce le sonde: basta una "occupata" per essere occupati, e una "attiva"
/// per essere attivi. I motivi di occupazione vengono elencati insieme.
pub fn combine(samples: impl IntoIterator<Item = ProbeSample>) -> ActivityReport {
    let mut reasons: Vec<String> = Vec::new();
    let mut active = false;
    for s in samples {
        active |= s.active;
        if let Some(b) = s.busy {
            if !reasons.contains(&b) {
                reasons.push(b);
            }
        }
    }
    let busy = (!reasons.is_empty()).then(|| reasons.join(", "));
    ActivityReport { active: active || busy.is_some(), busy }
}

/// Insieme di sonde per un dispositivo.
#[derive(Default)]
pub struct ProbeSet {
    probes: Vec<Box<dyn ActivityProbe>>,
}

impl ProbeSet {
    pub fn push(&mut self, p: impl ActivityProbe + 'static) {
        self.probes.push(Box::new(p));
    }
    pub fn is_empty(&self) -> bool {
        self.probes.is_empty()
    }
    pub fn report(&mut self) -> ActivityReport {
        combine(self.probes.iter_mut().map(|p| p.sample()))
    }
}

/// Coda di stampa con lavori = lavoro in corso.
pub struct PrintQueueProbe {
    pub queue: String,
    pub spooler: Box<dyn PrintSpooler>,
}

impl ActivityProbe for PrintQueueProbe {
    fn sample(&mut self) -> ProbeSample {
        match self.spooler.job_count(&self.queue) {
            Ok(0) | Err(_) => ProbeSample::default(),
            Ok(1) => ProbeSample { busy: Some(crate::tr!("1 stampa in coda", "1 print queued").into()), active: true },
            Ok(n) => ProbeSample { busy: Some(crate::tr!(format!("{n} stampe in coda"), format!("{n} prints queued"))), active: true },
        }
    }
}

/// Interruttore manuale "Sto usando il dispositivo" (dall'interfaccia).
#[derive(Clone, Default)]
pub struct ManualProbe(pub Arc<AtomicBool>);

impl ActivityProbe for ManualProbe {
    fn sample(&mut self) -> ProbeSample {
        if self.0.load(Ordering::Relaxed) {
            ProbeSample { busy: Some(crate::tr!("in uso (indicato a mano)", "in use (marked by hand)").into()), active: true }
        } else {
            ProbeSample::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_samples() {
        let r = combine([
            ProbeSample { busy: None, active: true },
            ProbeSample { busy: Some("video attivo".into()), active: true },
            ProbeSample { busy: Some("video attivo".into()), active: false },
            ProbeSample { busy: Some("2 stampe in coda".into()), active: false },
        ]);
        assert_eq!(r.busy.as_deref(), Some("video attivo, 2 stampe in coda"));
        assert!(r.active);
        assert_eq!(combine([]), ActivityReport::default());
    }

    #[test]
    fn manual_probe() {
        let m = ManualProbe::default();
        let mut set = ProbeSet::default();
        set.push(m.clone());
        assert_eq!(set.report().busy, None);
        m.0.store(true, Ordering::Relaxed);
        assert!(set.report().busy.is_some());
    }
}
