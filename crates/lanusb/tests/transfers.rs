//! Trasferimenti (dalla 0.3.9): risposte compresse, download ripresi,
//! caricamenti a blocchi compressi e ripresi, cartelle in ZIP.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::Mode;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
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

async fn start(dir: &std::path::Path) -> (ApiClient, String, String) {
    let srv = Server::new(ServerConfig {
        name: "PC-Dischi".into(),
        data_dir: dir.to_path_buf(),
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
        scanner: Arc::new(lanusb_core::autoshare::scan::MockScanner { delay: Duration::from_millis(10) }),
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
    let key = client::find_device(&devs, "SanDisk").unwrap().key.0.clone();
    let mut s = api.settings(&key).await.unwrap();
    s.mode = Mode::AutoShare;
    api.put_settings(&key, &s).await.unwrap();
    (api, addr, key)
}

fn noise(n: usize) -> Vec<u8> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn compressed_chunked_resumable_transfers() {
    let dir = tempfile::tempdir().unwrap();
    let (api, addr, key) = start(dir.path()).await;
    assert!(api.has("chunks").await && api.has("zstd").await && api.has("range").await);
    let root = dir.path().join("mock-usb").join("1-6");
    let raw = reqwest::Client::builder().no_zstd().no_gzip().build().unwrap();
    let base = format!("http://{addr}/api/v1/devices/{key}");

    // 1. Le risposte JSON arrivano compresse a chi le accetta.
    let r = raw.get(format!("http://{addr}/api/v1/devices")).header("accept-encoding", "zstd").send().await.unwrap();
    assert_eq!(r.headers().get("content-encoding").map(|v| v.to_str().unwrap()), Some("zstd"));

    // 2. Caricamento a blocchi di un testo grande: compresso (pochi byte in
    //    rete) e identico all'arrivo.
    let text = "LanUSB: riga di registro che si ripete parecchio.\n".repeat(400_000);
    let src = dir.path().join("registro.txt");
    std::fs::write(&src, &text).unwrap();
    let wire = Arc::new(AtomicU64::new(0));
    let w2 = wire.clone();
    let e = api.file_put_with(&key, "LAB-1", 0, "registro.txt", &src, &move |_, _, w| w2.store(w, Ordering::Relaxed)).await.unwrap();
    assert_eq!(e.size, text.len() as u64);
    assert_eq!(std::fs::read(root.join("registro.txt")).unwrap(), text.as_bytes());
    assert!(wire.load(Ordering::Relaxed) * 20 < text.len() as u64, "in rete {} byte su {}", wire.load(Ordering::Relaxed), text.len());

    // 3. Ripresa: un pezzo è già sul server, il client riparte da lì.
    let data = noise(client::UPLOAD_CHUNK * 2 + 12345);
    let src2 = dir.path().join("dati.bin");
    std::fs::write(&src2, &data).unwrap();
    std::fs::write(root.join("dati.bin.lanusb-part"), &data[..client::UPLOAD_CHUNK]).unwrap();
    let first = Arc::new(AtomicU64::new(u64::MAX));
    let f2 = first.clone();
    api.file_put_with(&key, "LAB-1", 0, "dati.bin", &src2, &move |done, _, _| {
        let _ = f2.compare_exchange(u64::MAX, done, Ordering::Relaxed, Ordering::Relaxed);
    })
    .await
    .unwrap();
    assert_eq!(first.load(Ordering::Relaxed), (client::UPLOAD_CHUNK * 2) as u64, "il primo blocco mandato è il secondo");
    assert_eq!(std::fs::read(root.join("dati.bin")).unwrap(), data);
    assert!(!root.join("dati.bin.lanusb-part").exists());

    // Un blocco fuori posto viene rifiutato con il punto da cui ripartire.
    let r = raw.put(format!("{base}/file?client=X&path=y.bin&offset=99")).body(vec![1u8; 10]).send().await.unwrap();
    assert_eq!(r.status(), 409);

    // 4. Download a pezzi (Range) e ripresa di un download interrotto.
    let r = raw.get(format!("{base}/file?client=X&path=dati.bin")).header("range", "bytes=100-199").send().await.unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["content-range"], format!("bytes 100-199/{}", data.len()).as_str());
    assert_eq!(r.bytes().await.unwrap().as_ref(), &data[100..200]);
    let dest = dir.path().join("scaricato.bin");
    std::fs::write(dir.path().join("scaricato.bin.lanusb-part"), &data[..5000]).unwrap();
    let etag = raw.get(format!("{base}/file?client=X&path=dati.bin")).send().await.unwrap().headers()["etag"].to_str().unwrap().to_string();
    std::fs::write(dir.path().join("scaricato.bin.lanusb-part.etag"), &etag).unwrap();
    let got = Arc::new(AtomicU64::new(0));
    let g2 = got.clone();
    api.file_get_with(&key, "LAB-1", 0, "dati.bin", &dest, &move |d, _, _| {
        let _ = g2.compare_exchange(0, d, Ordering::Relaxed, Ordering::Relaxed);
    })
    .await
    .unwrap();
    assert!(got.load(Ordering::Relaxed) > 5000, "ripreso da metà");
    assert_eq!(std::fs::read(&dest).unwrap(), data);
    // Pezzo di un file cambiato (etichetta diversa): si riparte da capo.
    std::fs::write(dir.path().join("di-nuovo.txt.lanusb-part"), b"vecchio contenuto sbagliato").unwrap();
    std::fs::write(dir.path().join("di-nuovo.txt.lanusb-part.etag"), "\"altro\"").unwrap();
    api.file_get(&key, "LAB-1", 0, "registro.txt", &dir.path().join("di-nuovo.txt")).await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("di-nuovo.txt")).unwrap(), text.as_bytes());

    // 5. Cartella e più file in un unico ZIP.
    let r = raw.get(format!("{base}/zip?client=X&paths={}", urlencode("Foto\nregistro.txt"))).send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["content-type"], "application/zip");
    let zip = r.bytes().await.unwrap();
    let zpath = dir.path().join("a.zip");
    std::fs::write(&zpath, &zip).unwrap();
    if let Ok(o) = std::process::Command::new("unzip").arg("-l").arg(&zpath).output() {
        let s = String::from_utf8_lossy(&o.stdout);
        assert!(s.contains("Foto/esempio.jpg") && s.contains("registro.txt"), "{s}");
        let o = std::process::Command::new("unzip").arg("-p").arg(&zpath).arg("registro.txt").output().unwrap();
        assert_eq!(o.stdout.len(), text.len());
    }
    // Il testo dentro lo ZIP è compresso, la foto no.
    assert!(zip.len() < text.len() / 20);
    let mut head = [0u8; 4];
    zip.as_ref().read_exact(&mut head).unwrap();
    assert_eq!(head, [0x50, 0x4b, 0x03, 0x04]);

    // 6. Caricamento grande dalla GUI in streaming: compresso al volo se
    //    conviene, così com'è se no; identico all'arrivo.
    let chunks = |data: Vec<u8>| futures_util::stream::iter(data.chunks(64 * 1024).map(|c| Ok(bytes::Bytes::copy_from_slice(c))).collect::<Vec<_>>());
    let big = "Una riga ripetuta per la prova del caricamento in streaming.\n".repeat(300_000).into_bytes();
    let h = reqwest::header::HeaderMap::new();
    let (r, sent) = api.forward_stream(reqwest::Method::PUT, &format!("/devices/{key}/file?client=X&path=grande.txt"), &h, chunks(big.clone()), Some(big.len() as u64)).await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    assert_eq!(std::fs::read(root.join("grande.txt")).unwrap(), big);
    assert!(sent * 20 < big.len() as u64, "in rete {sent} byte su {}", big.len());
    let rnd = noise(3 << 20);
    let (r, sent) = api.forward_stream(reqwest::Method::PUT, &format!("/devices/{key}/file?client=X&path=rumore.bin"), &h, chunks(rnd.clone()), Some(rnd.len() as u64)).await.unwrap();
    assert!(r.status().is_success());
    assert_eq!(sent, rnd.len() as u64);
    assert_eq!(std::fs::read(root.join("rumore.bin")).unwrap(), rnd);
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Dall'indirizzo pubblico si apre la pagina dei clienti e nient'altro, e un
/// tunnel puntato per sbaglio sulla porta dei PC non trova nessuno che si fida.
#[tokio::test(flavor = "multi_thread")]
async fn from_outside_only_the_customer_page() {
    let dir = tempfile::tempdir().unwrap();
    let (_api, addr, _) = start(dir.path()).await;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{addr}/api/v1");
    let link: serde_json::Value = http.post(format!("{base}/guests")).json(&serde_json::json!({ "kind": "take", "title": "Prova" })).send().await.unwrap().json().await.unwrap();
    let id = link["id"].as_str().unwrap().to_string();
    let bad = http.post(format!("{base}/guests/outside")).json(&serde_json::json!({ "on": true, "address": "http://192.0.2.2" })).send().await.unwrap();
    assert_eq!(bad.status(), 400);
    let v: serde_json::Value = http.post(format!("{base}/guests/outside")).json(&serde_json::json!({ "on": true, "address": "clienti.example.invalid" })).send().await.unwrap().json().await.unwrap();
    // Nessuno risponde a quell'indirizzo: acceso, ma non va ancora nei QR.
    assert!(v["on"] == true && v["ok"] == false && !v["error"].as_str().unwrap().is_empty(), "{v}");
    let out = format!("http://127.0.0.1:{}", v["port"]);
    for (path, want) in [
        (format!("/c/{id}"), 200),
        ("/m/guest.js".into(), 200),
        (format!("/api/v1/c/{id}"), 200),
        ("/api/v1/c/0123456789abcdef0123456789abcdef".into(), 404),
        ("/api/v1/hello".into(), 404),
        ("/api/v1/devices".into(), 404),
        ("/api/v1/guests".into(), 404),
        ("/api/v1/admin".into(), 404),
        ("/api/v1/pair".into(), 404),
        ("/m/".into(), 404),
        ("/".into(), 404),
    ] {
        assert_eq!(http.get(format!("{out}{path}")).send().await.unwrap().status(), want, "{path}");
    }
    let up = |n: usize| http.put(format!("{out}/api/v1/c/{id}/up/0123456789abcdef/a.jpg?offset=0&total={n}")).header("x-lanusb", "1").body(noise(n)).send();
    assert_eq!(up(10 << 20).await.unwrap().status(), 413);
    // Con meno di 10 GB liberi da fuori non si accetta niente.
    let room = lanusb::storage::space(dir.path()).is_none_or(|x| x.1 >= 10 << 30);
    assert_eq!(up(1 << 20).await.unwrap().status(), if room { 200 } else { 507 });
    // La porta dei PC, raggiunta da un tunnel.
    for (path, want) in [("/devices".to_string(), 401), ("/admin".into(), 401), (format!("/c/{id}"), 403)] {
        assert_eq!(http.get(format!("{base}{path}")).header("x-forwarded-for", "203.0.113.9").send().await.unwrap().status(), want, "{path}");
        assert_eq!(http.get(format!("{base}{path}")).header("cf-connecting-ip", "203.0.113.9").send().await.unwrap().status(), want, "{path}");
    }
    // Spento: chi ha la pagina aperta non passa più.
    http.post(format!("{base}/guests/outside")).json(&serde_json::json!({ "on": false, "address": "" })).send().await.unwrap();
    assert!(http.get(format!("{out}/api/v1/c/{id}")).send().await.is_err_and(|e| e.is_connect()) || http.get(format!("{out}/api/v1/c/{id}")).send().await.map_or(true, |r| r.status() == 404));
}
