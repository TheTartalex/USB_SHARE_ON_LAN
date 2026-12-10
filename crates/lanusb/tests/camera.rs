//! Fotocamere in AutoShare (dalla 0.3.9): elenco e scarico delle foto con
//! gphoto2. La prova usa la fotocamera virtuale di gphoto2 («Directory
//! Browse», una cartella al posto della scheda) e si salta se gphoto2 manca.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::scan::MockScanner;
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::{DeviceKind, Mode, UsbDeviceInfo, UsbInterface};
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn camera_photos_over_autoshare() {
    if !lanusb::camera::installed().await {
        eprintln!("gphoto2 non installato: prova saltata");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let card = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(card.path().join("DCIM/100NIKON")).unwrap();
    let jpeg: Vec<u8> = [&[0xFF, 0xD8, 0xFF, 0xE0][..], &vec![7u8; 300_000], &[0xFF, 0xD9]].concat();
    std::fs::write(card.path().join("DCIM/100NIKON/DSC_0001.JPG"), &jpeg).unwrap();
    std::fs::write(card.path().join("DCIM/100NIKON/DSC_0001.NEF"), b"raw").unwrap();
    std::env::set_var("LANUSB_CAMERA_PORT", format!("disk:{}", card.path().display()));
    std::env::set_var("LANUSB_CAMERA_MODEL", "Directory Browse");

    let cam = UsbDeviceInfo {
        busid: "1-4".into(),
        vid: Some(0x04b0),
        pid: Some(0x0437),
        description: "Nikon D750".into(),
        interface_classes: vec![0x06],
        interfaces: vec![UsbInterface { number: 0, class: 0x06, subclass: 1, protocol: 1, driver: None }],
        ..Default::default()
    };
    let srv = Server::new(ServerConfig {
        name: "PC-Studio".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::new(vec![cam])),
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
        if !devs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let d = client::find_device(&devs, "D750").unwrap().clone();
    assert_eq!(d.kind, DeviceKind::StillCamera);
    let http = reqwest::Client::new();
    let base = format!("http://{addr}/api/v1/devices/{}/camera", d.key.0);
    // Finché non è in AutoShare, niente.
    let mut s = api.settings(&d.key.0).await.unwrap();
    s.mode = Mode::Disabled;
    api.put_settings(&d.key.0, &s).await.unwrap();
    let r = http.get(&base).send().await.unwrap();
    assert_eq!(r.status(), 409);
    s.mode = Mode::AutoShare;
    api.put_settings(&d.key.0, &s).await.unwrap();
    let devs = api.devices().await.unwrap();
    assert!(client::find_device(&devs, "D750").unwrap().services.contains(&"camera".to_string()));

    let info: serde_json::Value = http.get(&base).send().await.unwrap().json().await.unwrap();
    assert_eq!(info["available"], true, "{info}");
    let files = info["files"].as_array().unwrap();
    assert_eq!(files.len(), 2, "{info}");
    let jpg = files.iter().find(|f| f["name"] == "DSC_0001.JPG").unwrap();
    assert_eq!(jpg["size"], jpeg.len());
    assert_eq!(jpg["path"], "/DCIM/100NIKON/DSC_0001.JPG");

    let r = http.get(format!("{base}/file")).query(&[("path", "/DCIM/100NIKON/DSC_0001.JPG")]).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "image/jpeg");
    assert!(r.headers()["content-disposition"].to_str().unwrap().contains("DSC_0001.JPG"));
    assert_eq!(r.bytes().await.unwrap().to_vec(), jpeg);
    let r = http.get(format!("{base}/file")).query(&[("path", "/DCIM/100NIKON/DSC_0001.NEF")]).send().await.unwrap();
    assert_eq!(r.bytes().await.unwrap().as_ref(), b"raw");
    // File assente e percorsi strani.
    let r = http.get(format!("{base}/file")).query(&[("path", "/DCIM/100NIKON/NOPE.JPG")]).send().await.unwrap();
    assert_eq!(r.status(), 503);
    let r = http.get(format!("{base}/file")).query(&[("path", "/DCIM/../x")]).send().await.unwrap();
    assert_eq!(r.status(), 503);
    // Questa fotocamera virtuale non scatta: errore spiegato, non un blocco.
    let r = http.post(format!("{base}/capture")).send().await.unwrap();
    assert_eq!(r.status(), 503);
    let r = http.get(format!("{base}/preview")).send().await.unwrap();
    assert_eq!(r.status(), 503);
    let e: serde_json::Value = r.json().await.unwrap();
    assert!(e["error"].as_str().unwrap().contains("USB"), "{e}");
}
