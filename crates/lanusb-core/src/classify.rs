//! Riconoscimento del tipo di dispositivo.
//!
//! Funziona anche con modelli mai visti: usa, in ordine di affidabilità,
//! la classe di periferica del sistema operativo, le classi USB delle
//! interfacce, la classe del dispositivo, poi produttore e parole chiave
//! nella descrizione. L'utente può sempre correggere il tipo dalle
//! impostazioni del dispositivo.

use crate::model::{DeviceKind, Function, UsbDeviceInfo};

// Codici di classe USB (usb.org, "Defined Class Codes").
const CLASS_AUDIO: u8 = 0x01;
const CLASS_HID: u8 = 0x03;
const CLASS_STILL_IMAGE: u8 = 0x06;
const CLASS_PRINTER: u8 = 0x07;
const CLASS_MASS_STORAGE: u8 = 0x08;
const CLASS_COMM: u8 = 0x02;
const CLASS_CDC_DATA: u8 = 0x0A;
const CLASS_SMART_CARD: u8 = 0x0B;
const CLASS_VIDEO: u8 = 0x0E;
const CLASS_VENDOR: u8 = 0xFF;
/// Controller senza fili (0xE0, sottoclasse 1, protocollo 1 = Bluetooth).
const CLASS_WIRELESS: u8 = 0xE0;

/// Produttori noti con un solo tipo di prodotto rilevante.
const VENDOR_HINTS: &[(u16, DeviceKind)] = &[
    (0x1452, DeviceKind::Printer), // Dai Nippon Printing (stampanti DNP)
];

/// Il motivo è solo un indizio: un modello noto nel catalogo vale di più.
pub fn is_guess(reason: &str) -> bool {
    reason == crate::tr!("descrizione del dispositivo", "device description") || reason == crate::tr!("produttore", "manufacturer")
}

/// Classifica un dispositivo. Restituisce il tipo e il motivo (mostrato
/// nell'interfaccia, così l'utente capisce perché è stato riconosciuto così).
pub fn classify(dev: &UsbDeviceInfo) -> (DeviceKind, &'static str) {
    // Chiavi di licenza: anche quando si presentano come HID o disco restano
    // un dispositivo generico, solo in USB fisico.
    if dev.vid.is_some_and(|v| crate::special::LICENSE_KEY_VIDS.iter().any(|(x, _)| *x == v)) {
        return (DeviceKind::Other, crate::tr!("chiave hardware di licenza", "hardware license key"));
    }
    if let Some(k) = dev.os_class.as_deref().and_then(from_os_class) {
        return (k, crate::tr!("classe di periferica di sistema", "system device class"));
    }
    // Schede di rete: solo quelle Wi‑Fi (le Ethernet USB restano «altro»).
    if dev.os_class.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("net")) && from_keywords(&dev.description.to_lowercase()) == Some(DeviceKind::Network) {
        return (DeviceKind::Network, crate::tr!("scheda di rete Wi‑Fi", "Wi‑Fi network adapter"));
    }
    if dev.interfaces.iter().any(|i| i.class == CLASS_WIRELESS && i.subclass == 1 && i.protocol == 1) || (dev.device_class == Some(CLASS_WIRELESS) && dev.description.to_lowercase().contains("bluetooth")) {
        return (DeviceKind::Bluetooth, crate::tr!("classe USB Bluetooth", "Bluetooth USB class"));
    }
    let from_ifaces: Vec<u8> = dev.interfaces.iter().map(|i| i.class).collect();
    let classes = if dev.interface_classes.is_empty() { &from_ifaces } else { &dev.interface_classes };
    if let Some(k) = from_interface_classes(classes) {
        return (k, crate::tr!("classe USB delle interfacce", "USB class of the interfaces"));
    }
    // Lettore di smart card (CCID): non è un disco anche se si chiama
    // «card reader». Resta un dispositivo generico, solo in USB fisico.
    if classes.contains(&CLASS_SMART_CARD) {
        return (DeviceKind::Other, crate::tr!("lettore di smart card (CCID)", "smart card reader (CCID)"));
    }
    if let Some(k) = dev.device_class.and_then(|c| from_interface_classes(&[c])) {
        return (k, crate::tr!("classe USB del dispositivo", "USB class of the device"));
    }
    let text = dev.description.to_lowercase();
    if let Some(k) = from_keywords(&text) {
        return (k, crate::tr!("descrizione del dispositivo", "device description"));
    }
    if let Some(vid) = dev.vid {
        if let Some((_, k)) = VENDOR_HINTS.iter().find(|(v, _)| *v == vid) {
            return (*k, crate::tr!("produttore", "manufacturer"));
        }
    }
    (DeviceKind::Other, crate::tr!("nessun indizio: tipo generico", "no clue: generic type"))
}

/// Parole che indicano una multifunzione (stampa e scansione insieme).
const MFP_WORDS: &[&str] = &[
    "mfp", "all-in-one", "all in one", "multifunction", "multifunzione", "multi-function", "officejet", "envy", "smart tank", "deskjet", "laserjet pro m", "mfc-", "dcp-", "pixma", "i-sensys mf",
    "imageclass mf", "scx-", "workforce", "ecotank", "expression home", "expression premium", "xp-", "et-", "wf-", "l3", "l4", "l5", "l6", "maxify", "taskalfa", "ecosys m", "versalink", "workcentre",
    "mf6", "mf7", "mf4", "mf2", "imagerunner", "bizhub", "aficio", "mx-", "scanner",
];

/// Funzioni del dispositivo, dalla principale (il tipo) alle altre che le
/// interfacce USB rivelano. Una multifunzione con l'interfaccia del
/// produttore (0xFF) accanto a quella di stampa ha anche lo scanner: è il
/// modo in cui HP, Epson, Canon e Brother espongono la scansione.
pub fn functions(dev: &UsbDeviceInfo, kind: DeviceKind) -> Vec<Function> {
    let mut v: Vec<Function> = Vec::new();
    let mut add = |f: Function| {
        if !v.contains(&f) {
            v.push(f);
        }
    };
    if let Some(f) = main_function(kind) {
        add(f);
    }
    let text = format!("{} {}", dev.description, dev.product.as_deref().unwrap_or("")).to_lowercase();
    let mfp = MFP_WORDS.iter().any(|w| text.contains(w));
    let ifaces: Vec<(u8, u8, u8)> = if dev.interfaces.is_empty() { dev.interface_classes.iter().map(|c| (*c, 0, 0)).collect() } else { dev.interfaces.iter().map(|i| (i.class, i.subclass, i.protocol)).collect() };
    let printer = ifaces.iter().any(|i| i.0 == CLASS_PRINTER);
    for &(class, sub, proto) in &ifaces {
        match class {
            CLASS_PRINTER => add(Function::Print),
            CLASS_STILL_IMAGE if kind == DeviceKind::StillCamera || !printer => add(if kind == DeviceKind::Scanner { Function::Scan } else { Function::Camera }),
            CLASS_STILL_IMAGE => add(Function::Scan),
            CLASS_MASS_STORAGE => add(if kind == DeviceKind::Storage { Function::Storage } else { Function::CardReader }),
            CLASS_VIDEO => add(Function::Video),
            // Solo il controllo audio (sottoclasse 1), una volta.
            CLASS_AUDIO if sub == 1 || sub == 0 => add(Function::Audio),
            CLASS_HID => add(Function::Input),
            CLASS_SMART_CARD => add(Function::SmartCard),
            // Comunicazione: in una stampante è il fax, altrove una seriale.
            CLASS_COMM | CLASS_CDC_DATA if printer => add(Function::Fax),
            CLASS_COMM if sub == 2 => add(Function::Serial),
            CLASS_WIRELESS if sub == 1 && proto == 1 => add(Function::Bluetooth),
            CLASS_VENDOR if printer && (mfp || kind == DeviceKind::Scanner) => add(Function::Scan),
            _ => {}
        }
    }
    // Scanner via IPP sulla USB (07/01/04, eSCL) nelle multifunzione recenti.
    if printer && mfp && ifaces.contains(&(CLASS_PRINTER, 1, 4)) {
        add(Function::Scan);
    }
    // Adattatori seriali del produttore (FTDI, Prolific, CH340, CP210x).
    if matches!(dev.vid, Some(0x0403 | 0x067b | 0x1a86 | 0x10c4)) && ifaces.iter().all(|i| i.0 == CLASS_VENDOR || i.0 == CLASS_COMM || i.0 == CLASS_CDC_DATA) {
        add(Function::Serial);
    }
    v
}

fn main_function(kind: DeviceKind) -> Option<Function> {
    Some(match kind {
        DeviceKind::Printer => Function::Print,
        DeviceKind::Scanner => Function::Scan,
        DeviceKind::Webcam => Function::Video,
        DeviceKind::StillCamera => Function::Camera,
        DeviceKind::Storage => Function::Storage,
        DeviceKind::Audio => Function::Audio,
        DeviceKind::Input => Function::Input,
        DeviceKind::Bluetooth => Function::Bluetooth,
        DeviceKind::Network => Function::Network,
        DeviceKind::Other => return None,
    })
}

fn from_os_class(c: &str) -> Option<DeviceKind> {
    match c.to_ascii_lowercase().as_str() {
        "printer" | "printqueue" => Some(DeviceKind::Printer),
        "camera" => Some(DeviceKind::Webcam),
        // "Image" su Windows raccoglie scanner e fotocamere WIA: decide la
        // descrizione, altrimenti si va per scanner.
        "image" => None,
        "wpd" => Some(DeviceKind::StillCamera),
        "diskdrive" | "usbstor" => Some(DeviceKind::Storage),
        "media" | "audioendpoint" => Some(DeviceKind::Audio),
        "hidclass" | "keyboard" | "mouse" => Some(DeviceKind::Input),
        "bluetooth" => Some(DeviceKind::Bluetooth),
        _ => None,
    }
}

fn from_interface_classes(classes: &[u8]) -> Option<DeviceKind> {
    // Ordine di precedenza: una webcam ha anche interfacce audio, una
    // multifunzione ha stampante e immagine. Vince la funzione principale.
    let has = |c| classes.contains(&c);
    if has(CLASS_PRINTER) {
        Some(DeviceKind::Printer)
    } else if has(CLASS_VIDEO) {
        Some(DeviceKind::Webcam)
    } else if has(CLASS_STILL_IMAGE) {
        Some(DeviceKind::StillCamera)
    } else if has(CLASS_MASS_STORAGE) {
        Some(DeviceKind::Storage)
    } else if has(CLASS_AUDIO) {
        Some(DeviceKind::Audio)
    } else if has(CLASS_HID) {
        Some(DeviceKind::Input)
    } else {
        None
    }
}

fn from_keywords(text: &str) -> Option<DeviceKind> {
    const RULES: &[(&[&str], DeviceKind)] = &[
        (&["bluetooth"], DeviceKind::Bluetooth),
        (&["wi-fi", "wifi", "wlan", "802.11", "wireless lan", "wireless network", "wireless adapter", "rtl8812", "rtl8811", "rtl8188", "rtl8192", "mt7601", "mt7612", "ralink", "atheros ar9271", "dual band wireless"], DeviceKind::Network),
        (&["scanner", "scan", "perfection", "scansione"], DeviceKind::Scanner),
        (&["printer", "stampante", "surelab", "print"], DeviceKind::Printer),
        (&["webcam", "web cam", "video", "uvc", "intraoral", "intraorale", "camera usb", "usb camera"], DeviceKind::Webcam),
        (&["camera", "fotocamera", "ptp", "mtp", "eos", "nikon", "alpha"], DeviceKind::StillCamera),
        (&["mass storage", "disk", "flash", "card reader"], DeviceKind::Storage),
    ];
    RULES
        .iter()
        .find(|(words, _)| words.iter().any(|w| text.contains(w)))
        .map(|(_, k)| *k)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(desc: &str) -> UsbDeviceInfo {
        UsbDeviceInfo {
            busid: "1-1".into(),
            vid: None,
            pid: None,
            serial: None,
            description: desc.into(),
            device_class: None,
            interface_classes: vec![],
            os_class: None,
            shared: false,
            attached_client: None,
            ..Default::default()
        }
    }

    fn iface(class: u8, subclass: u8, protocol: u8) -> crate::model::UsbInterface {
        crate::model::UsbInterface { number: 0, class, subclass, protocol, driver: None }
    }

    #[test]
    fn multifunction_has_scan_fax_and_cards() {
        // Epson EcoTank: stampa (anche IPP-USB), scanner del produttore, lettore di schede.
        let mut d = dev("EPSON ET-2850 Series");
        d.interfaces = vec![iface(0xFF, 0xFF, 0xFF), iface(0x07, 0x01, 0x02), iface(0x08, 0x06, 0x50), iface(0x07, 0x01, 0x04)];
        let k = classify(&d).0;
        assert_eq!(k, DeviceKind::Printer);
        assert_eq!(functions(&d, k), vec![Function::Print, Function::Scan, Function::CardReader]);
        // Brother MFC con fax.
        let mut d = dev("Brother MFC-L2710DW");
        d.interfaces = vec![iface(0x07, 0x01, 0x02), iface(0xFF, 0xFF, 0xFF), iface(0x02, 0x02, 0x01)];
        assert_eq!(functions(&d, DeviceKind::Printer), vec![Function::Print, Function::Scan, Function::Fax]);
        // Stampante fotografica: niente scanner anche con l'interfaccia del produttore.
        let mut d = dev("DNP DS620");
        d.interfaces = vec![iface(0x07, 0x01, 0x02), iface(0xFF, 0x00, 0x00)];
        assert_eq!(functions(&d, DeviceKind::Printer), vec![Function::Print]);
    }

    #[test]
    fn other_functions() {
        let mut d = dev("HD Pro Webcam C920");
        d.interfaces = vec![iface(0x0E, 1, 0), iface(0x0E, 2, 0), iface(0x01, 1, 0), iface(0x01, 2, 0)];
        assert_eq!(functions(&d, DeviceKind::Webcam), vec![Function::Video, Function::Audio]);
        let mut d = dev("Smart Card Reader");
        d.interfaces = vec![iface(0x0B, 0, 0)];
        assert_eq!(functions(&d, classify(&d).0), vec![Function::SmartCard]);
        let mut d = dev("USB Serial");
        d.vid = Some(0x1a86);
        d.interfaces = vec![iface(0xFF, 1, 2)];
        assert_eq!(functions(&d, DeviceKind::Other), vec![Function::Serial]);
        let mut d = dev("NIKON DSC D850");
        d.interfaces = vec![iface(0x06, 1, 1)];
        assert_eq!(functions(&d, classify(&d).0), vec![Function::Camera]);
    }

    #[test]
    fn interface_class_wins_over_description() {
        let mut d = dev("Something Scanner");
        d.interface_classes = vec![0x07];
        assert_eq!(classify(&d).0, DeviceKind::Printer);
    }

    #[test]
    fn webcam_with_microphone_is_webcam() {
        let mut d = dev("HD Pro");
        d.interface_classes = vec![0x01, 0x0E, 0x01];
        assert_eq!(classify(&d).0, DeviceKind::Webcam);
    }

    #[test]
    fn epson_scanner_by_description() {
        // Lo V700 espone un'interfaccia vendor-specific (0xFF): decide la descrizione.
        let mut d = dev("EPSON Perfection V700");
        d.interface_classes = vec![0xFF];
        assert_eq!(classify(&d).0, DeviceKind::Scanner);
    }

    #[test]
    fn surelab_is_printer() {
        assert_eq!(classify(&dev("EPSON SureLab SL-D800")).0, DeviceKind::Printer);
    }

    #[test]
    fn dnp_vendor_hint() {
        let mut d = dev("USB device");
        d.vid = Some(0x1452);
        assert_eq!(classify(&d).0, DeviceKind::Printer);
    }

    #[test]
    fn windows_camera_class() {
        let mut d = dev("Dispositivo USB composito");
        d.os_class = Some("Camera".into());
        assert_eq!(classify(&d).0, DeviceKind::Webcam);
    }

    #[test]
    fn unknown_device_is_other() {
        assert_eq!(classify(&dev("Dispositivo USB")).0, DeviceKind::Other);
    }
}
