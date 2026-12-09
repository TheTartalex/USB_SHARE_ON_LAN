//! Server Windows con usbipd-win (https://github.com/dorssel/usbipd-win).

use super::{run, BackendError, HostBackend, Result};
use crate::model::UsbDeviceInfo;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::Mutex;

pub struct UsbipdBackend {
    exe: String,
    /// Nomi da Gestione dispositivi, per InstanceId (si leggono una volta).
    names: Mutex<HashMap<String, PnpNames>>,
}

impl Default for UsbipdBackend {
    fn default() -> Self {
        Self::with_exe("usbipd")
    }
}

impl UsbipdBackend {
    pub fn with_exe(exe: impl Into<String>) -> Self {
        Self { exe: exe.into(), names: Mutex::default() }
    }

    /// Nomi veri dei dispositivi: usbipd riporta la descrizione del driver
    /// («USB Printing Support», «USB Input Device»...), Gestione dispositivi
    /// sa anche cosa dichiara il dispositivo e come si chiamano stampante,
    /// scanner, disco o webcam collegati.
    fn enrich(&self, devs: &mut [(UsbDeviceInfo, Option<String>)]) {
        let missing: Vec<String> = {
            let cache = self.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            devs.iter().filter_map(|(_, id)| id.clone()).filter(|id| !cache.contains_key(id)).collect()
        };
        if !missing.is_empty() && cfg!(windows) {
            match run("powershell", &["-NoProfile", "-NonInteractive", "-Command", &pnp_names_script(&missing)]) {
                Ok(out) => {
                    let found = parse_pnp_names(&out);
                    let mut cache = self.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    for id in missing {
                        let n = found.get(&id.to_ascii_uppercase()).cloned().unwrap_or_default();
                        cache.insert(id, n);
                    }
                }
                Err(e) => tracing::debug!("nomi da Gestione dispositivi non letti: {e}"),
            }
        }
        let cache = self.names.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        for (info, id) in devs.iter_mut() {
            if let Some(n) = id.as_ref().and_then(|id| cache.get(id)) {
                apply_names(info, n);
            }
        }
    }
}

/// Nomi di un dispositivo in Gestione dispositivi.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PnpNames {
    /// «Descrizione dispositivo riportata dal bus» (la stringa del prodotto).
    pub bus: Option<String>,
    /// Dispositivi figli: (classe, nome), es. ("Printer", "DS620").
    pub children: Vec<(String, String)>,
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Script PowerShell: per ogni InstanceId, descrizione dal bus e figli
/// (fino a tre livelli). Funziona anche per i dispositivi non presenti
/// (per esempio collegati in quel momento a una postazione).
pub fn pnp_names_script(ids: &[String]) -> String {
    let list = ids.iter().map(|i| ps_quote(i)).collect::<Vec<_>>().join(",");
    format!(
        r#"$ErrorActionPreference='SilentlyContinue'
$r = foreach ($id in @({list})) {{
  $bus = (Get-PnpDeviceProperty -InstanceId $id -KeyName 'DEVPKEY_Device_BusReportedDeviceDesc').Data
  $kids = @(); $todo = @($id)
  for ($i = 0; $i -lt 3 -and $todo.Count -gt 0; $i++) {{
    $next = @()
    foreach ($t in $todo) {{ $k = (Get-PnpDeviceProperty -InstanceId $t -KeyName 'DEVPKEY_Device_Children').Data; if ($k) {{ $next += $k }} }}
    $kids += $next; $todo = $next
  }}
  $ch = @(foreach ($k in $kids) {{ $d = Get-PnpDevice -InstanceId $k; if ($d) {{ [pscustomobject]@{{ class = [string]$d.Class; name = [string]$d.FriendlyName }} }} }})
  [pscustomobject]@{{ id = $id; bus = [string]$bus; children = $ch }}
}}
ConvertTo-Json -InputObject @($r) -Depth 4 -Compress"#
    )
}

/// Legge l'uscita di [`pnp_names_script`] (chiavi in maiuscolo).
pub fn parse_pnp_names(json: &str) -> HashMap<String, PnpNames> {
    let mut out = HashMap::new();
    let v: serde_json::Value = serde_json::from_str(json.trim()).unwrap_or_default();
    let items = match v {
        serde_json::Value::Array(a) => a,
        o @ serde_json::Value::Object(_) => vec![o],
        _ => vec![],
    };
    let text = |v: &serde_json::Value| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    for it in items {
        let Some(id) = it.get("id").and_then(text) else { continue };
        let kids = match it.get("children") {
            Some(serde_json::Value::Array(a)) => a.clone(),
            Some(o @ serde_json::Value::Object(_)) => vec![o.clone()],
            _ => vec![],
        };
        let children = kids.iter().filter_map(|c| Some((c.get("class").and_then(text).unwrap_or_default(), c.get("name").and_then(text)?))).collect();
        out.insert(id.to_ascii_uppercase(), PnpNames { bus: it.get("bus").and_then(text), children });
    }
    out
}

/// Nomi dei driver generici di Windows (in inglese e in italiano): non
/// dicono quale dispositivo è.
fn is_generic(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    const GENERIC: &[&str] = &[
        "usb input device",
        "usb printing support",
        "usb mass storage device",
        "usb composite device",
        "usb video device",
        "usb audio device",
        "usb device",
        "usb receiver",
        "hid keyboard device",
        "periferica di input usb",
        "dispositivo di input usb",
        "supporto per stampa usb",
        "supporto stampa usb",
        "dispositivo di archiviazione di massa usb",
        "dispositivo usb composito",
        "periferica video usb",
        "dispositivo video usb",
        "periferica usb",
        "dispositivo usb",
        "dispositivo tastiera hid",
        "tastiera hid",
    ];
    n.is_empty() || GENERIC.contains(&n.as_str()) || n.starts_with("hid-compliant") || n.contains("conforme a hid") || n.contains("compatibile hid") || n.starts_with("usb root hub") || n == "unknown usb device"
}

/// Classe Windows più significativa tra quelle dei figli.
fn main_class(children: &[(String, String)]) -> Option<&str> {
    const ORDER: &[&str] = &["Printer", "PrintQueue", "Camera", "Image", "WPD", "DiskDrive", "Bluetooth", "MEDIA", "Keyboard", "Mouse", "HIDClass"];
    ORDER.iter().find(|c| children.iter().any(|(k, _)| k.eq_ignore_ascii_case(c))).copied()
}

/// Sceglie il nome da mostrare e la classe di periferica.
pub fn apply_names(info: &mut UsbDeviceInfo, n: &PnpNames) {
    if let Some(b) = &n.bus {
        info.product.get_or_insert_with(|| b.clone());
    }
    let class = main_class(&n.children);
    if info.os_class.is_none() {
        info.os_class = class.map(str::to_string);
    }
    // Il nome del figlio principale (stampante, scanner, disco, webcam).
    let child = class.and_then(|c| n.children.iter().find(|(k, name)| k.eq_ignore_ascii_case(c) && !is_generic(name))).map(|(_, name)| {
        let name = name.trim();
        // «SanDisk Ultra USB Device» → «SanDisk Ultra».
        name.strip_suffix(" USB Device").or_else(|| name.strip_suffix(" Dispositivo USB")).unwrap_or(name).trim().to_string()
    });
    let bus = n.bus.clone().filter(|b| !is_generic(b));
    let hint = format!("{} {}", bus.as_deref().unwrap_or(""), child.as_deref().unwrap_or(""));
    let known = crate::catalog::known_model(info.vid, info.pid, &hint).filter(|m| !m.product_hint.is_empty() || m.pid.is_some());
    let chosen = known
        .map(|m| m.name.to_string())
        .or(child)
        .or(bus)
        .or_else(|| match class {
            Some("Keyboard") => Some(crate::tr!("Tastiera USB", "USB keyboard").to_string()),
            Some("Mouse") => Some("Mouse USB".to_string()),
            _ => None,
        })
        .or_else(|| crate::catalog::known_model(info.vid, info.pid, "").map(|m| m.name.to_string()))
        // Ultima risorsa: l'elenco pubblico usb.ids.
        .or_else(|| crate::usbids::display_name(info.vid?, info.pid?));
    let Some(mut name) = chosen.filter(|c| !c.trim().is_empty()) else { return };
    // Il produttore davanti, se manca: «DS620» → «DNP DS620».
    if let Some(v) = info.vid.and_then(crate::catalog::vendor_name).map(str::to_string).or_else(|| info.vid.and_then(crate::usbids::vendor).map(crate::usbids::brand)) {
        let v = v.as_str();
        let brand = v.split_whitespace().next().unwrap_or(v);
        if !name.to_lowercase().contains(&brand.to_lowercase()) && brand.len() > 1 {
            name = format!("{brand} {name}");
        }
    }
    if is_generic(&info.description) || info.description.trim().is_empty() || info.description != name {
        info.description = name;
    }
}

impl HostBackend for UsbipdBackend {
    fn name(&self) -> &'static str {
        "usbipd-win"
    }

    fn list(&self) -> Result<Vec<UsbDeviceInfo>> {
        let out = run(&self.exe, &["state"])?;
        let mut devs = parse_state_ids(&out).map_err(|detail| BackendError::Parse { cmd: "usbipd state".into(), detail })?;
        self.enrich(&mut devs);
        Ok(devs.into_iter().map(|(d, _)| d).collect())
    }

    fn share(&self, busid: &str) -> Result<()> {
        run(&self.exe, &["bind", "--busid", busid]).map(drop)
    }

    fn unshare(&self, busid: &str) -> Result<()> {
        run(&self.exe, &["unbind", "--busid", busid]).map(drop)
    }

    fn disconnect(&self, busid: &str) -> Result<()> {
        run(&self.exe, &["detach", "--busid", busid]).map(drop)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    devices: Vec<StateDevice>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct StateDevice {
    bus_id: Option<String>,
    #[serde(rename = "ClientIPAddress")]
    client_ip_address: Option<String>,
    description: Option<String>,
    instance_id: Option<String>,
    persisted_guid: Option<String>,
}

/// Interpreta l'uscita JSON di `usbipd state`.
pub fn parse_state(json: &str) -> std::result::Result<Vec<UsbDeviceInfo>, String> {
    parse_state_ids(json).map(|v| v.into_iter().map(|(d, _)| d).collect())
}

/// Come [`parse_state`], con l'InstanceId di Windows di ciascuno.
pub fn parse_state_ids(json: &str) -> std::result::Result<Vec<(UsbDeviceInfo, Option<String>)>, String> {
    let st: State = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(st
        .devices
        .into_iter()
        // Senza BusId il dispositivo è ricordato ma non collegato ora.
        .filter_map(|d| {
            let busid = d.bus_id?;
            let (vid, pid, serial) = d.instance_id.as_deref().map(parse_instance_id).unwrap_or((None, None, None));
            Some((UsbDeviceInfo {
                busid,
                vid,
                pid,
                serial,
                description: d.description.unwrap_or_default(),
                device_class: None,
                interface_classes: vec![],
                os_class: None,
                shared: d.persisted_guid.is_some(),
                attached_client: d.client_ip_address.filter(|s| !s.is_empty()),
                ..Default::default()
            }, d.instance_id))
        })
        .collect())
}

/// `USB\VID_04B8&PID_012C\5&1A2B3C&0&4` → (04B8, 012C, None).
/// L'ultima parte è il numero di serie solo se non contiene `&`
/// (Windows genera un identificativo con `&` per i dispositivi senza serie).
pub fn parse_instance_id(id: &str) -> (Option<u16>, Option<u16>, Option<String>) {
    let parts: Vec<&str> = id.split('\\').collect();
    let hw = parts.get(1).copied().unwrap_or("");
    let field = |name: &str| {
        hw.split('&')
            .find_map(|f| f.strip_prefix(name))
            .and_then(|v| u16::from_str_radix(v.get(..4).unwrap_or(v), 16).ok())
    };
    let serial = parts.get(2).filter(|s| !s.contains('&') && !s.is_empty()).map(|s| s.to_string());
    (field("VID_"), field("PID_"), serial)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "Devices": [
        {"BusId":"1-4","ClientIPAddress":null,"Description":"EPSON Perfection V700","InstanceId":"USB\\VID_04B8&PID_012C\\5&1A2B3C&0&4","IsForced":false,"PersistedGuid":"0b9b0e5a-1111-2222-3333-444455556666","StubInstanceId":null},
        {"BusId":"2-1","ClientIPAddress":"192.168.1.21","Description":"DS620","InstanceId":"USB\\VID_1452&PID_8B01\\DS6XXXX123","IsForced":false,"PersistedGuid":"aa","StubInstanceId":"x"},
        {"BusId":null,"ClientIPAddress":null,"Description":"Old device","InstanceId":"USB\\VID_0001&PID_0002\\1","IsForced":false,"PersistedGuid":"bb","StubInstanceId":null},
        {"BusId":"3-3","ClientIPAddress":null,"Description":"HD Webcam","InstanceId":"USB\\VID_046D&PID_085E&MI_00\\6&2&0&0000","IsForced":false,"PersistedGuid":null,"StubInstanceId":null}
      ]
    }"#;

    #[test]
    fn real_names_from_device_manager() {
        let json = r#"[{"id":"USB\\VID_1452&PID_9201\\DS6XX1","bus":"DS620","children":[{"class":"Printer","name":"DS620"}]},
          {"id":"USB\\VID_0781&PID_5581\\4C53","bus":"Ultra","children":{"class":"DiskDrive","name":"SanDisk Ultra USB Device"}},
          {"id":"USB\\VID_046D&PID_C52B\\5&1","bus":"USB Receiver","children":[{"class":"HIDClass","name":"USB Input Device"},{"class":"Keyboard","name":"HID Keyboard Device"},{"class":"Mouse","name":"HID-compliant mouse"}]},
          {"id":"USB\\VID_04B8&PID_0151\\X","bus":"","children":[{"class":"Printer","name":"EPSON SL-D800 Series"}]}]"#;
        let n = parse_pnp_names(json);
        let dev = |vid, pid, desc: &str| UsbDeviceInfo { vid: Some(vid), pid: Some(pid), description: desc.into(), ..Default::default() };
        let mut d = dev(0x1452, 0x9201, "USB Printing Support");
        apply_names(&mut d, &n["USB\\VID_1452&PID_9201\\DS6XX1"]);
        assert_eq!(d.description, "DNP DS620");
        assert_eq!(d.os_class.as_deref(), Some("Printer"));
        // Nessun nome utile da Windows: usb.ids (lettore di impronte Synaptics).
        let mut d = dev(0x06cb, 0x00bd, "USB Input Device");
        apply_names(&mut d, &PnpNames { bus: None, children: vec![("HIDClass".into(), "USB Input Device".into())] });
        assert!(d.description.starts_with("Synaptics") && d.description != "USB Input Device", "{}", d.description);
        let mut d = dev(0x0781, 0x5581, "USB Mass Storage Device");
        apply_names(&mut d, &n["USB\\VID_0781&PID_5581\\4C53"]);
        assert_eq!(d.description, "SanDisk Ultra");
        assert_eq!(d.os_class.as_deref(), Some("DiskDrive"));
        let mut d = dev(0x046d, 0xc52b, "USB Input Device");
        apply_names(&mut d, &n["USB\\VID_046D&PID_C52B\\5&1"]);
        assert!(d.description.contains("Logitech"), "{}", d.description);
        assert_eq!(d.os_class.as_deref(), Some("Keyboard"));
        let mut d = dev(0x04b8, 0x0151, "USB Printing Support");
        apply_names(&mut d, &n["USB\\VID_04B8&PID_0151\\X"]);
        assert_eq!(d.description, "Epson SureLab SL-D800");
        assert!(pnp_names_script(&["USB\\VID_1&PID_2\\it's".into()]).contains("'USB\\VID_1&PID_2\\it''s'"));
    }

    #[test]
    fn parses_usbipd_state() {
        let devs = parse_state(SAMPLE).unwrap();
        assert_eq!(devs.len(), 3, "il dispositivo senza BusId non è collegato");
        assert_eq!(devs[0].busid, "1-4");
        assert_eq!((devs[0].vid, devs[0].pid), (Some(0x04b8), Some(0x012c)));
        assert_eq!(devs[0].serial, None);
        assert!(devs[0].shared);
        assert_eq!(devs[1].serial.as_deref(), Some("DS6XXXX123"));
        assert_eq!(devs[1].attached_client.as_deref(), Some("192.168.1.21"));
        assert!(!devs[2].shared);
        assert_eq!(devs[2].pid, Some(0x085e));
    }
}
