//! Programmi aperti: se uno dei programmi indicati nelle impostazioni del
//! dispositivo è aperto (es. Epson Scan 2, Hot Folder DNP, software
//! Futudent), il dispositivo è "in uso".

use super::{ActivityProbe, ProbeSample};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};

pub struct ProcessProbe {
    names: Vec<String>,
    sys: System,
}

impl ProcessProbe {
    pub fn new(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self { names: names.into_iter().map(|n| normalize(&n.into())).collect(), sys: System::new() }
    }

    pub fn running(&mut self) -> Vec<String> {
        self.sys.refresh_processes_specifics(ProcessesToUpdate::All, true, ProcessRefreshKind::nothing());
        let mut found: Vec<String> = self
            .sys
            .processes()
            .values()
            .map(|p| normalize(&p.name().to_string_lossy()))
            .filter(|n| self.names.iter().any(|pat| crate::catalog::glob_match(pat, n)))
            .collect();
        found.sort();
        found.dedup();
        found
    }
}

/// Confronto senza maiuscole e senza ".exe".
fn normalize(name: &str) -> String {
    let n = name.trim().to_lowercase();
    n.strip_suffix(".exe").map(String::from).unwrap_or(n)
}

impl ActivityProbe for ProcessProbe {
    fn sample(&mut self) -> ProbeSample {
        if self.names.is_empty() {
            return ProbeSample::default();
        }
        ProbeSample { busy: None, active: !self.running().is_empty() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization() {
        assert_eq!(normalize("EpsonScan2.EXE"), "epsonscan2");
        assert_eq!(normalize(" cargo "), "cargo");
    }

    #[test]
    fn finds_own_process() {
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().into_owned();
        // Il nome del processo può essere troncato (15 caratteri su Linux).
        let keep = if cfg!(target_os = "linux") { 15 } else { usize::MAX };
        let short: String = name.chars().take(keep).collect();
        let mut p = ProcessProbe::new([short.clone()]);
        assert!(p.sample().active);
        let mut glob = ProcessProbe::new([format!("{}*", &short[..short.len().min(6)])]);
        assert!(glob.sample().active);
        let mut none = ProcessProbe::new(["programma-che-non-esiste"]);
        assert!(!none.sample().active);
    }
}
