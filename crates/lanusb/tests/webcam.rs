//! Webcam in AutoShare: un flusso dal principale, più postazioni insieme.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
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

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn webcam_is_shared_with_all_clients() {
    let dir = tempfile::tempdir().unwrap();
    let srv = Server::new(ServerConfig {
        name: "PC-Studio".into(),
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
        scanner: Arc::new(lanusb_core::autoshare::scan::MockScanner::default()),
        print_sink: Arc::new(lanusb_core::autoshare::print::MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv.clone(), listener, async move {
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
    let cam = client::find_device(&devs, "Futudent").unwrap().key.0.clone();
    let scanner = client::find_device(&devs, "V700").unwrap().key.0.clone();

    // Non condivisa: niente flusso.
    let mut s = api.settings(&cam).await.unwrap();
    s.mode = Mode::Disabled;
    api.put_settings(&cam, &s).await.unwrap();
    assert!(api.snapshot(&cam, "LAB-1").await.unwrap_err().to_string().contains("non è condivisa"));
    assert!(api.snapshot(&scanner, "LAB-1").await.is_err());

    s.mode = Mode::AutoShare;
    s.allowed_clients = vec!["LAB-1".into(), "LAB-2".into()];
    api.put_settings(&cam, &s).await.unwrap();

    let jpg = api.snapshot(&cam, "LAB-1").await.unwrap();
    assert!(jpg.starts_with(&[0xFF, 0xD8]) && jpg.ends_with(&[0xFF, 0xD9]));
    assert!(api.snapshot(&cam, "LAB-9").await.unwrap_err().to_string().contains("non è ammesso"));

    // Due postazioni guardano insieme: un solo flusso sul principale.
    let mut a = api.video(&cam, "LAB-1", None).await.unwrap();
    let mut b = api.video(&cam, "LAB-2", Some(5)).await.unwrap();
    for _ in 0..3 {
        let f = tokio::time::timeout(Duration::from_secs(10), a.recv()).await.unwrap().unwrap();
        assert!(f.starts_with(&[0xFF, 0xD8]));
    }
    let f = tokio::time::timeout(Duration::from_secs(10), b.recv()).await.unwrap().unwrap();
    assert!(f.ends_with(&[0xFF, 0xD9]));
    let viewers = srv.video_viewers();
    assert_eq!(viewers.len(), 1, "{viewers:?}");
    assert_eq!(viewers[0].1, 2);
    drop(a);
    drop(b);
    // Le postazioni hanno smesso: il principale se ne accorge.
    for _ in 0..50 {
        if srv.video_viewers().iter().all(|(_, n)| *n == 0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("il server conta ancora i client: {:?}", srv.video_viewers());
}
