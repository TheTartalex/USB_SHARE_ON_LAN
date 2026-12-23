//! Regole del passaggio automatico, valide in entrambe le modalità.

use crate::model::DeviceKind;
use crate::time::Dur;
use serde::{Deserialize, Serialize};

/// Regole di passaggio di un dispositivo. Tutte le durate sono in secondi
/// nei file di impostazioni.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HandoffPolicy {
    /// Postazione che non dà segni di vita per questo tempo: il dispositivo
    /// viene liberato (PC spento, cavo di rete staccato).
    pub heartbeat_timeout: Dur,
    /// Dopo una richiesta di passaggio, tempo concesso a chi sta usando il
    /// dispositivo (senza lavoro in corso) prima di cederlo.
    pub request_grace: Dur,
    /// Se qualcuno aspetta e il dispositivo è fermo da questo tempo, passa
    /// subito.
    pub idle_handoff_with_queue: Dur,
    /// Senza nessuno in attesa, rilascia dopo questo tempo di inattività
    /// (il dispositivo torna libero per tutti e utilizzabile dal server).
    /// `None` = mai.
    pub idle_release_alone: Option<Dur>,
    /// Un lavoro in corso (stampa, scansione, video) non viene interrotto,
    /// ma si aspetta al massimo questo tempo dalla richiesta.
    pub busy_max_wait: Dur,
    /// Tempo massimo che chi usa il dispositivo può tenerlo, con altri in
    /// attesa, chiedendo proroghe ("mi servono 5 minuti").
    pub max_hold_after_request: Dur,
    /// Durata di una proroga richiesta da chi usa il dispositivo.
    pub extension: Dur,
    /// Appena assegnato, il dispositivo non viene considerato inattivo per
    /// questo tempo (serve per collegarlo e aprire il programma).
    pub startup_grace: Dur,
    /// Ogni livello di priorità vale come aver atteso questo tempo in più.
    /// Chi aspetta da molto supera comunque chi ha priorità più alta.
    pub priority_step: Dur,
    /// AutoShare: permetti il prestito in USB fisico.
    pub allow_exclusive_borrow: bool,
    /// AutoShare: prima del prestito, la coda deve essere ferma da
    /// questo tempo.
    pub shared_quiet_before_borrow: Dur,
}

impl Default for HandoffPolicy {
    fn default() -> Self {
        Self {
            heartbeat_timeout: Dur::secs(15),
            request_grace: Dur::secs(60),
            idle_handoff_with_queue: Dur::secs(30),
            idle_release_alone: Some(Dur::mins(15)),
            busy_max_wait: Dur::mins(30),
            max_hold_after_request: Dur::mins(20),
            extension: Dur::mins(5),
            startup_grace: Dur::secs(60),
            priority_step: Dur::mins(2),
            allow_exclusive_borrow: true,
            shared_quiet_before_borrow: Dur::secs(5),
        }
    }
}

/// Stampanti: con stampe di altri ferme nella coda AutoShare del server, chi
/// tiene la stampante in USB fisico senza usarla la lascia dopo questo tempo.
pub const SHARED_JOBS_WAIT: Dur = Dur::mins(10);

impl HandoffPolicy {
    /// Regole predefinite per tipo di dispositivo.
    pub fn for_kind(kind: DeviceKind) -> Self {
        let base = Self::default();
        match kind {
            // Resta collegata finché non serve ad altri: tra una stampa e
            // l'altra passano anche ore, e tolta a metà giornata le stampe
            // dopo restavano ferme nella coda della postazione.
            DeviceKind::Printer => Self { idle_release_alone: None, ..base },
            DeviceKind::Scanner => base,
            DeviceKind::Webcam => Self {
                idle_handoff_with_queue: Dur::secs(20),
                idle_release_alone: Some(Dur::mins(5)),
                ..base
            },
            DeviceKind::StillCamera => base,
            DeviceKind::Storage | DeviceKind::Audio | DeviceKind::Input | DeviceKind::Bluetooth | DeviceKind::Network | DeviceKind::Other => Self {
                idle_release_alone: Some(Dur::mins(30)),
                ..base
            },
        }
    }
}
