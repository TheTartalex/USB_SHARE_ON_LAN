//! Tipi scambiati via HTTP/JSON tra server, postazioni e interfaccia grafica.
//! Prefisso delle rotte: `/api/v1`.

use crate::arbiter::{ActivityReport, HeartbeatStatus, PollStatus, RequestId, SessionId, Snapshot};
use crate::model::{DeviceKey, DeviceKind, Mode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub backend: String,
    pub os: String,
    /// Funzioni del protocollo disponibili (dalla 0.3.9): `zstd` (caricamenti
    /// compressi), `range` (download riprendibili), `chunks` (caricamenti a
    /// blocchi), `zip`, `patches` (app remote a zone). Vuoto con server vecchi.
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceView {
    pub key: DeviceKey,
    pub busid: String,
    pub name: String,
    pub description: String,
    pub kind: DeviceKind,
    /// Perché è stato riconosciuto così (o "scelto dall'utente").
    pub kind_reason: String,
    pub mode: Mode,
    pub online: bool,
    /// Postazione collegata via USB/IP secondo il sistema.
    pub attached_client: Option<String>,
    pub printer_queue: Option<String>,
    pub state: Snapshot,
    /// Per ritrovare il dispositivo sulla postazione (es. dischi da
    /// espellere prima di scollegarli).
    #[serde(default)]
    pub vid: Option<u16>,
    #[serde(default)]
    pub pid: Option<u16>,
    #[serde(default)]
    pub serial: Option<String>,
    /// Come lo può usare un client (dalla 0.3.5): "physical" (collegato
    /// in USB fisico) e le funzioni AutoShare offerte dal server: "print",
    /// "scan", "video", "files".
    #[serde(default)]
    pub services: Vec<String>,
    /// Funzioni del dispositivo (dalla 0.3.9): una multifunzione ha stampa,
    /// scansione, fax e lettore di schede.
    #[serde(default)]
    pub functions: Vec<crate::model::Function>,
    /// Gaming o maker riconosciuto (dalla 0.3.7), con l'uso effettivo.
    #[serde(default)]
    pub special: Option<crate::special::Special>,
    #[serde(default)]
    pub usage: crate::special::Usage,
    /// Immagine vera del dispositivo (dalla 0.3.12): segno che cambia con
    /// l'immagine, da `GET /api/v1/devices/{key}/image`; None se non c'è.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Gruppo, nota e orari scelti sul server (dalla 0.4.5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours: Option<crate::settings::Hours>,
    /// Fuori orario: le richieste nuove vengono rifiutate.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UseRequest {
    pub client: String,
    #[serde(default)]
    pub urgent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum UseResponse {
    Queued { request_id: RequestId },
    AlreadyHolding {
        session: SessionId,
        busid: String,
        usbip_port: u16,
        /// Tunnel USB/IP cifrato (principali dalla 0.4).
        #[serde(default)]
        tunnel_port: Option<u16>,
        /// Il server è lo stesso PC: niente USB/IP (dalla 0.3.5).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        local: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PollResponse {
    #[serde(flatten)]
    pub status: PollStatus,
    /// Con `granted`: dove collegarsi.
    pub busid: Option<String>,
    pub usbip_port: Option<u16>,
    /// Con `granted`: porta del tunnel USB/IP cifrato (principali dalla 0.4).
    #[serde(default)]
    pub tunnel_port: Option<u16>,
    pub mode: Option<Mode>,
    /// Con `granted`: il server è lo stesso PC, niente USB/IP (dalla 0.3.5).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatRequest {
    pub report: ActivityReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatResponse {
    #[serde(flatten)]
    pub status: HeartbeatStatus,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtendResponse {
    pub extended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    pub error: String,
}
