//! Audio in rete: un microfono del principale ascoltato da più postazioni.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::audio::AudioFormat;
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::{Mode, UsbDeviceInfo};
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

fn dev(busid: &str, vid: u16, pid: u16, desc: &str, ifaces: &[u8]) -> UsbDeviceInfo {
    UsbDeviceInfo { busid: busid.into(), vid: Some(vid), pid: Some(pid), description: desc.into(), interface_classes: ifaces.to_vec(), ..Default::default() }
}

/// Legge dal flusso finché ha almeno `n` byte.
async fn read_at_least(r: &mut reqwest::Response, n: usize) -> Vec<u8> {
    let mut got = Vec::new();
    while got.len() < n {
        let c = tokio::time::timeout(Duration::from_secs(10), r.chunk()).await.expect("audio in tempo").unwrap().expect("flusso aperto");
        got.extend_from_slice(&c);
    }
    got
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn microphone_is_heard_by_all_clients() {
    let dir = tempfile::tempdir().unwrap();
    let backend = MockBackend::new(vec![
        dev("1-1", 0x14ed, 0x1012, "Shure MV7", &[0x01, 0x01, 0x01]),
        dev("1-2", 0x1235, 0x8210, "Scarlett 2i2 USB", &[0x01, 0x01, 0x01, 0xff]),
        dev("1-3", 0x534d, 0x2109, "USB3.0 Capture", &[0x0e, 0x0e, 0x01, 0x01]),
        dev("1-4", 0x0781, 0x5581, "SanDisk Ultra", &[0x08]),
    ]);
    let srv = Server::new(ServerConfig {
        name: "PC-Studio".into(),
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
        if devs.len() == 4 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mic = client::find_device(&devs, "Shure").unwrap();
    let card = client::find_device(&devs, "Capture").unwrap();
    let disk = client::find_device(&devs, "SanDisk").unwrap();
    // Microfono e scheda di acquisizione offrono l'audio; il disco no.
    assert!(mic.services.contains(&"audio".to_string()), "{:?}", mic.services);
    assert!(card.services.contains(&"audio".to_string()) && card.services.contains(&"video".to_string()), "{:?}", card.services);
    assert!(!disk.services.contains(&"audio".to_string()));
    let (mic, disk) = (mic.key.0.clone(), disk.key.0.clone());
    assert!(api.audio_request(&disk, "LAB-1", &AudioFormat::default(), false).await.unwrap_err().to_string().contains("ingresso audio"));

    // Non condiviso: niente audio.
    let mut s = api.settings(&mic).await.unwrap();
    s.mode = Mode::Disabled;
    api.put_settings(&mic, &s).await.unwrap();
    assert!(api.audio_request(&mic, "LAB-1", &AudioFormat::default(), false).await.unwrap_err().to_string().contains("non è condiviso"));
    s.mode = Mode::AutoShare;
    s.allowed_clients = vec!["LAB-1".into(), "LAB-2".into()];
    api.put_settings(&mic, &s).await.unwrap();
    assert!(api.audio_request(&mic, "LAB-9", &AudioFormat::default(), false).await.unwrap_err().to_string().contains("non è ammesso"));

    // Due postazioni ascoltano insieme: una sola cattura sul principale.
    let f = AudioFormat::default();
    let mut a = api.audio_request(&mic, "LAB-1", &f, false).await.unwrap();
    assert_eq!(a.headers()["content-type"], "audio/wav");
    let mut b = api.audio_request(&mic, "LAB-2", &f, true).await.unwrap();
    assert!(b.headers()["content-type"].to_str().unwrap().starts_with("audio/L16"));
    let wav = read_at_least(&mut a, 44 + f.bytes_for_ms(100)).await;
    let (got_format, data) = AudioFormat::parse_wav(&wav).expect("intestazione WAV");
    assert_eq!((got_format, data), (f, 44));
    // Il tono di prova non è silenzio.
    let samples: Vec<i16> = wav[44..44 + f.bytes_for_ms(100)].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
    assert!(samples.iter().any(|s| s.unsigned_abs() > 1000), "solo silenzio");
    let pcm = read_at_least(&mut b, f.bytes_for_ms(60)).await;
    assert_ne!(&pcm[..4], b"RIFF");
    let n = srv.audio_listeners();
    assert_eq!(n, vec![(mic.clone(), 2)], "{n:?}");

    // Le impostazioni vedono chi ascolta.
    let info = api.audio_info(&mic).await.unwrap();
    assert_eq!(info["listeners"], 2);
    assert_eq!(info["pro_interface"], false);

    // Per OBS e VLC: il WAV si legge con ffmpeg.
    if let Some(ff) = lanusb::video::find_ffmpeg() {
        let url = format!("http://{addr}/api/v1/devices/{}/audio?client=LAB-1", mic.replace(':', "%3A"));
        let out = tokio::task::spawn_blocking(move || std::process::Command::new(ff).args(["-hide_banner", "-loglevel", "error", "-t", "0.3", "-i", &url, "-f", "null", "-"]).output().unwrap()).await.unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    drop(a);
    drop(b);
    for _ in 0..50 {
        if srv.audio_listeners().iter().all(|(_, n)| *n == 0) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("il server conta ancora chi ascolta: {:?}", srv.audio_listeners());
}
