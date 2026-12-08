//! AutoShare: il PC "principale" tiene il dispositivo e lo offre a più
//! postazioni insieme, con un servizio su misura per ogni tipo.
//! Progetto completo: `docs/AUTOSHARE.md`.

pub mod input;
pub mod jobs;
pub mod print;
pub mod remoteapp;
pub mod scan;

use crate::model::DeviceKind;
use serde::{Deserialize, Serialize};

/// Sistema operativo del principale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostOs {
    Windows,
    Linux,
    MacOs,
}

impl HostOs {
    pub fn current() -> Self {
        if cfg!(windows) {
            HostOs::Windows
        } else if cfg!(target_os = "macos") {
            HostOs::MacOs
        } else {
            HostOs::Linux
        }
    }
}

/// Stato di sviluppo di una funzione AutoShare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    /// Disponibile in questa versione.
    Ready,
    /// Prevista, non ancora disponibile (indicata la fase del piano).
    Planned,
    /// Non prevista per questo tipo di dispositivo.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Support {
    pub availability: Availability,
    /// Tecnologia usata sul principale.
    pub method: &'static str,
    /// Cosa fa, in breve, per l'interfaccia.
    pub summary: &'static str,
}

/// Cosa offre AutoShare per un tipo di dispositivo su un dato principale.
pub fn support(kind: DeviceKind, os: HostOs) -> Support {
    use Availability::*;
    use DeviceKind::*;
    use HostOs::*;
    let s = |availability, method, summary| Support { availability, method, summary };
    match (kind, os) {
        (Scanner, Windows) => s(Ready, "WIA", "scansioni in coda dalle postazioni, risultato inviato a chi le chiede"),
        (Scanner, Linux | MacOs) => s(Ready, "SANE", "scansioni in coda dalle postazioni, risultato inviato a chi le chiede"),
        (Printer, Linux | MacOs) => s(Ready, "CUPS", "coda di stampa comune con le impostazioni scelte da ogni postazione"),
        (Printer, Windows) => s(Ready, "spooler di Windows", "coda di stampa comune con le impostazioni scelte da ogni postazione"),
        (Webcam, _) => s(Planned, "flusso video + webcam virtuale (Fase 6)", "video a tutte le postazioni insieme"),
        (Input, _) => s(Planned, "trasmissione input (Fase 7)", "mouse e tastiera comandano tutte le postazioni collegate"),
        (StillCamera, _) => s(Planned, "PTP / libgphoto2 (Fase 7)", "live view a tutti, scatti distribuiti"),
        (Storage, _) => s(Planned, "cartella di rete (Fase 7)", "contenuto condiviso come cartella di rete"),
        (Audio, _) => s(Planned, "microfono virtuale", "microfono trasmesso alle postazioni"),
        (Other, _) => s(None, "-", "solo USB fisico"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanners_and_printers_ready_everywhere() {
        for os in [HostOs::Windows, HostOs::Linux, HostOs::MacOs] {
            assert_eq!(support(DeviceKind::Scanner, os).availability, Availability::Ready);
            assert_eq!(support(DeviceKind::Printer, os).availability, Availability::Ready);
        }
        assert_eq!(support(DeviceKind::Other, HostOs::Windows).availability, Availability::None);
    }
}
