//! Multifunzione (dalla 0.3.9): una stampante con lo scanner offre anche la
//! scansione AutoShare, e le funzioni si vedono nell'elenco dei dispositivi.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::scan::{MockScanner, ScanSettings, ScanSource};
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::{Function, Mode, UsbDeviceInfo, UsbInterface};
use std::sync::Arc;
use std::time::Duration;

struct NoSpooler;
impl lanusb_core::spooler::PrintSpooler for NoSpooler {
    fn job_count(&self, _: &str) -> lanusb_core::backend::Result<usize> {
        Ok(0)
    }
    fn pause(&self, _: &str) -> lanusb_core::backend::Result<()> {
        Ok(())
    }
    fn resume(&self, _: &str) -> lanusb_core::backend::Result<()> {
        Ok(())
    }
    fn queues(&self) -> lanusb_core::backend::Result<Vec<String>> {
        Ok(vec![])
    }
}

fn dev(busid: &str, desc: &str, ifaces: &[(u8, u8, u8)]) -> UsbDeviceInfo {
    UsbDeviceInfo {
        busid: busid.into(),
        vid: Some(0x04b8),
        pid: Some(0x1188),
        serial: Some(format!("SN-{busid}")),
        description: desc.into(),
        interface_classes: ifaces.iter().map(|i| i.0).collect(),
        interfaces: ifaces.iter().enumerate().map(|(n, i)| UsbInterface { number: n as u8, class: i.0, subclass: i.1, protocol: i.2, driver: None }).collect(),
        ..Default::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multifunction_scans_like_a_scanner() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MockBackend::new(vec![
        dev("1-1", "EPSON ET-2850 Series", &[(0xFF, 0xFF, 0xFF), (0x07, 0x01, 0x02), (0x08, 0x06, 0x50)]),
        dev("1-2", "DNP DS620", &[(0x07, 0x01, 0x02), (0xFF, 0, 0)]),
    ]);
    let srv = Server::new(ServerConfig {
        name: "PC-Ufficio".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(backend),
        spooler: Arc::new(NoSpooler),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: false,
        trust_loopback: true,
        discovery_port: None,
        scanner: Arc::new(MockScanner { delay: Duration::from_millis(10) }),
        print_sink: Arc::new(lanusb_core::autoshare::print::MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(server::serve(srv, listener, std::future::pending::<()>()));
    let api = ApiClient::new(&addr).unwrap();
    let mut devs = vec![];
    for _ in 0..50 {
        devs = api.devices().await.unwrap_or_default();
        if devs.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mfp = client::find_device(&devs, "ET-2850").unwrap().clone();
    let dnp = client::find_device(&devs, "DS620").unwrap().clone();
    assert_eq!(mfp.functions, vec![Function::Print, Function::Scan, Function::CardReader]);
    assert_eq!(dnp.functions, vec![Function::Print]);
    for d in [&mfp, &dnp] {
        let mut s = api.settings(&d.key.0).await.unwrap();
        s.mode = Mode::AutoShare;
        api.put_settings(&d.key.0, &s).await.unwrap();
    }
    let devs = api.devices().await.unwrap();
    let mfp_v = client::find_device(&devs, "ET-2850").unwrap();
    assert!(mfp_v.services.contains(&"scan".to_string()), "{:?}", mfp_v.services);
    assert!(!client::find_device(&devs, "DS620").unwrap().services.contains(&"scan".to_string()));

    // Scansione dalla multifunzione, come da uno scanner.
    let feeder = ScanSettings { source: ScanSource::Feeder, ..Default::default() };
    let (bytes, _) = client::run_scan(&api, &mfp.key.0, "UFF-1", &feeder, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Feeder"));
    // La stampante fotografica non scansiona.
    let e = api.scan(&dnp.key.0, "UFF-1", &ScanSettings::default()).await.unwrap_err().to_string();
    assert!(e.contains("non è"), "{e}");
}
