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

    // Scanner di rete senza driver (eSCL): spento finché non si attiva.
    let http = reqwest::Client::new();
    let id = lanusb::escl::escl_id(&mfp.key.0);
    let base = format!("http://{addr}/eSCL/{id}");
    assert_eq!(http.get(format!("{base}/ScannerCapabilities")).send().await.unwrap().status(), 404);
    let mut s = api.settings(&mfp.key.0).await.unwrap();
    s.escl = true;
    api.put_settings(&mfp.key.0, &s).await.unwrap();
    let caps = http.get(format!("{base}/ScannerCapabilities")).send().await.unwrap().text().await.unwrap();
    assert!(caps.contains("<pwg:MakeAndModel>EPSON ET-2850 Series</pwg:MakeAndModel>"), "{caps}");
    let st = http.get(format!("{base}/ScannerStatus")).send().await.unwrap().text().await.unwrap();
    assert!(st.contains("<pwg:State>Idle</pwg:State>"), "{st}");
    // Lavoro sul piano: niente conferma da chiedere, il documento arriva.
    let req = r#"<?xml version="1.0" encoding="UTF-8"?><scan:ScanSettings xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm"><pwg:Version>2.63</pwg:Version><pwg:InputSource>Platen</pwg:InputSource><scan:ColorMode>RGB24</scan:ColorMode><scan:XResolution>150</scan:XResolution><scan:YResolution>150</scan:YResolution><pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat></scan:ScanSettings>"#;
    let r = http.post(format!("{base}/ScanJobs")).header("content-type", "text/xml").body(req).send().await.unwrap();
    assert_eq!(r.status(), 201);
    let loc = r.headers().get("location").unwrap().to_str().unwrap().to_string();
    assert!(loc.starts_with(&format!("/eSCL/{id}/ScanJobs/")), "{loc}");
    let doc = http.get(format!("http://{addr}{loc}/NextDocument")).send().await.unwrap();
    assert_eq!(doc.status(), 200);
    assert_eq!(doc.headers().get("content-type").unwrap(), "image/jpeg");
    assert!(String::from_utf8_lossy(&doc.bytes().await.unwrap()).contains("150 dpi"));
    assert_eq!(http.get(format!("http://{addr}{loc}/NextDocument")).send().await.unwrap().status(), 404);
    let st = http.get(format!("{base}/ScannerStatus")).send().await.unwrap().text().await.unwrap();
    assert!(st.contains("<pwg:JobState>Completed</pwg:JobState>"), "{st}");
    assert_eq!(http.delete(format!("http://{addr}{loc}")).send().await.unwrap().status(), 200);
    // La stampante fotografica non diventa uno scanner.
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.escl = true;
    api.put_settings(&dnp.key.0, &s).await.unwrap();
    let dnp_id = lanusb::escl::escl_id(&dnp.key.0);
    assert_eq!(http.get(format!("http://{addr}/eSCL/{dnp_id}/ScannerCapabilities")).send().await.unwrap().status(), 404);

    // Consumabili: senza coda (o con una coda che non li riporta) la risposta è vuota.
    let sup = |k: &str| http.get(format!("http://{addr}/api/v1/devices/{k}/supplies")).send();
    let r: serde_json::Value = sup(&dnp.key.0).await.unwrap().json().await.unwrap();
    assert_eq!(r["supplies"], serde_json::json!([]));
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.printer_queue = Some("coda-che-non-esiste".into());
    api.put_settings(&dnp.key.0, &s).await.unwrap();
    let r: serde_json::Value = sup(&dnp.key.0).await.unwrap().json().await.unwrap();
    assert_eq!(r["supplies"], serde_json::json!([]));
    assert_eq!(sup("9-9").await.unwrap().status(), 404);
}

/// Prova con un client eSCL vero: `scanimage` con sane-airscan, e sul
/// server lo scanner di prova di SANE («test»). Serve sane-airscan:
/// `cargo test --test multifunction -- --ignored`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn escl_with_sane_airscan() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MockBackend::new(vec![dev("1-1", "EPSON ET-2850 Series", &[(0xFF, 0xFF, 0xFF), (0x07, 0x01, 0x02)])]);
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
        scanner: Arc::from(lanusb_core::autoshare::scan::system_scanner()),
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
    let mfp = client::find_device(&devs, "ET-2850").unwrap().clone();
    let mut s = api.settings(&mfp.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.escl = true;
    s.scanner_id = Some("test".into());
    api.put_settings(&mfp.key.0, &s).await.unwrap();
    let cfg = dir.path().join("sane");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::write(cfg.join("dll.conf"), "airscan\n").unwrap();
    let id = lanusb::escl::escl_id(&mfp.key.0);
    std::fs::write(cfg.join("airscan.conf"), format!("[devices]\n\"LanUSB\" = http://{addr}/eSCL/{id}/, eSCL\n[options]\ndiscovery = disable\n")).unwrap();
    let out = dir.path().join("out.png");
    let (cfg2, out2) = (cfg.clone(), out.clone());
    let r = tokio::task::spawn_blocking(move || {
        std::process::Command::new("scanimage")
            .env("SANE_CONFIG_DIR", &cfg2)
            .args(["-d", "airscan:e0:LanUSB", "--mode", "Color", "--resolution", "100", "--format", "png", "-o"])
            .arg(&out2)
            .output()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(r.status.success(), "scanimage: {}", String::from_utf8_lossy(&r.stderr));
    let png = std::fs::read(&out).unwrap();
    assert!(png.starts_with(b"\x89PNG"), "{} byte", png.len());
    println!("scanimage via eSCL: {} byte", png.len());
}

/// Avvisi della stampante con CUPS vero: la coda «Prova_DNP» usa un backend
/// di prova che segnala «carta finita» se esiste /tmp/lanusb-alert.
/// `cargo test --test multifunction -- --ignored printer_alert`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn printer_alert_from_cups() {
    let lp = |flag: bool| {
        if flag {
            std::fs::write("/tmp/lanusb-alert", b"1").unwrap();
        } else {
            let _ = std::fs::remove_file("/tmp/lanusb-alert");
        }
        let mut c = std::process::Command::new("lp").args(["-d", "Prova_DNP"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        use std::io::Write;
        c.stdin.take().unwrap().write_all(b"prova\n").unwrap();
        c.wait().unwrap();
    };
    lp(false);
    tokio::time::sleep(Duration::from_secs(4)).await;
    let dir = tempfile::tempdir().unwrap();
    let srv = Server::new(ServerConfig {
        name: "PC-Stampa".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::new(vec![dev("1-2", "DNP DS620", &[(0x07, 0x01, 0x02)])])),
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
    let dnp = client::find_device(&devs, "DS620").unwrap().clone();
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.printer_queue = Some("Prova_DNP".into());
    api.put_settings(&dnp.key.0, &s).await.unwrap();
    let start = api.events(u64::MAX, 0).await.unwrap().last;
    // Prima lettura (stato normale), poi la carta finisce.
    tokio::time::sleep(Duration::from_secs(4)).await;
    lp(true);
    let mut found = None;
    for _ in 0..20 {
        let page = api.events(start, 2).await.unwrap();
        found = page.events.into_iter().find(|e| matches!(e.kind, lanusb::events::EventKind::PrinterAlert { .. }));
        if found.is_some() {
            break;
        }
    }
    lp(false);
    let e = found.expect("avviso della stampante");
    // Le postazioni 0.3.8 non lo ricevono (non saprebbero leggerlo).
    let old: serde_json::Value = reqwest::get(format!("http://{addr}/api/v1/events?since={start}")).await.unwrap().json().await.unwrap();
    assert!(old["events"].as_array().unwrap().iter().all(|e| e["event"] != "printer_alert"), "{old}");
    assert!(lanusb::events::describe(&e).contains("carta") || lanusb::events::describe(&e).contains("paper"), "{}", lanusb::events::describe(&e));
    let lanusb::events::EventKind::PrinterAlert { reason, .. } = &e.kind else { unreachable!() };
    assert_eq!(reason, "media-empty");
}

/// Stampa che resta in corso finché la prova non la lascia finire.
struct HeldSink(Arc<std::sync::atomic::AtomicBool>);
impl lanusb_core::autoshare::print::PrintSink for HeldSink {
    fn name(&self) -> &'static str {
        "trattenuta"
    }
    fn submit(&self, queue: &str, _: &std::path::Path, _: &str, _: &lanusb_core::autoshare::print::PrintSettings) -> lanusb_core::backend::Result<String> {
        Ok(format!("{queue}-1"))
    }
    fn is_done(&self, _: &str, _: &str) -> lanusb_core::backend::Result<bool> {
        Ok(self.0.load(std::sync::atomic::Ordering::SeqCst))
    }
}

/// Sulla multifunzione stampa e scansione hanno code separate: una stampa
/// lunga non ferma chi scansiona.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multifunction_prints_and_scans_together() {
    use lanusb_core::autoshare::jobs::JobState;
    let dir = tempfile::tempdir().unwrap();
    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // Se la prova fallisce, la stampa trattenuta va lasciata finire: tokio
    // aspetta i lavori bloccanti prima di chiudere.
    struct Release(Arc<std::sync::atomic::AtomicBool>);
    impl Drop for Release {
        fn drop(&mut self) {
            self.0.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _release = Release(done.clone());
    let backend = MockBackend::new(vec![dev("1-1", "EPSON ET-2850 Series", &[(0xFF, 0xFF, 0xFF), (0x07, 0x01, 0x02)])]);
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
        print_sink: Arc::new(HeldSink(done.clone())),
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
    let mfp = client::find_device(&devs, "ET-2850").unwrap().clone();
    let mut s = api.settings(&mfp.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.printer_queue = Some("ET2850".into());
    api.put_settings(&mfp.key.0, &s).await.unwrap();

    let job = api.print(&mfp.key.0, "UFF-1", "lettera.pdf", &Default::default(), b"%PDF-1.4 prova".to_vec()).await.unwrap();
    let mut running = false;
    for _ in 0..100 {
        if api.job(job.id).await.unwrap().state == JobState::Running {
            running = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(running, "la stampa non è partita");

    // Mentre la stampa è in corso, un'altra postazione scansiona.
    let feeder = ScanSettings { source: ScanSource::Feeder, ..Default::default() };
    let t0 = std::time::Instant::now();
    let (bytes, _) = tokio::time::timeout(Duration::from_secs(10), client::run_scan(&api, &mfp.key.0, "UFF-2", &feeder, |_| Box::pin(async { true }), |_| {})).await.expect("scansione ferma dietro la stampa").unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Feeder"));
    eprintln!("scansione durante la stampa in {:?}", t0.elapsed());
    let list = api.jobs(&mfp.key.0).await.unwrap();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(list[0].kind, lanusb::jobs::JobKind::Print, "in corso per prima: {list:?}");
    assert_eq!(list[0].state, JobState::Running);
    assert_eq!(list[1].state, JobState::Done);

    done.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut finished = false;
    for _ in 0..80 {
        if api.job(job.id).await.unwrap().state == JobState::Done {
            finished = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(finished, "la stampa non è finita");
}
