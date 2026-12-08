//! Server Windows con usbipd-win (https://github.com/dorssel/usbipd-win).

use super::{run, BackendError, HostBackend, Result};
use crate::model::UsbDeviceInfo;
use serde::Deserialize;

pub struct UsbipdBackend {
    exe: String,
}

impl Default for UsbipdBackend {
    fn default() -> Self {
        Self { exe: "usbipd".into() }
    }
}

impl UsbipdBackend {
    pub fn with_exe(exe: impl Into<String>) -> Self {
        Self { exe: exe.into() }
    }
}

impl HostBackend for UsbipdBackend {
    fn name(&self) -> &'static str {
        "usbipd-win"
    }

    fn list(&self) -> Result<Vec<UsbDeviceInfo>> {
        let out = run(&self.exe, &["state"])?;
        parse_state(&out).map_err(|detail| BackendError::Parse { cmd: "usbipd state".into(), detail })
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
    let st: State = serde_json::from_str(json).map_err(|e| e.to_string())?;
    Ok(st
        .devices
        .into_iter()
        // Senza BusId il dispositivo è ricordato ma non collegato ora.
        .filter_map(|d| {
            let busid = d.bus_id?;
            let (vid, pid, serial) = d.instance_id.as_deref().map(parse_instance_id).unwrap_or((None, None, None));
            Some(UsbDeviceInfo {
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
            })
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
