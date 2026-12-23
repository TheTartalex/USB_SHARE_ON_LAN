//! AutoShare: il PC "principale" tiene il dispositivo e lo offre a più
//! postazioni insieme, con un servizio su misura per ogni tipo.
//! Progetto completo: `docs/AUTOSHARE.md`.

pub mod input;
pub mod jobs;
pub mod pdf;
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
        (Scanner, Windows) => s(Ready, "WIA", crate::tr!("scansioni in coda dai client, risultato inviato a chi le chiede", "scans queued from the clients, result sent to whoever asked")),
        (Scanner, Linux | MacOs) => s(Ready, "SANE", crate::tr!("scansioni in coda dai client, risultato inviato a chi le chiede", "scans queued from the clients, result sent to whoever asked")),
        (Printer, Linux | MacOs) => s(Ready, "CUPS", crate::tr!("coda di stampa comune con le impostazioni scelte da ogni client", "shared print queue with the settings chosen by each client")),
        (Printer, Windows) => s(Ready, crate::tr!("spooler di Windows", "Windows spooler"), crate::tr!("coda di stampa comune con le impostazioni scelte da ogni client", "shared print queue with the settings chosen by each client")),
        (Webcam, _) => s(Ready, crate::tr!("flusso video + webcam virtuale", "video stream + virtual webcam"), crate::tr!("video a tutti i client insieme", "video to all clients at once")),
        (Input, _) => s(Planned, crate::tr!("trasmissione input (Fase 7)", "input broadcast (Phase 7)"), crate::tr!("mouse e tastiera comandano tutti i client collegati", "mouse and keyboard control all connected clients")),
        (StillCamera, _) => s(Planned, crate::tr!("PTP / libgphoto2 (Fase 7)", "PTP / libgphoto2 (Phase 7)"), crate::tr!("live view a tutti, scatti distribuiti", "live view to everyone, shots distributed")),
        (Storage, Windows | Linux) => s(Ready, crate::tr!("cartella condivisa", "shared folder"), crate::tr!("file della chiavetta visibili a tutti i client insieme (anche in sola lettura)", "files on the drive visible to all clients at once (read-only too)")),
        (Storage, MacOs) => s(Planned, crate::tr!("cartella condivisa", "shared folder"), crate::tr!("file della chiavetta visibili a tutti i client insieme", "files on the drive visible to all clients at once")),
        (Audio, _) => s(Planned, crate::tr!("microfono virtuale", "virtual microphone"), crate::tr!("microfono trasmesso ai client", "microphone broadcast to the clients")),
        (Bluetooth, Windows | Linux) => s(Ready, "OBEX", crate::tr!("file inviati e ricevuti via Bluetooth da tutti i client insieme", "files sent and received over Bluetooth by all clients at once")),
        (Bluetooth, MacOs) => s(Planned, "OBEX", crate::tr!("file inviati e ricevuti via Bluetooth da tutti i client insieme", "files sent and received over Bluetooth by all clients at once")),
        (Network, Windows | Linux) => s(Ready, crate::tr!("proxy sulla rete locale", "local network proxy"), crate::tr!("internet del server per tutti i client, con la scelta della rete Wi‑Fi", "the server's internet for all clients, with Wi‑Fi network choice")),
        (Network, MacOs) => s(Planned, crate::tr!("proxy sulla rete locale", "local network proxy"), crate::tr!("internet del server per tutti i client", "the server's internet for all clients")),
        (Other, _) => s(None, "-", crate::tr!("solo USB fisico", "physical USB only")),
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
