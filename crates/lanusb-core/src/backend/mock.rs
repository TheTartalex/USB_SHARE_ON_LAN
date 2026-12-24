//! Dispositivi finti per prove, demo e sviluppo dell'interfaccia:
//! `lanusb server --backend mock`.

use super::client::{ClientBackend, ImportedPort};
use super::{BackendError, HostBackend, Result};
use crate::model::UsbDeviceInfo;
use std::sync::Mutex;

pub struct MockBackend {
    devices: Mutex<Vec<UsbDeviceInfo>>,
}

impl MockBackend {
    pub fn new(devices: Vec<UsbDeviceInfo>) -> Self {
        Self { devices: Mutex::new(devices) }
    }

    /// Il laboratorio tipo: DNP DS620, Epson SL-D800, Epson V700, due webcam,
    /// una chiavetta.
    pub fn sample_lab() -> Self {
        let d = |busid: &str, vid: u16, pid: u16, serial: Option<&str>, desc: &str, ifaces: &[u8]| UsbDeviceInfo {
            busid: busid.into(),
            vid: Some(vid),
            pid: Some(pid),
            serial: serial.map(String::from),
            description: desc.into(),
            device_class: None,
            interface_classes: ifaces.to_vec(),
            os_class: None,
            shared: false,
            attached_client: None,
            ..Default::default()
        };
        let mut list = vec![
            d("2-1", 0x1452, 0x0001, Some("DEMO-DS620"), "DNP DS620", &[0x07]),
            d("3-2", 0x04b8, 0x0001, Some("DEMO-SLD800"), "EPSON SureLab SL-D800", &[0x07]),
            d("1-4", 0x04b8, 0x012c, None, "EPSON Perfection V700", &[0xff]),
            d("1-2", 0x0001, 0x0001, None, "Futudent Camera", &[0x0e, 0x01]),
            d("2-3", 0x0002, 0x0002, Some("DEMO-CAM"), "USB HD Webcam", &[0x0e, 0x01]),
            d("1-6", 0x0781, 0x5581, Some("DEMO-USB"), "SanDisk Ultra USB 3.0", &[0x08]),
        ];
        // Solo per le prove: gli altri esempi contano sei dispositivi.
        if std::env::var_os("LANUSB_MOCK_SERIAL").is_some() {
            list.push(d("1-7", 0x1a86, 0x7523, None, "USB Serial CH340", &[0xff]));
        }
        if std::env::var_os("LANUSB_MOCK_CAMERA").is_some() {
            list.push(d("1-8", 0x04b0, 0x0428, Some("DEMO7000"), "Nikon DSC D7000", &[0x06]));
        }
        Self::new(list)
    }

    pub fn set_attached(&self, busid: &str, client: Option<&str>) {
        if let Some(d) = self.devices.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter_mut().find(|d| d.busid == busid) {
            d.attached_client = client.map(String::from);
        }
    }

    pub fn unplug(&self, busid: &str) {
        self.devices.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|d| d.busid != busid);
    }
}

impl HostBackend for MockBackend {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn list(&self) -> Result<Vec<UsbDeviceInfo>> {
        Ok(self.devices.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
    }

    fn share(&self, busid: &str) -> Result<()> {
        self.with(busid, |d| d.shared = true)
    }

    fn unshare(&self, busid: &str) -> Result<()> {
        self.with(busid, |d| {
            d.shared = false;
            d.attached_client = None;
        })
    }

    fn disconnect(&self, busid: &str) -> Result<()> {
        self.with(busid, |d| d.attached_client = None)
    }
}

impl MockBackend {
    fn with(&self, busid: &str, f: impl FnOnce(&mut UsbDeviceInfo)) -> Result<()> {
        let mut g = self.devices.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = g.iter_mut().find(|d| d.busid == busid).ok_or_else(|| BackendError::NotFound(busid.into()))?;
        f(d);
        Ok(())
    }
}

/// Client finto: ricorda i collegamenti senza toccare l'USB.
#[derive(Default)]
pub struct MockClient {
    ports: Mutex<Vec<ImportedPort>>,
}

impl ClientBackend for MockClient {
    fn attach(&self, host: &str, tcp_port: u16, busid: &str) -> Result<ImportedPort> {
        let mut g = self.ports.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(p) = g.iter().find(|p| p.host == host && p.busid == busid && p.tcp_port == tcp_port) {
            return Ok(p.clone());
        }
        let port = (0..).find(|n| !g.iter().any(|p| p.port == *n)).unwrap_or(0);
        let p = ImportedPort { port, host: host.into(), tcp_port, busid: busid.into() };
        g.push(p.clone());
        Ok(p)
    }

    fn detach(&self, port: u32) -> Result<()> {
        self.ports.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|p| p.port != port);
        Ok(())
    }

    fn ports(&self) -> Result<Vec<ImportedPort>> {
        Ok(self.ports.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone())
    }
}
