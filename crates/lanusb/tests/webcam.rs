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
    let mut a = api.video_feed(&cam, "LAB-1", &client::VideoOpts { adaptive: true, ..Default::default() }).await.unwrap();
    let mut b = api.video_feed(&cam, "LAB-2", &client::VideoOpts { fps: Some(5), adaptive: true, ..Default::default() }).await.unwrap();
    for _ in 0..3 {
        let f = tokio::time::timeout(Duration::from_secs(10), a.rx.recv()).await.unwrap().unwrap();
        assert!(f.data.starts_with(&[0xFF, 0xD8]));
        a.stats.shown(Duration::from_millis(2));
    }
    let f = tokio::time::timeout(Duration::from_secs(10), b.rx.recv()).await.unwrap().unwrap();
    assert!(f.data.ends_with(&[0xFF, 0xD9]));
    // Il riscontro arriva al server senza errori.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let viewers = srv.video_viewers();
    assert_eq!(viewers.len(), 1, "{viewers:?}");
    assert_eq!(viewers[0].1, 2);

    // Per OBS: pagina e MJPEG locali (`lanusb webcam --serve`).
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let port = lanusb::obs::default_port(&cam);
    let (api2, cam2) = (api.clone(), cam.clone());
    tokio::spawn(async move {
        lanusb::obs::serve(api2, &cam2, "LAB-1", "Futudent", lanusb::obs::Offer { video: true, audio: true }, 0, async move {
            let _ = stop_rx.await;
        })
        .await
    });
    let http = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");
    let mut page = None;
    for _ in 0..50 {
        if let Ok(r) = http.get(format!("{base}/")).send().await {
            page = Some(r.text().await.unwrap());
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let page = page.expect("server per OBS");
    assert!(page.contains("/player.js") && page.contains("Futudent"), "{page}");
    assert!(http.get(format!("{base}/player.js")).send().await.unwrap().text().await.unwrap().contains("function videoPlayer"));
    // Un sito che punta a 127.0.0.1 con un altro nome non passa.
    let evil = http.get(format!("{base}/video.mjpeg")).header("Host", "evil.example").send().await.unwrap();
    assert_eq!(evil.status(), 403);
    let mut r = http.get(format!("{base}/video.mjpeg")).send().await.unwrap();
    assert!(r.headers()["content-type"].to_str().unwrap().starts_with("multipart/x-mixed-replace"));
    let mut parts = lanusb::video::PartReader::default();
    let mut got = Vec::new();
    while got.is_empty() {
        let c = tokio::time::timeout(Duration::from_secs(10), r.chunk()).await.unwrap().unwrap().unwrap();
        got = parts.push(&c);
    }
    assert!(got[0].data.starts_with(&[0xFF, 0xD8]));
    drop(r);
    // OBS legge le sorgenti multimediali con ffmpeg: lo stesso qui.
    if let Some(ff) = lanusb::video::find_ffmpeg() {
        let url = format!("{base}/video.mjpeg");
        let out = tokio::task::spawn_blocking(move || std::process::Command::new(ff).args(["-hide_banner", "-loglevel", "error", "-i", &url, "-frames:v", "3", "-f", "null", "-"]).output().unwrap()).await.unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
    let snap = http.get(format!("{base}/snapshot.jpg")).send().await.unwrap().bytes().await.unwrap();
    assert!(snap.starts_with(&[0xFF, 0xD8]));
    let _ = stop_tx.send(());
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
