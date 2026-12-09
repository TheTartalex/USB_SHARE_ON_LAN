//! Riconoscimento del tipo di dispositivo.
//!
//! Funziona anche con modelli mai visti: usa, in ordine di affidabilità,
//! la classe di periferica del sistema operativo, le classi USB delle
//! interfacce, la classe del dispositivo, poi produttore e parole chiave
//! nella descrizione. L'utente può sempre correggere il tipo dalle
//! impostazioni del dispositivo.

use crate::model::{DeviceKind, UsbDeviceInfo};

// Codici di classe USB (usb.org, "Defined Class Codes").
const CLASS_AUDIO: u8 = 0x01;
const CLASS_HID: u8 = 0x03;
const CLASS_STILL_IMAGE: u8 = 0x06;
const CLASS_PRINTER: u8 = 0x07;
const CLASS_MASS_STORAGE: u8 = 0x08;
const CLASS_VIDEO: u8 = 0x0E;
/// Controller senza fili (0xE0, sottoclasse 1, protocollo 1 = Bluetooth).
const CLASS_WIRELESS: u8 = 0xE0;

/// Produttori noti con un solo tipo di prodotto rilevante.
const VENDOR_HINTS: &[(u16, DeviceKind)] = &[
    (0x1452, DeviceKind::Printer), // Dai Nippon Printing (stampanti DNP)
];

/// Classifica un dispositivo. Restituisce il tipo e il motivo (mostrato
/// nell'interfaccia, così l'utente capisce perché è stato riconosciuto così).
pub fn classify(dev: &UsbDeviceInfo) -> (DeviceKind, &'static str) {
    if let Some(k) = dev.os_class.as_deref().and_then(from_os_class) {
        return (k, "classe di periferica di sistema");
    }
    // Schede di rete: solo quelle Wi‑Fi (le Ethernet USB restano «altro»).
    if dev.os_class.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("net")) && from_keywords(&dev.description.to_lowercase()) == Some(DeviceKind::Network) {
        return (DeviceKind::Network, "scheda di rete Wi‑Fi");
    }
    if dev.interfaces.iter().any(|i| i.class == CLASS_WIRELESS && i.subclass == 1 && i.protocol == 1) || (dev.device_class == Some(CLASS_WIRELESS) && dev.description.to_lowercase().contains("bluetooth")) {
        return (DeviceKind::Bluetooth, "classe USB Bluetooth");
    }
    let from_ifaces: Vec<u8> = dev.interfaces.iter().map(|i| i.class).collect();
    let classes = if dev.interface_classes.is_empty() { &from_ifaces } else { &dev.interface_classes };
    if let Some(k) = from_interface_classes(classes) {
        return (k, "classe USB delle interfacce");
    }
    if let Some(k) = dev.device_class.and_then(|c| from_interface_classes(&[c])) {
        return (k, "classe USB del dispositivo");
    }
    let text = dev.description.to_lowercase();
    if let Some(k) = from_keywords(&text) {
        return (k, "descrizione del dispositivo");
    }
    if let Some(vid) = dev.vid {
        if let Some((_, k)) = VENDOR_HINTS.iter().find(|(v, _)| *v == vid) {
            return (*k, "produttore");
        }
    }
    (DeviceKind::Other, "nessun indizio: tipo generico")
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
