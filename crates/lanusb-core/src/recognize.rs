//! Riconoscimento automatico: **come comunica** un dispositivo e quindi
//! come condividerlo, da marca, modello, descrittori USB e driver
//! installato sul PC principale.
//!
//! Le fonti, dalla più alla meno affidabile:
//! 1. **Driver e servizi del sistema** legati al dispositivo (Windows:
//!    classe PnP e servizio, es. `usbscan` = scanner WIA, `usbvideo` =
//!    webcam, `usbprint` = stampante; Linux: driver del kernel per
//!    interfaccia, es. `uvcvideo`, `usblp`), più quello che il sistema sa
//!    usare: code di stampa, scanner WIA/SANE.
//! 2. **Descrittori USB** (classe/sottoclasse/protocollo per interfaccia):
//!    standard come UVC, IPP-over-USB, PTP, archiviazione, HID.
//! 3. **Catalogo** di marche e modelli (es. Epson V700 = scanner con
//!    protocollo Epson, DNP = stampanti a sublimazione).
//! 4. Parole nella descrizione.
//!
//! Il risultato ([`DeviceProfile`]) dice tipo, protocolli, driver, cosa
//! funziona già, la modalità consigliata e perché, e i programmi
//! installati da proporre come App remote. Tutto in funzioni pure: la
//! raccolta dei dati dal sistema sta in [`gather`].

use crate::autoshare::scan::parse_sane_list;
use crate::catalog::{self, AppRole, KnownModel, ModelNote};
use crate::classify::classify;
use crate::model::{DeviceKind, Mode, UsbDeviceInfo, UsbInterface};
use crate::software::CatalogMatch;
use serde::{Deserialize, Serialize};

/// Protocollo USB standard (o no) parlato da un'interfaccia.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    /// Stampante IPP-over-USB: si stampa senza driver (IPP Everywhere, stampa di rete standard).
    IppUsb,
    /// Classe stampante USB con lingua del produttore (serve il driver).
    PrinterClass,
    /// Webcam standard (USB Video Class).
    Uvc,
    UsbAudio,
    /// Fotocamera PTP/MTP (Still Image).
    Ptp,
    MassStorage,
    Keyboard,
    Mouse,
    Hid,
    /// Porta seriale / modem (CDC).
    Serial,
    /// Protocollo del produttore (classe 0xFF): serve il suo driver.
    Vendor,
    Other,
}

impl Protocol {
    pub fn of(i: &UsbInterface) -> Protocol {
        match (i.class, i.subclass, i.protocol) {
            (0x07, 0x01, 0x04) => Protocol::IppUsb,
            (0x07, _, _) => Protocol::PrinterClass,
            (0x0e, _, _) => Protocol::Uvc,
            (0x01, _, _) => Protocol::UsbAudio,
            (0x06, _, _) => Protocol::Ptp,
            (0x08, _, _) => Protocol::MassStorage,
            (0x03, 0x01, 0x01) => Protocol::Keyboard,
            (0x03, 0x01, 0x02) => Protocol::Mouse,
            (0x03, _, _) => Protocol::Hid,
            (0x02 | 0x0a, _, _) => Protocol::Serial,
            (0xff, _, _) => Protocol::Vendor,
            _ => Protocol::Other,
        }
    }

    pub fn label_it(self) -> &'static str {
        match self {
            Protocol::IppUsb => crate::tr!("IPP-over-USB (stampa senza driver)", "IPP-over-USB (driverless printing)"),
            Protocol::PrinterClass => crate::tr!("stampante USB (lingua del produttore)", "USB printer (manufacturer language)"),
            Protocol::Uvc => crate::tr!("webcam standard UVC", "standard UVC webcam"),
            Protocol::UsbAudio => crate::tr!("audio USB", "USB audio"),
            Protocol::Ptp => crate::tr!("fotocamera PTP/MTP", "PTP/MTP camera"),
            Protocol::MassStorage => crate::tr!("archiviazione USB", "USB storage"),
            Protocol::Keyboard => "tastiera",
            Protocol::Mouse => "mouse",
            Protocol::Hid => crate::tr!("dispositivo HID", "HID device"),
            Protocol::Serial => crate::tr!("seriale (CDC)", "serial (CDC)"),
            Protocol::Vendor => crate::tr!("protocollo del produttore", "manufacturer protocol"),
            Protocol::Other => "altro",
        }
    }
}

/// Nodo di driver di Windows (dispositivo o sua interfaccia `MI_xx`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct DriverNode {
    pub instance_id: String,
    pub name: Option<String>,
    /// Classe PnP: Image, Camera, Printer, WPD, HIDClass, Keyboard, Mouse,
    /// MEDIA, DiskDrive, USBDevice, USB...
    pub class: Option<String>,
    /// Servizio (driver): usbscan, usbvideo, usbprint, WUDFRd, HidUsb,
    /// usbaudio, USBSTOR, WinUSB, VBoxUsb (usbipd)...
    pub service: Option<String>,
    pub manufacturer: Option<String>,
}

impl DriverNode {
    /// VID, PID e numero di interfaccia da `USB\VID_04B8&PID_012C&MI_00\...`.
    pub fn ids(&self) -> (Option<u16>, Option<u16>, Option<u8>) {
        let up = self.instance_id.to_uppercase();
        let first = up.split('\\').nth(1).unwrap_or("");
        let hex = |tag: &str| first.split('&').find_map(|p| p.strip_prefix(tag)).and_then(|h| u16::from_str_radix(h, 16).ok());
        (hex("VID_"), hex("PID_"), hex("MI_").map(|v| v as u8))
    }
}

/// Coda di stampa del sistema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintQueue {
    pub name: String,
    pub driver: Option<String>,
    /// Porta o URI (Windows "USB001", CUPS "usb://DNP/DS620?serial=...").
    pub port: Option<String>,
}

/// Quello che il PC principale sa del proprio sistema.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostFacts {
    /// Windows: nodi PnP USB.
    pub driver_nodes: Vec<DriverNode>,
    pub print_queues: Vec<PrintQueue>,
    /// Scanner SANE: (nome dispositivo, descrizione).
    pub sane_devices: Vec<(String, String)>,
    /// Scanner WIA: nomi.
    pub wia_devices: Vec<String>,
}

/// Una via con cui il sistema sa già usare il dispositivo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "via", rename_all = "snake_case")]
pub enum Access {
    WiaScanner { name: String },
    SaneScanner { device: String },
    PrintQueue { name: String },
    /// Stampa diretta IPP sulla USB (ipp-usb su Linux, nativo su macOS/Windows 11).
    IppUsb,
    /// Webcam usabile dal sistema (Media Foundation / V4L2 / AVFoundation).
    Camera,
    /// Fotocamera via WPD (Windows) o libgphoto2.
    Ptp,
    Storage,
    Input,
    Audio,
    /// Driver del produttore che il programma usa direttamente.
    VendorDriver { service: String },
    /// Il dispositivo è ora del servizio USB/IP (condiviso): i driver
    /// locali non si vedono finché non torna al PC.
    HeldBySharing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareMethod {
    /// Scansioni in coda (WIA/SANE).
    ScanQueue,
    /// Coda di stampa comune.
    PrintQueue,
    /// Video a più postazioni + webcam virtuale.
    VideoStream,
    /// Trasmissione mouse/tastiera.
    InputBroadcast,
    /// Cartella di rete.
    SharedFolder,
    /// Tethering fotocamera.
    Tethering,
    /// File inviati e ricevuti via Bluetooth (OBEX) da tutti i client.
    BluetoothFiles,
    /// Connessione del server (Wi‑Fi) condivisa con i client.
    InternetSharing,
    /// Il programma del produttore gira sul principale e la sua finestra
    /// si apre sulla postazione (vedi docs/APP-REMOTA.md).
    RemoteApp,
    /// Audio in rete: ingresso catturato sul server e trasmesso alle
    /// postazioni (ascolto, OBS, microfono virtuale; vedi docs/AUDIO.md).
    AudioStream,
}

#[derive(Debug, Clone, Serialize)]
pub struct Recommendation {
    pub mode: Mode,
    pub mode_label: &'static str,
    /// Modi di condivisione AutoShare utilizzabili (in ordine di preferenza).
    pub autoshare: Vec<ShareMethod>,
    pub why: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppSuggestion {
    pub id: std::borrow::Cow<'static, str>,
    pub name: std::borrow::Cow<'static, str>,
    pub installed: bool,
    /// Versione installata, se c'è.
    pub version: Option<String>,
    pub role: AppRole,
    pub remote_app: bool,
    /// Processi da osservare per "dispositivo in uso".
    pub processes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceProfile {
    pub vendor: Option<String>,
    pub model: String,
    pub kind: DeviceKind,
    pub kind_label: &'static str,
    pub kind_reason: String,
    pub protocols: Vec<Protocol>,
    pub protocol_labels: Vec<&'static str>,
    pub drivers: Vec<DriverNode>,
    pub access: Vec<Access>,
    pub recommendation: Recommendation,
    pub apps: Vec<AppSuggestion>,
    pub warnings: Vec<String>,
}

impl DeviceProfile {
    /// Processi che indicano "in uso" (programmi principali e manutenzione installati).
    pub fn busy_processes(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .apps
            .iter()
            .filter(|a| a.installed && matches!(a.role, AppRole::Main | AppRole::Maintenance))
            .flat_map(|a| a.processes.iter().cloned())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

fn model_words(dev: &UsbDeviceInfo, known: Option<&KnownModel>) -> Vec<String> {
    let mut text = dev.product.clone().unwrap_or_else(|| dev.description.clone());
    if let Some(k) = known {
        text.push(' ');
        text.push_str(k.name);
    }
    // Parole "da modello": con una cifra (V700, DS620, SL-D800, D800).
    let mut w: Vec<String> = text
        .to_lowercase()
        .split(|c: char| c.is_whitespace() || c == '/' || c == '(' || c == ')')
        .filter(|w| w.len() >= 3 && w.chars().any(|c| c.is_ascii_digit()))
        .map(String::from)
        .collect();
    // "sl-d800" → anche "d800".
    let extra: Vec<String> = w.iter().filter_map(|x| x.rsplit('-').next().filter(|t| t.len() >= 3 && t != x).map(String::from)).collect();
    w.extend(extra);
    w.sort();
    w.dedup();
    w
}

fn mentions(hay: &str, words: &[String]) -> bool {
    let h = hay.to_lowercase().replace([' ', '_'], "");
    words.iter().any(|w| h.contains(&w.replace('-', "")) || hay.to_lowercase().contains(w))
}

/// Profilo completo di un dispositivo.
pub fn profile(dev: &UsbDeviceInfo, facts: &HostFacts, installed: &[CatalogMatch]) -> DeviceProfile {
    let known = catalog::known_model(dev.vid, dev.pid, dev.product.as_deref().unwrap_or(&dev.description));
    let (base_kind, base_reason) = classify(dev);
    let (kind, kind_reason) = match known {
        // Il catalogo vince solo sul "non so" o sulle classi generiche.
        Some(k) if matches!(base_kind, DeviceKind::Other) || base_reason.starts_with("descrizione") || base_reason.starts_with("produttore") => (k.kind, crate::tr!(format!("modello noto: {}", k.name), format!("known model: {}", k.name))),
        _ => (base_kind, base_reason.to_string()),
    };
    let vendor = dev.vid.and_then(catalog::vendor_name).map(String::from).or_else(|| dev.manufacturer.clone());
    let model = known.map(|k| k.name.to_string()).unwrap_or_else(|| dev.product.clone().unwrap_or_else(|| dev.description.clone()));

    let mut protocols: Vec<Protocol> = dev.interfaces.iter().map(Protocol::of).collect();
    if protocols.is_empty() {
        protocols = dev
            .interface_classes
            .iter()
            .map(|&class| Protocol::of(&UsbInterface { class, ..Default::default() }))
            .collect();
    }
    protocols.dedup();

    let drivers: Vec<DriverNode> = facts
        .driver_nodes
        .iter()
        .filter(|n| {
            let (v, p, _) = n.ids();
            v.is_some() && v == dev.vid && p == dev.pid
        })
        .cloned()
        .collect();
    let words = model_words(dev, known);
    let mut warnings = Vec::new();
    let mut access = Vec::new();

    // Driver in mano al servizio di condivisione (usbipd / usbip-host).
    let held = dev.shared
        || drivers.iter().any(|d| d.service.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("VBoxUsb")))
        || dev.interfaces.iter().any(|i| i.driver.as_deref() == Some("usbip-host"));
    if held {
        access.push(Access::HeldBySharing);
    }

    let service = |name: &str| drivers.iter().any(|d| d.service.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(name)));
    let class = |name: &str| drivers.iter().any(|d| d.class.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(name)));
    let kdrv = |name: &str| dev.interfaces.iter().any(|i| i.driver.as_deref() == Some(name));

    if let Some(w) = facts.wia_devices.iter().find(|w| mentions(w, &words)) {
        access.push(Access::WiaScanner { name: w.clone() });
    } else if service("usbscan") && kind == DeviceKind::Scanner {
        access.push(Access::WiaScanner { name: drivers.iter().find_map(|d| d.name.clone()).unwrap_or_else(|| model.clone()) });
    }
    let usb_tag = |n: &str| dev.interfaces.is_empty() || n.contains("libusb") || n.contains("usb");
    if let Some((d, _)) = facts.sane_devices.iter().find(|(n, d)| usb_tag(n) && (mentions(d, &words) || mentions(n, &words))) {
        access.push(Access::SaneScanner { device: d.clone() });
    }
    for q in &facts.print_queues {
        let hay = format!("{} {} {}", q.name, q.driver.clone().unwrap_or_default(), q.port.clone().unwrap_or_default());
        if mentions(&hay, &words) || dev.serial.as_deref().is_some_and(|s| !s.is_empty() && hay.contains(s)) {
            access.push(Access::PrintQueue { name: q.name.clone() });
        }
    }
    if protocols.contains(&Protocol::IppUsb) {
        access.push(Access::IppUsb);
    }
    if protocols.contains(&Protocol::Uvc) && (service("usbvideo") || class("Camera") || kdrv("uvcvideo") || (drivers.is_empty() && !held)) {
        access.push(Access::Camera);
    }
    if protocols.contains(&Protocol::Ptp) || class("WPD") {
        access.push(Access::Ptp);
    }
    if protocols.contains(&Protocol::MassStorage) {
        access.push(Access::Storage);
    }
    if protocols.iter().any(|p| matches!(p, Protocol::Keyboard | Protocol::Mouse | Protocol::Hid)) {
        access.push(Access::Input);
    }
    if protocols.contains(&Protocol::UsbAudio) {
        access.push(Access::Audio);
    }
    for d in &drivers {
        if let Some(s) = &d.service {
            let generic = ["usbscan", "usbvideo", "usbprint", "usbccgp", "hidusb", "kbdhid", "mouhid", "usbaudio", "usbstor", "wudfrd", "vboxusb", "usbhub3", "usbhub"];
            if !generic.contains(&s.to_lowercase().as_str()) {
                let a = Access::VendorDriver { service: s.clone() };
                if !access.contains(&a) {
                    access.push(a);
                }
            }
        }
    }

    // Programmi: dal catalogo per tipo e marca, segnando quelli installati.
    let mut apps: Vec<AppSuggestion> = catalog::apps_for(kind, dev.vid)
        .into_iter()
        .map(|a| {
            let m = installed.iter().find(|m| m.app.id == a.id);
            AppSuggestion {
                id: a.id.into(),
                name: a.name.into(),
                installed: m.is_some(),
                version: m.and_then(|m| m.installed.version.clone()),
                role: a.role,
                remote_app: a.remote_app,
                processes: m.map(|m| m.process_patterns()).unwrap_or_else(|| a.processes.iter().map(|s| s.to_string()).collect()),
            }
        })
        .collect();
    apps.sort_by(|a, b| (!a.installed, a.role != AppRole::Main, &a.name).cmp(&(!b.installed, b.role != AppRole::Main, &b.name)));
    let installed_remote: Vec<&AppSuggestion> = apps.iter().filter(|a| a.installed && a.remote_app).collect();

    let has = |f: &dyn Fn(&Access) -> bool| access.iter().any(f);
    let (mode, mut autoshare, why): (Mode, Vec<ShareMethod>, String) = match kind {
        DeviceKind::Printer if has(&|a| matches!(a, Access::PrintQueue { .. } | Access::IppUsb)) => {
            (Mode::AutoShare, vec![ShareMethod::PrintQueue], crate::tr!("c'è già una coda di stampa con il driver: i client stampano tutti insieme in coda", "there is already a print queue with the driver: clients all print together in the queue").into())
        }
        DeviceKind::Printer => {
            warnings.push(crate::tr!("Nessuna coda di stampa trovata per questa stampante: installa il driver del produttore sul server per usare AutoShare.", "No print queue found for this printer: install the manufacturer's driver on the server to use AutoShare.").into());
            // DNP: su Debian il driver libero le stampa via USB.
            if cfg!(target_os = "linux") && matches!(dev.vid, Some(0x1343 | 0x1452)) {
                warnings.push(crate::tr!("Per le DNP c'è il driver libero Gutenprint: installalo dalla Diagnostica, poi aggiungi la stampante in CUPS.", "DNP printers have the free Gutenprint driver: install it from Diagnostics, then add the printer in CUPS.").into());
            }
            (Mode::Physical, vec![], crate::tr!("senza driver sul server si può usare solo in USB fisico", "without a driver on the server it can only be used as physical USB").into())
        }
        DeviceKind::Scanner if has(&|a| matches!(a, Access::WiaScanner { .. } | Access::SaneScanner { .. })) => (
            Mode::AutoShare,
            vec![ShareMethod::ScanQueue],
            crate::tr!("il sistema sa già usare lo scanner (WIA/SANE): le scansioni dei client vanno in coda sul server", "the system can already use the scanner (WIA/SANE): client scans queue up on the server").into(),
        ),
        DeviceKind::Scanner => {
            if known.is_some_and(|k| k.note == Some(ModelNote::VendorScanner)) {
                warnings.push(crate::tr!(format!(
                    "Scanner con protocollo del produttore: installa il driver sul server{}.",
                    known.and_then(|k| k.sane_backend).map(|b| format!(" (su Debian: backend SANE «{b}»)")).unwrap_or_default()
                ), format!(
                    "Scanner with a manufacturer protocol: install the driver on the server{}.",
                    known.and_then(|k| k.sane_backend).map(|b| format!(" (su Debian: backend SANE «{b}»)")).unwrap_or_default()
                )));
            }
            (Mode::Physical, vec![], crate::tr!("nessun driver di scansione sul server: USB fisico", "no scanning driver on the server: physical USB").into())
        }
        DeviceKind::Webcam => (Mode::Physical, vec![ShareMethod::VideoStream], crate::tr!("webcam: USB fisico oggi; video a più client con AutoShare quando disponibile", "webcam: physical USB today; video to several clients with AutoShare when available").into()),
        DeviceKind::StillCamera => (Mode::Physical, vec![ShareMethod::Tethering], crate::tr!("fotocamera: USB fisico; tethering condiviso con AutoShare", "camera: physical USB; shared tethering with AutoShare").into()),
        DeviceKind::Storage => (Mode::Physical, vec![ShareMethod::SharedFolder], crate::tr!("archiviazione: USB fisico o cartella di rete", "storage: physical USB or network folder").into()),
        DeviceKind::Input => (Mode::Physical, vec![ShareMethod::InputBroadcast], crate::tr!("mouse/tastiera: USB fisico o trasmissione a tutti i client", "mouse/keyboard: physical USB or broadcast to all clients").into()),
        DeviceKind::Bluetooth => (Mode::AutoShare, vec![ShareMethod::BluetoothFiles], crate::tr!("Bluetooth: il server invia e riceve file per tutti i client insieme", "Bluetooth: the server sends and receives files for all clients at once").into()),
        DeviceKind::Network => (Mode::AutoShare, vec![ShareMethod::InternetSharing], crate::tr!("Wi‑Fi: i client usano la connessione del server e ne scelgono la rete", "Wi‑Fi: clients use the server's connection and choose its network").into()),
        DeviceKind::Audio if crate::audio::is_pro_interface(dev) => (
            Mode::Physical,
            vec![ShareMethod::AudioStream],
            crate::tr!("scheda audio professionale: USB fisico per registrare con il suo pannello e l'ASIO; gli ingressi si possono anche ascoltare in rete", "professional audio interface: physical USB to record with its control panel and ASIO; its inputs can also be heard over the network").into(),
        ),
        DeviceKind::Audio => (Mode::AutoShare, vec![ShareMethod::AudioStream], crate::tr!("audio: il server cattura l'ingresso e lo invia a tutte le postazioni insieme (microfono virtuale, OBS, ascolto)", "audio: the server captures the input and sends it to all clients at once (virtual microphone, OBS, listening)").into()),
        DeviceKind::Other => (Mode::Physical, vec![], crate::tr!("nessun servizio AutoShare per questo tipo: USB fisico", "no AutoShare service for this type: physical USB").into()),
    };
    // Schede di acquisizione e webcam con microfono: anche l'audio in rete.
    if protocols.contains(&Protocol::UsbAudio) && matches!(kind, DeviceKind::Webcam | DeviceKind::Other) {
        autoshare.push(ShareMethod::AudioStream);
    }
    if !installed_remote.is_empty() && !held {
        autoshare.push(ShareMethod::RemoteApp);
    }
    if protocols.contains(&Protocol::Vendor) && drivers.is_empty() && facts.driver_nodes.is_empty() && dev.interfaces.iter().all(|i| i.driver.is_none()) && !held {
        warnings.push(crate::tr!("Interfaccia del produttore senza driver caricato: il programma del produttore lo userà direttamente (libusb/WinUSB) oppure manca il driver.", "Manufacturer interface without a loaded driver: the manufacturer's program will use it directly (libusb/WinUSB) or the driver is missing.").into());
    }

    DeviceProfile {
        vendor,
        model,
        kind,
        kind_label: kind.label_it(),
        kind_reason,
        protocol_labels: protocols.iter().map(|p| p.label_it()).collect(),
        protocols,
        drivers,
        access,
        recommendation: Recommendation { mode, mode_label: mode.label_it(), autoshare, why },
        apps,
        warnings,
    }
}

/// Raccolta dei dati dal sistema.
pub mod gather {
    use super::*;
    use crate::backend::run;

    pub const WINDOWS_PNP_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
Get-CimInstance Win32_PnPEntity -Filter "PNPDeviceID LIKE 'USB\\%'" | Select-Object PNPDeviceID,Name,PNPClass,Service,Manufacturer | ConvertTo-Json -Compress"#;

    pub const WINDOWS_PRINTERS_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
Get-Printer | Select-Object Name,DriverName,PortName | ConvertTo-Json -Compress"#;

    pub const WINDOWS_WIA_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$dm = New-Object -ComObject WIA.DeviceManager
@($dm.DeviceInfos) | Where-Object { $_.Type -eq 1 } | ForEach-Object { $_.Properties.Item('Name').Value }"#;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct PnpEntry {
        #[serde(rename = "PNPDeviceID")]
        pnp_device_id: Option<String>,
        name: Option<String>,
        #[serde(rename = "PNPClass")]
        pnp_class: Option<String>,
        service: Option<String>,
        manufacturer: Option<String>,
    }

    fn json_list<T: for<'de> Deserialize<'de>>(json: &str) -> Vec<T> {
        let json = json.trim();
        if json.starts_with('[') {
            serde_json::from_str(json).unwrap_or_default()
        } else {
            serde_json::from_str::<T>(json).map(|e| vec![e]).unwrap_or_default()
        }
    }

    pub fn parse_pnp(json: &str) -> Vec<DriverNode> {
        json_list::<PnpEntry>(json)
            .into_iter()
            .filter_map(|e| Some(DriverNode { instance_id: e.pnp_device_id?, name: e.name, class: e.pnp_class, service: e.service, manufacturer: e.manufacturer }))
            .collect()
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct PrinterEntry {
        name: Option<String>,
        driver_name: Option<String>,
        port_name: Option<String>,
    }

    pub fn parse_windows_printers(json: &str) -> Vec<PrintQueue> {
        json_list::<PrinterEntry>(json).into_iter().filter_map(|e| Some(PrintQueue { name: e.name?, driver: e.driver_name, port: e.port_name })).collect()
    }

    /// `lpstat -v`: "device for DNP_DS620: usb://DNP/DS620?serial=123".
    pub fn parse_lpstat_v(out: &str) -> Vec<PrintQueue> {
        out.lines()
            .filter_map(|l| {
                let rest = l.trim().strip_prefix("device for ")?;
                let (name, uri) = rest.split_once(':')?;
                Some(PrintQueue { name: name.trim().to_string(), driver: None, port: Some(uri.trim().to_string()) })
            })
            .collect()
    }

    fn ps(script: &str) -> String {
        run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", script]).unwrap_or_default()
    }

    /// Raccoglie i dati del sistema (lento: qualche secondo; da chiamare
    /// in un thread a parte e ogni tanto, non a ogni aggiornamento).
    pub fn host_facts() -> HostFacts {
        let mut f = HostFacts::default();
        if cfg!(windows) {
            f.driver_nodes = parse_pnp(&ps(WINDOWS_PNP_SCRIPT));
            f.print_queues = parse_windows_printers(&ps(WINDOWS_PRINTERS_SCRIPT));
            f.wia_devices = ps(WINDOWS_WIA_SCRIPT).lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
        } else {
            f.print_queues = run("lpstat", &["-v"]).map(|o| parse_lpstat_v(&o)).unwrap_or_default();
            f.sane_devices = run("scanimage", &["-L"]).map(|o| parse_sane_list(&o)).unwrap_or_default();
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::gather::*;
    use super::*;
    use crate::software::{match_catalog, InstalledApp};

    fn iface(class: u8, subclass: u8, protocol: u8, driver: Option<&str>) -> UsbInterface {
        UsbInterface { number: 0, class, subclass, protocol, driver: driver.map(String::from) }
    }

    fn installed(names: &[(&str, &str)]) -> Vec<CatalogMatch> {
        match_catalog(&names.iter().map(|(n, exe)| InstalledApp { name: n.to_string(), version: Some("1".into()), publisher: None, exe: Some(exe.to_string()) }).collect::<Vec<_>>())
    }

    fn v700() -> UsbDeviceInfo {
        UsbDeviceInfo {
            busid: "1-4".into(),
            vid: Some(0x04b8),
            pid: Some(0x012c),
            description: "EPSON Perfection V700".into(),
            product: Some("EPSON Scanner".into()),
            interface_classes: vec![0xff],
            interfaces: vec![iface(0xff, 0xff, 0xff, None)],
            ..Default::default()
        }
    }

    #[test]
    fn windows_scanner_with_wia_driver() {
        let pnp = r#"[{"PNPDeviceID":"USB\\VID_04B8&PID_012C\\5&2A1&0&4","Name":"EPSON Perfection V700/V750","PNPClass":"Image","Service":"usbscan","Manufacturer":"EPSON"},
                      {"PNPDeviceID":"USB\\VID_046D&PID_085E&MI_00\\6&1","Name":"Logitech BRIO","PNPClass":"Camera","Service":"usbvideo"}]"#;
        let facts = HostFacts { driver_nodes: parse_pnp(pnp), wia_devices: vec!["EPSON Perfection V700/V750".into()], ..Default::default() };
        let apps = installed(&[("EPSON Scan", r"C:\Windows\escndv\escndv.exe,0"), ("SilverFast 9", r"C:\Program Files\SilverFast 9\SilverFast 9.exe")]);
        let p = profile(&v700(), &facts, &apps);
        assert_eq!(p.kind, DeviceKind::Scanner);
        assert_eq!(p.model, "Epson Perfection V700/V750 Photo");
        assert_eq!(p.vendor.as_deref(), Some("Epson"));
        assert_eq!(p.protocols, vec![Protocol::Vendor]);
        assert_eq!(p.drivers.len(), 1);
        assert!(matches!(&p.access[0], Access::WiaScanner { name } if name.contains("V700")));
        assert_eq!(p.recommendation.mode, Mode::AutoShare);
        assert_eq!(p.recommendation.autoshare, vec![ShareMethod::ScanQueue, ShareMethod::RemoteApp]);
        assert_eq!(p.apps[0].id, "epson-scan");
        assert!(p.apps[0].installed && p.apps[1].installed);
        assert!(p.busy_processes().contains(&"escndv".to_string()));
        assert!(p.busy_processes().iter().any(|x| x == "silverfast*"));
        assert!(!p.busy_processes().iter().any(|x| x.contains("eventmanager")));
    }

    #[test]
    fn debian_scanner_without_backend_warns() {
        let p = profile(&v700(), &HostFacts::default(), &[]);
        assert_eq!(p.recommendation.mode, Mode::Physical);
        assert!(p.warnings.iter().any(|w| w.contains("epson2")));
        let facts = HostFacts { sane_devices: parse_sane_list("device `epson2:libusb:001:004' is a Epson Perfection V700 flatbed scanner\n"), ..Default::default() };
        let p = profile(&v700(), &facts, &[]);
        assert_eq!(p.access, vec![Access::SaneScanner { device: "epson2:libusb:001:004".into() }]);
        assert_eq!(p.recommendation.mode, Mode::AutoShare);
    }

    #[test]
    fn photo_printers_and_queues() {
        let ds620 = UsbDeviceInfo {
            vid: Some(0x1452),
            pid: Some(0x8b01),
            serial: Some("DS6U123456".into()),
            description: "Dai Nippon Printing DS620".into(),
            product: Some("DS620".into()),
            interfaces: vec![iface(0x07, 0x01, 0x02, Some("usblp"))],
            ..Default::default()
        };
        let facts = HostFacts { print_queues: parse_lpstat_v("device for DNP_DS620: usb://Dai%20Nippon%20Printing/DS620?serial=DS6U123456\ndevice for Ufficio: ipp://10.0.0.5/ipp/print\n"), ..Default::default() };
        let p = profile(&ds620, &facts, &installed(&[("DNP Hot Folder Print", r"C:\DNP\HotFolderPrint.exe")]));
        assert_eq!(p.kind, DeviceKind::Printer);
        assert_eq!(p.model, "DNP DS620");
        assert_eq!(p.protocols, vec![Protocol::PrinterClass]);
        assert_eq!(p.access, vec![Access::PrintQueue { name: "DNP_DS620".into() }]);
        assert_eq!(p.recommendation.autoshare, vec![ShareMethod::PrintQueue, ShareMethod::RemoteApp]);

        // Windows: la coda si riconosce dal nome del driver.
        let sld = UsbDeviceInfo { vid: Some(0x04b8), pid: Some(0x1234), description: "EPSON SL-D800 Series".into(), interface_classes: vec![0x07], ..Default::default() };
        let facts = HostFacts { print_queues: parse_windows_printers(r#"{"Name":"Minilab","DriverName":"EPSON SL-D800 Series","PortName":"USB001"}"#), ..Default::default() };
        let p = profile(&sld, &facts, &[]);
        assert_eq!(p.model, "Epson SureLab SL-D800");
        assert_eq!(p.access, vec![Access::PrintQueue { name: "Minilab".into() }]);
        // Order Controller aperto tutto il giorno: App remota sì, "in uso" no
        // (per le stampanti conta la coda di stampa).
        let oc = installed(&[("Epson SureLab Order Controller", r"C:\Program Files\EPSON\OrderController\OrderController.exe")]);
        let p = profile(&sld, &facts, &oc);
        assert!(p.apps.iter().any(|a| a.id == "epson-order-controller" && a.installed));
        assert!(p.busy_processes().is_empty());
        assert_eq!(p.recommendation.autoshare, vec![ShareMethod::PrintQueue, ShareMethod::RemoteApp]);
        // Senza coda: avviso e USB fisico.
        let p = profile(&sld, &HostFacts::default(), &[]);
        assert_eq!(p.recommendation.mode, Mode::Physical);
        assert_eq!(p.warnings.len(), 1);
        // IPP-over-USB: AutoShare senza driver.
        let ipp = UsbDeviceInfo { vid: Some(0x03f0), interfaces: vec![iface(0x07, 0x01, 0x02, None), iface(0x07, 0x01, 0x04, None)], description: "HP LaserJet".into(), ..Default::default() };
        let p = profile(&ipp, &HostFacts::default(), &[]);
        assert!(p.protocols.contains(&Protocol::IppUsb));
        assert_eq!(p.recommendation.mode, Mode::AutoShare);
    }

    #[test]
    fn webcams_cameras_and_shared_devices() {
        let cam = UsbDeviceInfo {
            vid: Some(0x046d),
            pid: Some(0x085e),
            description: "Logitech BRIO".into(),
            interfaces: vec![iface(0x0e, 0x01, 0x00, Some("uvcvideo")), iface(0x0e, 0x02, 0x00, Some("uvcvideo")), iface(0x01, 0x01, 0x00, Some("snd-usb-audio"))],
            ..Default::default()
        };
        let p = profile(&cam, &HostFacts::default(), &installed(&[("OBS Studio", "obs64.exe"), ("Futudent Recording Software", r"C:\Futudent\Futudent.exe")]));
        assert_eq!(p.kind, DeviceKind::Webcam);
        assert_eq!(p.protocols, vec![Protocol::Uvc, Protocol::UsbAudio]);
        assert_eq!(p.access, vec![Access::Camera, Access::Audio]);
        assert!(p.recommendation.autoshare.contains(&ShareMethod::VideoStream));
        assert_eq!(p.apps.iter().filter(|a| a.installed).count(), 2);
        // Generici (OBS) non contano come "in uso" da soli.
        assert_eq!(p.busy_processes(), vec!["futudent*".to_string()]);

        let canon = UsbDeviceInfo { vid: Some(0x04a9), description: "Canon EOS R6".into(), interfaces: vec![iface(0x06, 0x01, 0x01, None)], ..Default::default() };
        let p = profile(&canon, &HostFacts::default(), &[]);
        assert_eq!((p.kind, p.access.clone()), (DeviceKind::StillCamera, vec![Access::Ptp]));

        let mut shared = v700();
        shared.shared = true;
        let p = profile(&shared, &HostFacts::default(), &installed(&[("EPSON Scan", "escndv.exe")]));
        assert_eq!(p.access[0], Access::HeldBySharing);
        assert!(!p.recommendation.autoshare.contains(&ShareMethod::RemoteApp));
    }

    #[test]
    fn pnp_ids() {
        let n = DriverNode { instance_id: r"USB\VID_04B8&PID_012C&MI_01\6&ABC".into(), ..Default::default() };
        assert_eq!(n.ids(), (Some(0x04b8), Some(0x012c), Some(1)));
    }
}
