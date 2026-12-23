//! Server Mac: riconosce i dispositivi USB collegati e li offre in
//! AutoShare (stampa CUPS, scanner SANE, webcam AVFoundation, dischi).
//!
//! L'USB fisico non c'è: macOS non ha un equivalente di usbipd e non lascia
//! togliere a sé un dispositivo già in uso, quindi [`HostBackend::physical`]
//! dice di no e i client non vedono il pulsante.
//!
//! I dati arrivano da `ioreg` (c'è su ogni Mac): l'albero IOUSB per i
//! dispositivi e i nodi `IOUSBHostInterface` per le classi delle interfacce.

use super::{run, HostBackend, Result};
use crate::model::{UsbDeviceInfo, UsbInterface};
use std::collections::{BTreeMap, HashMap};

pub struct MacHostBackend {
    ioreg: String,
}

impl Default for MacHostBackend {
    fn default() -> Self {
        // Percorso intero: il servizio di launchd ha un PATH ridotto.
        Self { ioreg: "/usr/sbin/ioreg".into() }
    }
}

impl HostBackend for MacHostBackend {
    fn name(&self) -> &'static str {
        "macos"
    }

    fn list(&self) -> Result<Vec<UsbDeviceInfo>> {
        let devices = run(&self.ioreg, &["-p", "IOUSB", "-l", "-w0"])?;
        // Senza le interfacce si riconosce meno, ma l'elenco resta.
        let interfaces = run(&self.ioreg, &["-r", "-c", "IOUSBHostInterface", "-l", "-w0"]).unwrap_or_default();
        Ok(parse(&devices, &interfaces))
    }

    // Su Mac il dispositivo resta sempre al sistema: niente da cambiare.
    fn share(&self, _busid: &str) -> Result<()> {
        Ok(())
    }

    fn unshare(&self, _busid: &str) -> Result<()> {
        Ok(())
    }

    fn disconnect(&self, _busid: &str) -> Result<()> {
        Ok(())
    }

    fn physical(&self) -> bool {
        false
    }
}

/// Proprietà dei nodi di `ioreg -l`, uno per riga «+-o Nome@posizione».
fn nodes(text: &str) -> Vec<HashMap<String, String>> {
    let mut out: Vec<HashMap<String, String>> = Vec::new();
    for line in text.lines() {
        // Le righe annidate cominciano con le linee dell'albero («| | »).
        let l = line.trim_start_matches([' ', '|']);
        if l.starts_with("+-o ") {
            out.push(HashMap::new());
            continue;
        }
        let Some((k, v)) = l.strip_prefix('"').and_then(|x| x.split_once("\" = ")) else { continue };
        if let Some(n) = out.last_mut() {
            n.insert(k.to_string(), v.trim().trim_matches('"').to_string());
        }
    }
    out
}

/// Posizione sul bus nel formato degli altri sistemi: 0x14230000 → «20-2.3».
fn busid(location: u32) -> String {
    let ports: Vec<String> = (0..6).rev().map(|i| (location >> (i * 4)) & 0xf).take_while(|p| *p != 0).map(|p| p.to_string()).collect();
    format!("{}-{}", location >> 24, if ports.is_empty() { "0".into() } else { ports.join(".") })
}

fn parse(devices: &str, interfaces: &str) -> Vec<UsbDeviceInfo> {
    let num = |n: &HashMap<String, String>, k: &str| n.get(k).and_then(|v| v.parse::<u32>().ok());
    let mut by_place: HashMap<u32, BTreeMap<u8, UsbInterface>> = HashMap::new();
    for n in nodes(interfaces) {
        let (Some(at), Some(class)) = (num(&n, "locationID"), num(&n, "bInterfaceClass")) else { continue };
        let number = num(&n, "bInterfaceNumber").unwrap_or(0) as u8;
        by_place.entry(at).or_default().entry(number).or_insert(UsbInterface {
            number,
            class: class as u8,
            subclass: num(&n, "bInterfaceSubClass").unwrap_or(0) as u8,
            protocol: num(&n, "bInterfaceProtocol").unwrap_or(0) as u8,
            driver: None,
        });
    }
    let mut out = Vec::new();
    for n in nodes(devices) {
        let (Some(vid), Some(pid), Some(at)) = (num(&n, "idVendor"), num(&n, "idProduct"), num(&n, "locationID")) else { continue };
        let device_class = num(&n, "bDeviceClass").map(|c| c as u8);
        // Hub e pezzi interni del Mac (tastiera, sensori) non si condividono.
        if device_class == Some(0x09) || n.get("Built-In").is_some_and(|v| v == "Yes") {
            continue;
        }
        let text = |keys: [&str; 2]| keys.iter().find_map(|k| n.get(*k)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        let (vid, pid) = (vid as u16, pid as u16);
        let manufacturer = text(["USB Vendor Name", "kUSBVendorString"]);
        let product = text(["USB Product Name", "kUSBProductString"]);
        let busid = busid(at);
        let ids = crate::usbids::display_name(vid, pid);
        let description = match (manufacturer.clone(), product.clone()) {
            // «EPSON» + «EPSON Perfection V700»: il nome una volta sola.
            (Some(m), Some(p)) if p.to_lowercase().starts_with(&m.to_lowercase()) => p,
            (Some(m), Some(p)) => format!("{m} {p}"),
            (None, Some(p)) => ids.unwrap_or(p),
            (Some(m), None) => ids.unwrap_or(m),
            (None, None) => ids.unwrap_or_else(|| crate::tr!(format!("Dispositivo USB {busid}"), format!("USB device {busid}"))),
        };
        let interfaces: Vec<UsbInterface> = by_place.remove(&at).unwrap_or_default().into_values().collect();
        out.push(UsbDeviceInfo {
            busid,
            vid: Some(vid),
            pid: Some(pid),
            serial: text(["USB Serial Number", "kUSBSerialNumberString"]),
            description,
            device_class,
            interface_classes: interfaces.iter().map(|i| i.class).collect(),
            interfaces,
            manufacturer,
            product,
            ..Default::default()
        });
    }
    out.sort_by(|a, b| a.busid.cmp(&b.busid));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::classify;
    use crate::model::DeviceKind;

    const DEVICES: &str = r#"+-o Root  <class IORegistryEntry, id 0x100000100, retain 38>
  +-o AppleT8112USBXHCI@00000000  <class AppleT8112USBXHCI, id 0x100000500, registered, matched, active, busy 0 (0 ms), retain 60>
  | {
  |   "locationID" = 0
  | }
  | 
  +-o AppleT8112USBXHCI@01000000  <class AppleT8112USBXHCI, id 0x100000501, registered, matched, active, busy 0 (0 ms), retain 60>
    | {
    |   "locationID" = 16777216
    | }
    | 
    +-o USB2.0 Hub@01100000  <class IOUSBHostDevice, id 0x100000601, registered, matched, active, busy 0 (2 ms), retain 30>
      | {
      |   "sessionID" = 1
      |   "USB Product Name" = "USB2.0 Hub"
      |   "idProduct" = 1552
      |   "bDeviceClass" = 9
      |   "idVendor" = 1507
      |   "locationID" = 17825792
      | }
      | 
      +-o DS620@01120000  <class IOUSBHostDevice, id 0x100000602, registered, matched, active, busy 0 (2 ms), retain 30>
      |   {
      |     "USB Product Name" = "DS620"
      |     "USB Vendor Name" = "Dai Nippon Printing"
      |     "USB Serial Number" = "ABC123"
      |     "idProduct" = 1
      |     "bDeviceClass" = 0
      |     "idVendor" = 5202
      |     "locationID" = 17956864
      |   }
      |   
      +-o USB HD Webcam@01130000  <class IOUSBHostDevice, id 0x100000603, registered, matched, active, busy 0 (2 ms), retain 30>
          {
            "kUSBProductString" = "USB HD Webcam"
            "idProduct" = 2
            "bDeviceClass" = 239
            "idVendor" = 2
            "locationID" = 18022400
          }
"#;
    const INTERFACES: &str = r#"+-o IOUSBHostInterface@0  <class IOUSBHostInterface, id 0x100000700, registered, matched, active, busy 0 (0 ms), retain 8>
    {
      "bInterfaceClass" = 7
      "bInterfaceSubClass" = 1
      "bInterfaceProtocol" = 2
      "bInterfaceNumber" = 0
      "locationID" = 17956864
      "idVendor" = 5202
    }

+-o Video Control@0  <class IOUSBHostInterface, id 0x100000701, registered, matched, active, busy 0 (0 ms), retain 8>
    {
      "bInterfaceClass" = 14
      "bInterfaceSubClass" = 1
      "bInterfaceNumber" = 0
      "locationID" = 18022400
    }
"#;

    #[test]
    fn reads_devices_behind_a_hub() {
        let l = parse(DEVICES, INTERFACES);
        assert_eq!(l.len(), 2, "{l:?}");
        assert_eq!((l[0].busid.as_str(), l[0].serial.as_deref()), ("1-1.2", Some("ABC123")));
        assert_eq!(l[0].description, "Dai Nippon Printing DS620");
        assert_eq!((l[0].vid, l[0].pid), (Some(0x1452), Some(1)));
        assert_eq!(classify(&l[0]).0, DeviceKind::Printer);
        assert_eq!(l[1].busid, "1-1.3");
        assert_eq!(classify(&l[1]).0, DeviceKind::Webcam);
        // Il dispositivo resta al Mac: niente USB fisico.
        assert!(!MacHostBackend::default().physical());
    }

    #[test]
    fn positions_like_other_systems() {
        assert_eq!(busid(0x1423_0000), "20-2.3");
        assert_eq!(busid(0x0110_0000), "1-1");
        assert_eq!(busid(0x0100_0000), "1-0");
    }
}
