//! Webcam: registrazione sul server, regolazioni e modalità dalla finestra «Guarda live».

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
async fn recording_on_the_server_and_webcam_controls() {
    if lanusb::video::find_ffmpeg().is_none() {
        eprintln!("ffmpeg manca: prova saltata");
        return;
    }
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
    let mut s = api.settings(&cam).await.unwrap();
    s.mode = Mode::AutoShare;
    s.allowed_clients = vec!["LAB-1".into(), "LAB-2".into()];
    api.put_settings(&cam, &s).await.unwrap();

    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{addr}/api/v1/devices/{cam}");
    // Un client non ammesso non registra.
    let r = http.post(format!("{base}/recordings?client=LAB-9")).send().await.unwrap();
    assert_eq!(r.status(), 403);
    let r = http.post(format!("{base}/recordings?client=LAB-1")).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    let v: serde_json::Value = r.json().await.unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    assert!(v["recording"].as_bool().unwrap());
    // Una seconda insieme dallo stesso client no.
    assert_eq!(http.post(format!("{base}/recordings?client=LAB-1")).send().await.unwrap().status(), 409);
    // Durante la registrazione la modalità della webcam non cambia.
    let r = http.post(format!("{base}/video/mode?client=LAB-1")).json(&serde_json::json!({ "mode": "640x360" })).send().await.unwrap();
    assert_eq!(r.status(), 409);
    tokio::time::sleep(Duration::from_millis(2500)).await;
    // LAB-2 non vede le registrazioni di LAB-1; il server (operatore) sì.
    let l: serde_json::Value = http.get(format!("{base}/recordings?client=LAB-2")).send().await.unwrap().json().await.unwrap();
    assert!(l["recordings"].as_array().unwrap().is_empty());
    let l: serde_json::Value = http.get(format!("{base}/recordings?client=LAB-1")).send().await.unwrap().json().await.unwrap();
    assert!(l["recordings"][0]["bytes"].as_u64().unwrap() > 0, "{l}");
    let v: serde_json::Value = http.post(format!("{base}/recordings/{id}/stop?client=LAB-1")).send().await.unwrap().json().await.unwrap();
    assert!(!v["recording"].as_bool().unwrap());
    assert!(v["error"].is_null(), "{v}");
    assert!(v["seconds"].as_f64().unwrap() >= 2.0, "{v}");
    let name = v["name"].as_str().unwrap().to_string();
    assert!(name.ends_with(".mkv") && name.contains("Futudent"), "{name}");
    let file = http.get(format!("{base}/recordings/{id}/file?client=LAB-1")).send().await.unwrap();
    assert!(file.status().is_success());
    assert!(file.headers()["content-disposition"].to_str().unwrap().contains(".mkv"));
    let bytes = file.bytes().await.unwrap();
    // Matroska (EBML).
    assert_eq!(&bytes[..4], &[0x1A, 0x45, 0xDF, 0xA3]);
    let path = dir.path().join("registrazioni").join(&name);
    assert_eq!(std::fs::metadata(&path).unwrap().len(), bytes.len() as u64);
    assert_eq!(http.get(format!("{base}/recordings/{id}/file?client=LAB-2")).send().await.unwrap().status(), 404);
    // Dopo un riavvio del server la registrazione è ancora nell'elenco.
    let again = lanusb::record::Recordings::new(dir.path().join("registrazioni"));
    assert_eq!(again.list(&cam, Some("LAB-1")).len(), 1);
    assert_eq!(http.delete(format!("{base}/recordings/{id}?client=LAB-1")).send().await.unwrap().status(), 204);
    assert!(!path.exists());

    // Regolazioni: con la webcam finta non ce ne sono (la finestra regola su
    // questo PC); la modalità si cambia e il video riparte.
    let c: serde_json::Value = http.get(format!("{base}/video/controls?client=LAB-1")).send().await.unwrap().json().await.unwrap();
    assert_eq!(c["supported"], false, "{c}");
    let r = http.post(format!("{base}/video/mode?client=LAB-1")).json(&serde_json::json!({ "mode": "640x360" })).send().await.unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(api.settings(&cam).await.unwrap().video_mode.as_deref(), Some("640x360"));
    let jpg = api.snapshot(&cam, "LAB-1").await.unwrap();
    assert!(jpg.starts_with(&[0xFF, 0xD8]));
}
