//! App remota dal vivo: due postazioni guardano lo stesso programma, una
//! alla volta lo comanda; la cattura gira nel servizio (Debian, prove) o
//! nell'agente della sessione utente (Windows).

use futures_util::{SinkExt, StreamExt};
use lanusb::client::{ApiClient, WsStream};
use lanusb::remote::{HostStatus, MockSurface, ServerMsg, ViewerMsg};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use lanusb_core::model::Mode;
use lanusb_core::spooler::PrintSpooler;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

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

async fn start(dir: &std::path::Path, via_agent: bool) -> (Arc<Server>, ApiClient, String, tokio::sync::oneshot::Sender<()>) {
    let srv = Server::new(ServerConfig {
        name: "PC-Lab".into(),
        data_dir: dir.join("server"),
        backend: Arc::new(lanusb_core::backend::mock::MockBackend::sample_lab()),
        spooler: Arc::new(NoSpooler),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: via_agent,
        trust_loopback: true,
        discovery_port: None,
        scanner: Arc::new(lanusb_core::autoshare::scan::MockScanner::default()),
        print_sink: Arc::new(lanusb_core::autoshare::print::MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv.clone(), listener, async move {
        let _ = rx.await;
    }));
    let api = ApiClient::new(&addr).unwrap();
    let mut devices = vec![];
    for _ in 0..50 {
        devices = api.devices().await.unwrap_or_default();
        if !devices.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let scanner = devices.iter().find(|d| d.name.contains("V700")).expect("scanner finto").clone();
    let mut s = api.settings(&scanner.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.remote_apps = vec![RemoteAppConfig { name: "Epson Scan".into(), exe: r"C:\Epson\escndv.exe".into(), allowed_clients: vec!["Banco-1".into(), "Banco-2".into()], ..Default::default() }];
    api.put_settings(&scanner.key.0, &s).await.unwrap();
    let id = api.apps("Banco-1").await.unwrap()[0].id.clone();
    (srv, api, id, tx)
}

/// Prossimo stato (saltando le immagini) che soddisfa `ok`.
async fn state_until(ws: &mut WsStream, ok: impl Fn(&ServerMsg) -> bool) -> ServerMsg {
    let fut = async {
        loop {
            match ws.next().await.expect("collegamento chiuso").unwrap() {
                Message::Text(t) => {
                    let m: ServerMsg = serde_json::from_str(&t).unwrap();
                    if ok(&m) {
                        return m;
                    }
                }
                Message::Binary(_) => {}
                _ => {}
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), fut).await.expect("stato atteso non arrivato")
}

async fn frame(ws: &mut WsStream) -> bytes::Bytes {
    let fut = async {
        loop {
            if let Message::Binary(b) = ws.next().await.expect("collegamento chiuso").unwrap() {
                return b;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), fut).await.expect("nessuna immagine")
}

async fn send(ws: &mut WsStream, m: &ViewerMsg) {
    ws.send(Message::text(serde_json::to_string(m).unwrap())).await.unwrap();
}

fn controls(m: &ServerMsg) -> bool {
    matches!(m, ServerMsg::State { you: true, .. })
}

async fn wait_log(log: impl Fn() -> Vec<ViewerMsg>, n: usize) -> Vec<ViewerMsg> {
    for _ in 0..100 {
        let v = log();
        if v.len() >= n {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    log()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_viewers_one_controller() {
    let dir = tempfile::tempdir().unwrap();
    let (srv, api, id, stop) = start(dir.path(), false).await;

    // Postazione non ammessa: rifiutata prima di aprire la finestra.
    let e = api.view_app(&id, "Banco-9").await.unwrap_err();
    assert!(e.to_string().contains("non è ammesso"), "{e}");

    let mut a = api.view_app(&id, "Banco-1").await.unwrap();
    let st = state_until(&mut a, |m| matches!(m, ServerMsg::State { host: HostStatus::Running, w: 640, .. })).await;
    let ServerMsg::State { title, you, .. } = st;
    assert!(title.contains("Epson Scan"), "{title}");
    assert!(you, "il primo client comanda");
    let f = frame(&mut a).await;
    assert_eq!(&f[..2], &[0xFF, 0xD8], "JPEG");

    let mut b = api.view_app(&id, "Banco-2").await.unwrap();
    let st = state_until(&mut b, |m| matches!(m, ServerMsg::State { viewers, .. } if viewers.len() == 2)).await;
    let ServerMsg::State { controller, you, .. } = st;
    assert_eq!((controller.as_deref(), you), (Some("Banco-1"), false));
    frame(&mut b).await;
    assert_eq!(srv.remote_viewers(), vec![("Epson Scan".to_string(), 2)]);

    // Comanda Banco-1; Banco-2 è ignorata.
    send(&mut a, &ViewerMsg::Down { b: 0, x: 0.5, y: 0.5 }).await;
    send(&mut a, &ViewerMsg::Up { b: 0, x: 0.5, y: 0.5 }).await;
    send(&mut b, &ViewerMsg::Text { text: "no".into() }).await;
    send(&mut a, &ViewerMsg::Text { text: "ciào".into() }).await;
    let log = wait_log(|| srv.remote_mock_input(&id), 3).await;
    assert_eq!(log, vec![ViewerMsg::Down { b: 0, x: 0.5, y: 0.5 }, ViewerMsg::Up { b: 0, x: 0.5, y: 0.5 }, ViewerMsg::Text { text: "ciào".into() }]);

    // Banco-1 lascia: comanda Banco-2.
    send(&mut a, &ViewerMsg::Release).await;
    state_until(&mut b, controls).await;
    send(&mut b, &ViewerMsg::Key { code: "Enter".into(), down: true }).await;
    let log = wait_log(|| srv.remote_mock_input(&id), 4).await;
    assert_eq!(log.last(), Some(&ViewerMsg::Key { code: "Enter".into(), down: true }));

    // Banco-2 chiude: il comando torna a Banco-1.
    b.close(None).await.unwrap();
    drop(b);
    state_until(&mut a, |m| controls(m) && matches!(m, ServerMsg::State { viewers, .. } if viewers.len() == 1)).await;
    let _ = stop.send(());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn capture_in_user_session_agent() {
    let dir = tempfile::tempdir().unwrap();
    let (_srv, api, id, stop) = start(dir.path(), true).await;
    let log: Arc<Mutex<Vec<ViewerMsg>>> = Arc::default();

    // Senza agente la postazione aspetta (stato "in avvio").
    let mut a = api.view_app(&id, "Banco-1").await.unwrap();
    state_until(&mut a, |m| matches!(m, ServerMsg::State { host: HostStatus::Starting, .. })).await;

    // L'agente della sessione utente prende la richiesta e trasmette.
    let agent = ApiClient::new(&api.host_port()).unwrap();
    let r = agent.agent_next_stream().await.unwrap().expect("richiesta di trasmissione");
    assert_eq!(r.app.name, "Epson Scan");
    let ws = agent.ws_connect(&format!("/agent/stream/{}/{}", r.hub, r.gen)).await.unwrap();
    let l2 = log.clone();
    let host = tokio::spawn(lanusb::remote::serve_host_with(ws, move || Ok(Box::new(MockSurface::new("Epson Scan", l2)) as Box<dyn lanusb::remote::Surface>)));

    state_until(&mut a, |m| matches!(m, ServerMsg::State { host: HostStatus::Running, w: 640, .. })).await;
    frame(&mut a).await;
    send(&mut a, &ViewerMsg::Wheel { dy: 2.0, x: 0.1, y: 0.9 }).await;
    let got = wait_log(|| log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone(), 1).await;
    assert_eq!(got, vec![ViewerMsg::Wheel { dy: 2.0, x: 0.1, y: 0.9 }]);

    // L'agente si ferma (utente uscito da Windows): la postazione lo sa.
    host.abort();
    state_until(&mut a, |m| matches!(m, ServerMsg::State { host: HostStatus::Failed { .. }, .. })).await;
    let _ = stop.send(());
}

/// «Stampa con LanUSB»: la foto nella cartella di scambio, poi «Stampa
/// immagini» del server come programma per quel solo client, guardato
/// dalla finestra flottante (`multi=1`, immagini con il numero di finestra).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn print_wizard_for_one_client() {
    let dir = tempfile::tempdir().unwrap();
    let (_srv, api, _, stop) = start(dir.path(), false).await;
    let base = format!("http://{}/api/v1", api.host_port());
    let http = reqwest::Client::new();
    let r = http.put(format!("{base}/exchange/foto.jpg?client=Banco-1")).body(vec![0xFFu8, 0xD8, 0xFF, 0xD9]).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let r = http.post(format!("{base}/print-wizard?client=Banco-1")).json(&serde_json::json!({ "name": "manca.jpg" })).send().await.unwrap();
    assert_eq!(r.status(), 404, "file non caricato");
    let r: serde_json::Value = http.post(format!("{base}/print-wizard?client=Banco-1")).json(&serde_json::json!({ "name": "foto.jpg" })).send().await.unwrap().json().await.unwrap();
    let id = r["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("print-"), "{id}");

    // Solo per chi l'ha chiesta.
    assert!(api.ws_connect(&format!("/apps/{id}/view?client=Banco-2&multi=1")).await.is_err());
    let mut ws = api.ws_connect(&format!("/apps/{id}/view?client=Banco-1&multi=1")).await.unwrap();
    let st = state_until(&mut ws, |m| matches!(m, ServerMsg::State { host: HostStatus::Running, .. })).await;
    let ServerMsg::State { title, .. } = st;
    assert!(title.contains("Stampa immagini") || title.contains("Print Pictures"), "{title}");
    frame(&mut ws).await;
    let _ = stop.send(());
}

/// Più foto insieme in «Stampa immagini»: cartella della singola stampa,
/// foto grosse a blocchi che riprendono da dove erano, elenco completo.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn print_wizard_with_many_big_photos() {
    let dir = tempfile::tempdir().unwrap();
    let (_srv, api, _, stop) = start(dir.path(), false).await;
    let base = format!("http://{}/api/v1", api.host_port());
    let http = reqwest::Client::new();
    let batch = "0123456789abcdef0123456789abcdef";
    let big: Vec<u8> = (0..19_000_003u32).map(|i| (i % 253) as u8).collect();
    let mut names = Vec::new();
    for (n, data) in [("Foto è 1.jpg", &big[..9_500_000]), ("due.tif", &big[..]), ("tre.png", &big[..10])] {
        let p = dir.path().join(n);
        std::fs::write(&p, data).unwrap();
        names.push(n);
        if n == "due.tif" {
            // La rete era caduta dopo il primo blocco: quando riparte da
            // capo il server lo accetta e il file resta giusto.
            let r = http.put(format!("{base}/exchange/{n}?client=Banco-1&batch={batch}&offset=0&total={}", data.len())).body(data[..5_000_000].to_vec()).send().await.unwrap();
            assert!(r.status().is_success(), "{}", r.status());
            // Un blocco fuori posto non rovina niente: risponde quanto ha.
            let r: serde_json::Value = http.put(format!("{base}/exchange/{n}?client=Banco-1&batch={batch}&offset=9000000&total={}", data.len())).body(vec![1u8; 100]).send().await.unwrap().json().await.unwrap();
            assert_eq!(r["size"], 5_000_000);
        }
        let sent = std::sync::atomic::AtomicU64::new(0);
        api.exchange_send("Banco-1", batch, n, &p, true, |b| sent.store(b, std::sync::atomic::Ordering::Relaxed)).await.unwrap();
        assert_eq!(sent.into_inner(), data.len() as u64);
        let r = http.get(format!("{base}/exchange/{n}?client=Banco-1&batch={batch}")).send().await.unwrap();
        assert!(r.bytes().await.unwrap() == data, "{n} diverso");
    }
    let ask = |names: Vec<&str>| http.post(format!("{base}/print-wizard?client=Banco-1&batch={batch}")).json(&serde_json::json!({ "names": names })).send();
    assert_eq!(ask(vec!["due.tif", "manca.jpg"]).await.unwrap().status(), 404);
    let r: serde_json::Value = ask(names).await.unwrap().json().await.unwrap();
    assert!(r["id"].as_str().is_some_and(|i| i.starts_with("print-")), "{r}");
    let _ = stop.send(());
}
