//! Tipi di base: dispositivi, tipi, modalità, priorità.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Tipo di dispositivo, usato per icone, impostazioni predefinite e
/// funzioni di AutoShare disponibili.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Printer,
    Scanner,
    Webcam,
    /// Fotocamera (PTP/MTP: tethering, scarico foto).
    StillCamera,
    Storage,
    Audio,
    Input,
    /// Adattatore Bluetooth (invio e ricezione di file).
    Bluetooth,
    /// Scheda di rete Wi‑Fi (connessione condivisa con i client).
    Network,
    Other,
}

impl DeviceKind {
    pub fn label_it(self) -> &'static str {
        match self {
            DeviceKind::Printer => crate::tr!("Stampante", "Printer"),
            DeviceKind::Scanner => "Scanner",
            DeviceKind::Webcam => "Webcam",
            DeviceKind::StillCamera => crate::tr!("Fotocamera", "Camera"),
            DeviceKind::Storage => crate::tr!("Archiviazione", "Storage"),
            DeviceKind::Audio => "Audio",
            DeviceKind::Input => crate::tr!("Dispositivo di input", "Input device"),
            DeviceKind::Bluetooth => "Bluetooth",
            DeviceKind::Network => crate::tr!("Scheda Wi‑Fi", "Wi‑Fi adapter"),
            DeviceKind::Other => crate::tr!("Altro dispositivo USB", "Other USB device"),
        }
    }
}

/// Una funzione di un dispositivo (dalla 0.3.9). Un dispositivo composito
/// ne ha più d'una: una multifunzione stampa, scansiona e ha il lettore di
/// schede; una webcam ha anche il microfono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Function {
    Print,
    Scan,
    Fax,
    /// Lettore di schede di memoria (archiviazione dentro un altro dispositivo).
    CardReader,
    Storage,
    /// Fotocamera PTP/MTP (foto, scatto remoto).
    Camera,
    Video,
    Audio,
    Input,
    /// Lettore di smart card (CCID): firma digitale, CNS, CIE.
    SmartCard,
    /// Porta seriale (CDC-ACM, FTDI, CH340...).
    Serial,
    Bluetooth,
    Network,
}

impl Function {
    pub fn label(self) -> &'static str {
        match self {
            Function::Print => crate::tr!("Stampa", "Print"),
            Function::Scan => crate::tr!("Scansione", "Scan"),
            Function::Fax => "Fax",
            Function::CardReader => crate::tr!("Lettore di schede", "Card reader"),
            Function::Storage => crate::tr!("Archiviazione", "Storage"),
            Function::Camera => crate::tr!("Fotocamera", "Camera"),
            Function::Video => "Video",
            Function::Audio => "Audio",
            Function::Input => crate::tr!("Input", "Input"),
            Function::SmartCard => "Smart card",
            Function::Serial => crate::tr!("Porta seriale", "Serial port"),
            Function::Bluetooth => "Bluetooth",
            Function::Network => crate::tr!("Rete", "Network"),
        }
    }
}

/// Condivisione scelta sul PC server per ciascun dispositivo.
///
/// Dalla 0.3.5 sul server si sceglie solo se è condiviso: il modo d'uso
/// (USB fisico o le funzioni AutoShare) lo sceglie ogni client quando lo
/// usa, e un dispositivo che nessuno tiene resta al server. `Physical`
/// resta per leggere le impostazioni di prima e vale come condiviso.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// **USB fisico**: il dispositivo passa intero (USB/IP) a una postazione
    /// alla volta, come se fosse collegato lì.
    #[serde(alias = "dedicated")]
    Physical,
    /// **AutoShare**: il server tiene il dispositivo e lo offre a più
    /// postazioni insieme, con un servizio su misura per il tipo di
    /// dispositivo (vedi [`crate::autoshare`]). Il prestito in USB fisico
    /// resta possibile se la policy lo consente.
    #[serde(alias = "shared")]
    AutoShare,
    /// Non condiviso.
    Disabled,
}

impl Mode {
    /// Le impostazioni di prima: USB fisico e AutoShare sono «condiviso».
    pub fn normalized(self) -> Mode {
        match self {
            Mode::Physical => Mode::AutoShare,
            m => m,
        }
    }

    pub fn label_it(self) -> &'static str {
        match self {
            Mode::Physical => crate::tr!("USB fisico", "Physical USB"),
            Mode::AutoShare => crate::tr!("Condiviso", "Shared"),
            Mode::Disabled => crate::tr!("Non condiviso", "Not shared"),
        }
    }
}

/// Priorità di una postazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    pub fn level(self) -> u64 {
        match self {
            Priority::Low => 0,
            Priority::Normal => 1,
            Priority::High => 2,
        }
    }
}

/// Chiave stabile di un dispositivo (sopravvive a riavvii e, se il
/// dispositivo ha un numero di serie, al cambio di porta USB).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceKey(pub String);

impl fmt::Display for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Identificativo di una postazione (nome scelto all'abbinamento).
pub type ClientId = String;

/// Interfaccia USB (descrittore) con il driver che la sta usando.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UsbInterface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    /// Driver del sistema legato all'interfaccia (es. "usblp", "uvcvideo",
    /// "usbvideo", "usbprint"), se noto.
    #[serde(default)]
    pub driver: Option<String>,
}

/// Dispositivo USB come lo vede il backend del server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct UsbDeviceInfo {
    /// Posizione sul bus, es. "1-4" (cambia se si cambia porta).
    pub busid: String,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub serial: Option<String>,
    pub description: String,
    /// Classe del dispositivo (bDeviceClass), se nota.
    pub device_class: Option<u8>,
    /// Classi delle interfacce (bInterfaceClass), se note.
    pub interface_classes: Vec<u8>,
    /// Interfacce complete (classe/sottoclasse/protocollo/driver), se note.
    #[serde(default)]
    pub interfaces: Vec<UsbInterface>,
    /// Produttore dichiarato dal dispositivo (stringa USB), se nota.
    #[serde(default)]
    pub manufacturer: Option<String>,
    /// Prodotto dichiarato dal dispositivo (stringa USB), se noto.
    #[serde(default)]
    pub product: Option<String>,
    /// Classe di periferica Windows (es. "Printer", "Image", "Camera"), se nota.
    pub os_class: Option<String>,
    /// Il dispositivo è esportato via USB/IP (pronto per essere collegato).
    pub shared: bool,
    /// Indirizzo della postazione collegata via USB/IP, se c'è.
    pub attached_client: Option<String>,
}

impl UsbDeviceInfo {
    /// Chiave stabile: VID:PID più numero di serie se presente, altrimenti
    /// la posizione sul bus.
    pub fn key(&self) -> DeviceKey {
        let vid = self.vid.map(|v| format!("{v:04x}")).unwrap_or_else(|| "????".into());
        let pid = self.pid.map(|p| format!("{p:04x}")).unwrap_or_else(|| "????".into());
        let tail = match &self.serial {
            Some(s) if !s.trim().is_empty() => format!("sn-{}", sanitize(s)),
            _ => format!("bus-{}", sanitize(&self.busid)),
        };
        DeviceKey(format!("{vid}-{pid}-{tail}"))
    }
}

fn sanitize(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c.to_ascii_lowercase() } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(serial: Option<&str>) -> UsbDeviceInfo {
        UsbDeviceInfo {
            busid: "1-4".into(),
            vid: Some(0x04b8),
            pid: Some(0x012c),
            serial: serial.map(String::from),
            description: "Epson".into(),
            device_class: None,
            interface_classes: vec![],
            os_class: None,
            shared: false,
            attached_client: None,
            ..Default::default()
        }
    }

    #[test]
    fn key_uses_serial_when_available() {
        assert_eq!(dev(Some("AB 12")).key().0, "04b8-012c-sn-ab_12");
        assert_eq!(dev(None).key().0, "04b8-012c-bus-1-4");
    }
}
