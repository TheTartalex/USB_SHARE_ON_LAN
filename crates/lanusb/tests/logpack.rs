//! Client abbinato che gestisce il server a distanza: impostazioni dei
//! dispositivi e pacchetto dei log di tutti i PC, con l'invio a un GitHub
//! finto.

use lanusb::client::ApiClient;
use lanusb::events::{EventKind, EventLog};
use lanusb::logpack::{Ask, Auto, LogPacks, PackState, PcFile, PcLogs, SendState};
use lanusb::net::Connector;
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::model::Mode;
use lanusb_core::spooler::PrintSpooler;
use std::sync::{Arc, Mutex};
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
        Ok(vec!["DNP DS620".into()])
    }
}

struct Lab {
    srv: Arc<Server>,
    addr: String,
    dir: tempfile::TempDir,
    _stop: tokio::sync::oneshot::Sender<()>,
}

async fn lab() -> Lab {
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
        // Come un altro PC: anche da 127.0.0.1 bisogna presentarsi.
        trust_loopback: false,
        discovery_port: None,
        scanner: Arc::new(lanusb_core::autoshare::scan::MockScanner::default()),
        print_sink: Arc::new(lanusb_core::autoshare::print::MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv.clone(), listener, async move {
        let _ = rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(300)).await;
    Lab { srv, addr, dir, _stop: tx }
}

/// Client abbinato e approvato.
async fn client(l: &Lab, name: &str) -> (ApiClient, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let c = Connector { data_dir: d.path().to_path_buf(), client_name: name.into(), discovery_port: 1, search_wait: Duration::from_millis(100), local_server: false, configured: vec![] };
    c.request_pairing(&l.addr).await.unwrap();
    l.srv.approve_client(name).unwrap();
    // Con l'abbinamento approvato `pair` salva il server tra i conosciuti.
    c.pair(Some(&l.addr), Duration::from_secs(5), |_, _| {}).await.unwrap();
    (c.connect(Some(&l.addr)).await.unwrap(), d)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_client_changes_device_settings_on_the_server() {
    let l = lab().await;
    let (api, _d) = client(&l, "LAB-1").await;
    assert!(api.info().await.unwrap().features.iter().any(|f| f == "manage"));
    let devs = api.devices().await.unwrap();
    let dnp = lanusb::client::find_device(&devs, "DS620").unwrap().key.0.clone();

    let mut s = api.settings(&dnp).await.unwrap();
    s.display_name = Some("Stampante grande".into());
    s.printer_queue = Some("DNP DS620".into());
    assert_eq!(api.put_settings(&dnp, &s).await.unwrap().name, "Stampante grande");
    let saved = std::fs::read_to_string(l.dir.path().join("devices.json")).unwrap();
    assert!(saved.contains("Stampante grande"), "salvato sul server: {saved}");
    assert_eq!(api.print_queues().await.unwrap(), vec!["DNP DS620".to_string()]);

    // Un programma da aprire sul server si aggiunge solo dal server.
    let mut bad = s.clone();
    bad.remote_apps.push(RemoteAppConfig { name: "Prova".into(), exe: "/bin/sh".into(), ..Default::default() });
    let e = api.put_settings(&dnp, &bad).await.unwrap_err().to_string();
    assert!(e.contains("solo dal server"), "{e}");
    let mut bad = s.clone();
    bad.printer_queue = Some("-o esegui".into());
    assert!(api.put_settings(&dnp, &bad).await.is_err());
    assert_eq!(api.settings(&dnp).await.unwrap().printer_queue.as_deref(), Some("DNP DS620"));

    // Senza abbinamento niente.
    let stranger = ApiClient::new(&l.addr).unwrap();
    assert!(stranger.put_settings(&dnp, &s).await.is_err());
    assert!(stranger.log_pack().await.is_err());

    // Un client escluso dal dispositivo non si riammette da solo.
    s.allowed_clients = vec!["LAB-2".into()];
    api.put_settings(&dnp, &s).await.unwrap();
    s.allowed_clients.clear();
    assert!(api.put_settings(&dnp, &s).await.is_err());

    // Spento sul server: vale subito, senza riavvio.
    let st = lanusb::server_admin::ServerSettings { clients_manage: false, ..Default::default() };
    st.save(l.dir.path()).unwrap();
    assert!(!api.info().await.unwrap().features.iter().any(|f| f == "manage"));
    let cam = lanusb::client::find_device(&devs, "Futudent").unwrap().key.0.clone();
    let mut c = api.settings(&cam).await.unwrap();
    c.mode = Mode::Disabled;
    assert!(api.put_settings(&cam, &c).await.unwrap_err().to_string().contains("solo dal suo PC"));
    assert!(api.log_pack_start("LAB-1", false, false).await.is_err());
}

fn logs(text: &str) -> PcLogs {
    PcLogs { version: "0.4.3".into(), os: "windows".into(), files: vec![PcFile { name: "log.txt".into(), text: text.into() }] }
}

fn unzip(bytes: &[u8]) -> std::collections::BTreeMap<String, String> {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("a.zip"), bytes).unwrap();
    let py = "import zipfile,sys,json;z=zipfile.ZipFile(sys.argv[1]);print(json.dumps({n:z.read(n).decode('utf-8','replace') for n in z.namelist()}))";
    let python = if cfg!(windows) { "python" } else { "python3" };
    let o = std::process::Command::new(python).args(["-I", "-c", py]).arg(d.path().join("a.zip")).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn package_holds_the_logs_of_every_pc() {
    let l = lab().await;
    let (one, _d1) = client(&l, "LAB-1").await;
    let (two, _d2) = client(&l, "LAB-2").await;
    let (_off, _d3) = client(&l, "SPENTO").await;

    // L'agente di LAB-2 è in ascolto e risponde con i suoi log.
    let start = two.events(u64::MAX, 0).await.unwrap().last;
    let agent = tokio::spawn(async move {
        let mut since = start;
        loop {
            let page = two.events(since, 10).await.unwrap();
            since = page.last;
            for e in page.events {
                if let EventKind::LogRequest { pack: id } = e.kind {
                    two.log_pack_put(&id, "nome-finto", &logs("riga di due")).await.unwrap();
                    return id;
                }
            }
        }
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    let id = one.log_pack_start("LAB-1", true, true).await.unwrap();
    one.log_pack_put(&id, "LAB-1", &logs("riga di uno")).await.unwrap();
    assert_eq!(agent.await.unwrap(), id);

    // Hanno risposto tutti quelli in ascolto: non si aspetta mezzo minuto.
    let mut p = serde_json::Value::Null;
    for _ in 0..100 {
        p = one.log_pack().await.unwrap()["pack"].take();
        if p["state"] != "collecting" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(p["state"], "ready", "{p}");
    assert_eq!(p["send"], "no", "nessuna destinazione: {p}");
    assert_eq!(p["missing"][0][0], "SPENTO", "{p}");
    assert!(one.log_pack_put(&id, "LAB-1", &logs("tardi")).await.is_err());

    let files = unzip(&one.log_pack_file(&id).await.unwrap());
    // Il nome è quello registrato sul server, non quello dichiarato.
    assert_eq!(files["pc-LAB-2/log.txt"], "riga di due");
    assert_eq!(files["pc-LAB-1/log.txt"], "riga di uno");
    assert!(files.contains_key("server/log.txt"), "{:?}", files.keys());
    assert!(files["LEGGIMI.txt"].contains("SPENTO"));

    // La destinazione (con il token) si vede e si cambia solo dal server.
    assert!(one.log_dest_set("a/b", "x", Auto::Off).await.is_err());
}

type Seen = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

/// GitHub finto: `tizio/privato` (scrivibile), `tizio/pubblico`,
/// `tizio/sola-lettura`.
async fn github(seen: Seen) -> String {
    use axum::extract::Path;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, put};
    let auth = |h: &HeaderMap| h.get("authorization").is_some_and(|v| v == "Bearer buono");
    let app = axum::Router::new()
        .route(
            "/repos/{o}/{r}",
            get(move |Path((_, r)): Path<(String, String)>, h: HeaderMap| async move {
                match r.as_str() {
                    _ if !auth(&h) => (StatusCode::UNAUTHORIZED, "{}".to_string()),
                    "privato" | "sola-lettura" => (StatusCode::OK, r#"{"private":true}"#.into()),
                    "pubblico" => (StatusCode::OK, r#"{"private":false}"#.into()),
                    _ => (StatusCode::NOT_FOUND, "{}".into()),
                }
            }),
        )
        .route(
            "/repos/{o}/{r}/contents/{*path}",
            put(move |Path((_, r, path)): Path<(String, String, String)>, h: HeaderMap, axum::Json(v): axum::Json<serde_json::Value>| async move {
                if !auth(&h) || r != "privato" {
                    return StatusCode::FORBIDDEN;
                }
                let b = lanusb_core::apphost::base64_decode(v["content"].as_str().unwrap()).unwrap();
                seen.lock().unwrap().push((path, b));
                StatusCode::CREATED
            })
            .layer(axum::extract::DefaultBodyLimit::disable()),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    a
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn packages_go_only_to_a_private_repository() {
    let seen: Seen = Arc::default();
    let api = github(seen.clone()).await;
    let dir = tempfile::tempdir().unwrap();
    let packs = LogPacks::with_api(dir.path(), &api);
    let set = |repo: &'static str, token: &'static str| {
        let p = packs.clone();
        async move { p.set_dest(repo, token, Auto::Daily).await }
    };
    assert!(set("tizio/pubblico", "buono").await.unwrap_err().contains("pubblico"));
    assert!(set("tizio/sola-lettura", "buono").await.unwrap_err().contains("Contents"));
    assert!(set("tizio/assente", "buono").await.is_err());
    assert!(set("tizio/privato", "sbagliato").await.is_err());
    assert!(set("tizio/privato", "").await.is_err());
    assert!(!packs.dest().ready(), "rifiutata: non si salva");
    set("https://github.com/tizio/privato", "buono").await.unwrap();
    assert_eq!(packs.dest().repo, "tizio/privato");
    // Token già salvato: si può cambiare il resto senza riscriverlo.
    set("tizio/privato", "").await.unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(dir.path().join("log-invio.json")).unwrap().permissions().mode() & 0o777, 0o600);
    }

    seen.lock().unwrap().clear();
    let ev = EventLog::default();
    let id = packs.start("PC Stampa", Ask { by: "PC Stampa", by_uploads: false, send: true, known: vec![] }, async { logs("del server") }, &ev).unwrap();
    assert!(packs.finished(&id).await);
    let p = packs.current().unwrap();
    assert_eq!((p.state, p.send), (PackState::Ready, SendState::Sent));
    let up = seen.lock().unwrap().clone();
    assert_eq!(up.len(), 1);
    assert!(up[0].0.starts_with("PC_Stampa/LanUSB-log-") && up[0].0.ends_with(".zip"), "{}", up[0].0);
    let files = unzip(&up[0].1);
    assert_eq!(files["server/log.txt"], "del server");
    assert!(!files.values().any(|t| t.contains("buono")), "il token non finisce nel pacchetto");
    assert!(LogPacks::with_api(dir.path(), &api).dest().last_sent.is_some());

    // Tolta: niente token sul disco.
    set("", "").await.unwrap();
    assert!(!std::fs::read_to_string(dir.path().join("log-invio.json")).unwrap().contains("buono"));
}
