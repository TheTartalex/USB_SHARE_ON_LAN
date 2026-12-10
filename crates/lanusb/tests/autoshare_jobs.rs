//! AutoShare: coda di scansioni e stampe tra più postazioni.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::jobs::JobState;
use lanusb_core::autoshare::print::{FitMode, MockSink, PrintSettings};
use lanusb_core::autoshare::scan::{MockScanner, ScanSettings, ScanSource};
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::Mode;
use lanusb_core::spooler::PrintSpooler;
use std::sync::Arc;
use std::time::Duration;

struct NoSpooler;
impl PrintSpooler for NoSpooler {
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

async fn wait_state(api: &ApiClient, id: lanusb_core::autoshare::jobs::JobId, want: fn(&JobState) -> bool) -> lanusb::jobs::JobView {
    for _ in 0..100 {
        let j = api.job(id).await.unwrap();
        if want(&j.state) {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("stato atteso non raggiunto: {:?}", api.job(id).await.unwrap().state);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scans_and_prints_are_queued_fairly() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(MockSink::default());
    let srv = Server::new(ServerConfig {
        name: "PC-Stampa".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::sample_lab()),
        spooler: Arc::new(NoSpooler),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: false,
        trust_loopback: true,
        discovery_port: None,
        scanner: Arc::new(MockScanner { delay: Duration::from_millis(150) }),
        print_sink: sink.clone(),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
        let _ = rx.await;
    }));
    let api = ApiClient::new(&addr.to_string()).unwrap();
    let mut devs = vec![];
    for _ in 0..50 {
        devs = api.devices().await.unwrap_or_default();
        if !devs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let v700 = client::find_device(&devs, "V700").unwrap().key.0.clone();
    let dnp = client::find_device(&devs, "DS620").unwrap().key.0.clone();

    // Non condiviso: niente coda.
    let mut s = api.settings(&v700).await.unwrap();
    s.mode = Mode::Disabled;
    api.put_settings(&v700, &s).await.unwrap();
    let e = api.scan(&v700, "LAB-1", &ScanSettings::default()).await.unwrap_err().to_string();
    assert!(e.contains("non è condiviso"), "{e}");

    // Condiviso: ogni client sceglie la coda (AutoShare) o l'USB fisico.
    s.mode = Mode::AutoShare;
    api.put_settings(&v700, &s).await.unwrap();

    // Due postazioni: la prima tiene lo scanner riservato finché non mette l'originale.
    let a = api.scan(&v700, "LAB-1", &ScanSettings { dpi: 600, ..Default::default() }).await.unwrap();
    let b = api.scan(&v700, "LAB-2", &ScanSettings::default()).await.unwrap();
    let a = wait_state(&api, a.id, |s| *s == JobState::WaitingConfirm).await;
    assert_eq!(a.title, "Scansione 600 dpi");
    let bj = api.job(b.id).await.unwrap();
    assert_eq!(bj.state, JobState::Queued);
    assert_eq!(bj.position, Some(2));
    // Solo chi l'ha mandata può confermare o scaricare.
    assert!(api.confirm_job(a.id, "LAB-2").await.is_err());
    api.confirm_job(a.id, "LAB-1").await.unwrap();
    let a = wait_state(&api, a.id, |s| *s == JobState::Done).await;
    assert!(a.has_result);
    assert!(api.job_result(a.id, "LAB-2").await.is_err());
    let (bytes, name) = api.job_result(a.id, "LAB-1").await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("600 dpi"));
    assert!(name.ends_with(".tiff"), "{name}");

    // Ora tocca a LAB-2: annulla.
    wait_state(&api, b.id, |s| *s == JobState::WaitingConfirm).await;
    api.cancel_job(b.id, "LAB-2").await.unwrap();
    assert_eq!(api.job(b.id).await.unwrap().state, JobState::Cancelled);

    // Alimentatore: niente conferma; giro completo con il comando della postazione.
    let feeder = ScanSettings { source: ScanSource::Feeder, ..Default::default() };
    let (bytes, _) = client::run_scan(&api, &v700, "LAB-2", &feeder, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Feeder"));
    // Piano: la conferma arriva dalla funzione della postazione.
    let (bytes, _) = client::run_scan(&api, &v700, "LAB-3", &ScanSettings { preview: true, ..Default::default() }, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("75 dpi"), "anteprima a 75 dpi");

    // Stampa con preset del principale.
    let mut p = api.settings(&dnp).await.unwrap();
    p.mode = Mode::AutoShare;
    p.printer_queue = Some("DNP_DS620".into());
    p.print_presets.insert("15x20 opaco".into(), PrintSettings { media: Some("w432h576".into()), fit: Some(FitMode::Fill), options: [("Finish".into(), "Matte".into())].into(), ..Default::default() });
    api.put_settings(&dnp, &p).await.unwrap();
    let req = PrintSettings { copies: 2, preset: Some("15x20 opaco".into()), ..Default::default() };
    let j = api.print(&dnp, "LAB-1", "../foto 01.jpg", &req, vec![0xFF, 0xD8, 1, 2, 3]).await.unwrap();
    let j = wait_state(&api, j.id, |s| *s == JobState::Done).await;
    assert_eq!(j.title, "foto 01.jpg ×2");
    let got = sink.received.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "DNP_DS620");
    assert!(got[0].1.ends_with("foto 01.jpg"));
    assert_eq!(got[0].2.media.as_deref(), Some("w432h576"));
    assert_eq!(got[0].2.copies, 2);
    // Preset inesistente: rifiutato subito.
    let bad = PrintSettings { preset: Some("A4".into()), ..Default::default() };
    assert!(api.print(&dnp, "LAB-1", "x.jpg", &bad, vec![1]).await.unwrap_err().to_string().contains("preset"));
    // Uno scanner non stampa.
    assert!(api.print(&v700, "LAB-1", "x.jpg", &req, vec![1]).await.is_err());

    let list = api.jobs(&v700).await.unwrap();
    assert!(list.len() >= 4);
}

/// Da 127.0.0.1 si fidano solo i programmi di LanUSB: una pagina web aperta
/// sul server (stessa macchina) non può approvare postazioni né usare
/// dispositivi senza abbinarsi.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_pages_on_the_server_are_not_trusted() {
    let dir = tempfile::tempdir().unwrap();
    let srv = Server::new(ServerConfig {
        name: "PC-Stampa".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::sample_lab()),
        spooler: Arc::new(NoSpooler),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: false,
        trust_loopback: true,
        discovery_port: None,
        scanner: Arc::new(MockScanner::default()),
        print_sink: Arc::new(MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
        let _ = rx.await;
    }));
    let http = reqwest::Client::new();
    let url = |p: &str| format!("http://{addr}/api/v1{p}");
    // Programma di LanUSB: passa.
    let r = http.get(url("/clients")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    // Modulo di un sito che punta a 127.0.0.1 (CSRF).
    let r = http.post(url("/clients/LAB-1/approve")).header("origin", "http://sito.example").header("sec-fetch-site", "cross-site").send().await.unwrap();
    assert_eq!(r.status(), 401);
    // DNS rebinding: stessa origine per il browser, ma resta un browser.
    let r = http.get(url("/clients")).header("sec-fetch-mode", "cors").header("sec-fetch-site", "same-origin").send().await.unwrap();
    assert_eq!(r.status(), 401);
    // Le presentazioni restano aperte a tutti.
    let r = http.get(url("/hello?nonce=abc")).header("origin", "http://sito.example").send().await.unwrap();
    assert_ne!(r.status(), 401);
}
