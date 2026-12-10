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
    let sv = &client::find_device(&devs, "D750").unwrap().services;
    assert!(sv.contains(&"camera".to_string()) && sv.contains(&"video".to_string()), "{sv:?}");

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
    // Lo stesso dal client (comando «lanusb camera»).
    let info = api.camera_info(&d.key.0, "Banco-1").await.unwrap();
    assert_eq!(info.files.len(), 2);
    let dest = dir.path().join("scaricata.jpg");
    assert_eq!(api.camera_get(&d.key.0, "Banco-1", "/DCIM/100NIKON/DSC_0001.JPG", &dest).await.unwrap(), jpeg.len() as u64);
    assert_eq!(std::fs::read(&dest).unwrap(), jpeg);
    let e = api.camera_capture(&d.key.0, "Banco-1").await.unwrap_err().to_string();
    assert!(e.contains("USB"), "{e}");
    assert_eq!(lanusb::format::safe_file_name("..\\..\\x:y.jpg"), "_.._x_y.jpg");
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
    // La fotocamera virtuale non ha la visione dal vivo: errore spiegato.
    let t0 = std::time::Instant::now();
    let r = http.get(format!("{base}/live?once=1")).send().await.unwrap();
    assert_eq!(r.status(), 503);
    eprintln!("errore dal vivo in {:?}: {}", t0.elapsed(), r.text().await.unwrap());

    // Impostazioni: la fotocamera virtuale non ne ha (elenco vuoto); nomi
    // fuori elenco rifiutati subito.
    let r = http.get(format!("{base}/settings")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.json::<Vec<lanusb::camera::Setting>>().await.unwrap(), Vec::new());
    let r = http.put(format!("{base}/settings")).json(&serde_json::json!({ "viewfinder": "1" })).send().await.unwrap();
    assert_eq!(r.status(), 400);
    let r = http.put(format!("{base}/settings")).json(&serde_json::json!({ "iso": "400" })).send().await.unwrap();
    assert_eq!(r.status(), 503, "non disponibile su questa fotocamera");

    // Visione dal vivo con un gphoto2 finto che manda immagini: mentre
    // qualcuno guarda la fotocamera è occupata; chiusa, torna libera subito.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let real = String::from_utf8(std::process::Command::new("sh").args(["-c", "command -v gphoto2"]).output().unwrap().stdout).unwrap().trim().to_string();
        let bin = tempfile::tempdir().unwrap();
        let fake = bin.path().join("gphoto2");
        // Impostazioni finte: l'ISO sta in un file, --set-config lo cambia.
        let iso = bin.path().join("iso");
        std::fs::write(&iso, "200").unwrap();
        let config = format!("cfg() {{ printf '/main/imgsettings/iso\\nLabel: ISO Speed\\nReadonly: 0\\nType: RADIO\\nCurrent: %s\\nChoice: 0 100\\nChoice: 1 200\\nChoice: 2 400\\nEND\\n/main/status/batterylevel\\nLabel: Battery Level\\nReadonly: 1\\nType: TEXT\\nCurrent: 81%%\\nEND\\n' \"$(cat {iso})\"; }}\nfor a in \"$@\"; do case \"$a\" in iso=*) echo \"${{a#iso=}}\" > {iso};; esac; done\nfor a in \"$@\"; do if [ \"$a\" = --list-all-config ]; then cfg; exit 0; fi; done\n", iso = iso.display());
        std::fs::write(&fake, format!("#!/bin/sh\n{config}for a in \"$@\"; do if [ \"$a\" = --capture-movie ]; then while true; do printf '\\377\\330\\377\\340dalvivo\\377\\331'; sleep 0.05; done; fi; done\nexec {real} \"$@\"\n")).unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::env::set_var("PATH", format!("{}:{}", bin.path().display(), std::env::var("PATH").unwrap_or_default()));
        let st = api.camera_settings(&d.key.0, "Banco-1").await.unwrap();
        assert_eq!(st.iter().map(|s| (s.name.as_str(), s.value.as_str())).collect::<Vec<_>>(), [("iso", "200"), ("batterylevel", "81%")]);
        let mut ch = std::collections::BTreeMap::new();
        ch.insert("iso".to_string(), "400".to_string());
        let st = api.camera_set_settings(&d.key.0, "Banco-1", &ch).await.unwrap();
        assert_eq!(st[0].value, "400");
        assert_eq!(std::fs::read_to_string(&iso).unwrap().trim(), "400");
        ch.insert("iso".to_string(), "123".to_string());
        assert!(api.camera_set_settings(&d.key.0, "Banco-1", &ch).await.unwrap_err().to_string().contains("123"));
        ch.clear();
        ch.insert("batterylevel".to_string(), "100%".to_string());
        assert!(api.camera_set_settings(&d.key.0, "Banco-1", &ch).await.is_err(), "sola lettura");
        let once = http.get(format!("{base}/live?once=1")).send().await.unwrap();
        assert_eq!(once.status(), 200);
        assert!(once.bytes().await.unwrap().starts_with(&[0xFF, 0xD8]));
        let mut live = http.get(format!("{base}/live")).send().await.unwrap();
        assert!(live.headers()["content-type"].to_str().unwrap().starts_with("multipart/x-mixed-replace"));
        let part = live.chunk().await.unwrap().unwrap();
        assert!(part.windows(7).any(|w| w == b"dalvivo") || live.chunk().await.unwrap().is_some());
        let r = http.get(&base).send().await.unwrap();
        assert_eq!(r.status(), 409, "occupata mentre si guarda");
        drop(live);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let t0 = std::time::Instant::now();
        let r = http.get(&base).send().await.unwrap();
        assert_eq!(r.status(), 200, "libera appena nessuno guarda");
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
        eprintln!("liberata in {:?}", t0.elapsed());

        // Il mirino fa da webcam: lo stesso flusso dall'indirizzo video (quello
        // della webcam virtuale dei client), che tiene occupata la fotocamera.
        let video = base.replace("/camera", "/video");
        let feed = api.video_feed(&d.key.0, "Banco-1", &lanusb::client::VideoOpts { fps: Some(10), adaptive: true, ..Default::default() }).await.unwrap();
        let mut rx = feed.rx;
        let frame = tokio::time::timeout(Duration::from_secs(10), rx.recv()).await.unwrap().unwrap();
        assert!(frame.data.starts_with(&[0xFF, 0xD8]), "{} byte", frame.data.len());
        let snap = http.get(video.replace("/video", "/snapshot")).send().await.unwrap();
        assert_eq!(snap.status(), 200);
        let r = http.get(&base).send().await.unwrap();
        assert_eq!(r.status(), 409, "occupata mentre fa da webcam");
        drop(rx);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(http.get(&base).send().await.unwrap().status(), 200, "libera chiusa la webcam");
    }
}
