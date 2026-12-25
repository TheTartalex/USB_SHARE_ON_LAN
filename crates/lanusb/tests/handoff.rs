//! Prova completa su rete locale (127.0.0.1): server con dispositivi finti,
//! due postazioni che si contendono lo scanner, passaggio automatico.

use lanusb::client::{self, ApiClient, UseEnd, UseEvent, UseOptions};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::arbiter::RevokeReason;
use lanusb_core::backend::mock::{MockBackend, MockClient};
use lanusb_core::model::Mode;
use lanusb_core::probe::{ManualProbe, ProbeSet};
use lanusb_core::spooler::PrintSpooler;
use lanusb_core::time::Dur;
use std::sync::atomic::Ordering;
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
        Ok(vec![])
    }
}

async fn start_server() -> (ApiClient, tokio::sync::oneshot::Sender<()>, tempfile::TempDir) {
    start_server_in(tempfile::tempdir().unwrap(), Arc::new(NoSpooler)).await
}

async fn start_server_in(dir: tempfile::TempDir, spooler: Arc<dyn PrintSpooler>) -> (ApiClient, tokio::sync::oneshot::Sender<()>, tempfile::TempDir) {
    let srv = Server::new(ServerConfig {
        name: "PC-Stampa".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::sample_lab()),
        spooler,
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
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
        let _ = rx.await;
    }));
    let api = ApiClient::new(&format!("127.0.0.1:{}", addr.port())).unwrap();
    // Attende la prima lettura dei dispositivi.
    for _ in 0..50 {
        if api.devices().await.map(|d| !d.is_empty()).unwrap_or(false) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    (api, tx, dir)
}

fn fast_opts(name: &str) -> UseOptions {
    UseOptions {
        client_name: name.into(),
        urgent: false,
        poll_every: Duration::from_millis(100),
        heartbeat_every: Duration::from_millis(150),
        attach_attempts: 3,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_are_classified_and_settings_persist() {
    let (api, _stop, dir) = start_server().await;
    let devs = api.devices().await.unwrap();
    let v700 = client::find_device(&devs, "V700").unwrap();
    assert_eq!(v700.kind, lanusb_core::model::DeviceKind::Scanner);
    // Condiviso fin dall'inizio: USB fisico e coda li sceglie il client.
    assert_eq!(v700.mode, Mode::AutoShare);
    assert_eq!(v700.services, vec!["physical".to_string(), "scan".to_string()]);
    let dnp = client::find_device(&devs, "DS620").unwrap();
    assert_eq!(dnp.kind, lanusb_core::model::DeviceKind::Printer);

    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.printer_queue = Some("DNP DS620".into());
    let view = api.put_settings(&dnp.key.0, &s).await.unwrap();
    assert_eq!(view.mode, Mode::AutoShare);
    assert_eq!(view.services, vec!["physical".to_string(), "print".to_string()]);
    // Le impostazioni di prima «USB fisico» valgono come condiviso.
    s.mode = Mode::Physical;
    assert_eq!(api.put_settings(&dnp.key.0, &s).await.unwrap().mode, Mode::AutoShare);
    let saved = std::fs::read_to_string(dir.path().join("devices.json")).unwrap();
    assert!(saved.contains("\"DNP DS620\""));
    assert!(client::shared_usage_hint(&view, "pc-stampa").unwrap().contains(r"\\pc-stampa\DNP DS620"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn busy_scan_is_respected_then_device_passes_to_waiting_workstation() {
    let (api, _stop, _dir) = start_server().await;
    let devs = api.devices().await.unwrap();
    let v700 = client::find_device(&devs, "V700").unwrap().clone();

    // Regole veloci per la prova.
    let mut s = api.settings(&v700.key.0).await.unwrap();
    s.policy.startup_grace = Dur::ms(300);
    s.policy.request_grace = Dur::ms(800);
    s.policy.idle_handoff_with_queue = Dur::ms(600);
    s.policy.heartbeat_timeout = Dur::secs(3);
    api.put_settings(&v700.key.0, &s).await.unwrap();

    // Banco-1 prende lo scanner e avvia una "scansione".
    let scanning = ManualProbe::default();
    scanning.0.store(true, Ordering::Relaxed);
    let mut probes_a = ProbeSet::default();
    probes_a.push(scanning.clone());
    let events_a = Arc::new(Mutex::new(Vec::new()));
    let ev_a = events_a.clone();
    let (api_a, dev_a) = (api.clone(), v700.clone());
    let a = tokio::spawn(async move {
        client::run_use(&api_a, &dev_a, &fast_opts("Banco-1"), Arc::new(MockClient::default()), probes_a, move |e| ev_a.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(e), std::future::pending()).await
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(events_a.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::Attached { .. })));

    // Reception lo chiede: va in coda.
    let events_b = Arc::new(Mutex::new(Vec::new()));
    let ev_b = events_b.clone();
    let (api_b, dev_b) = (api.clone(), v700.clone());
    let (stop_b_tx, stop_b_rx) = tokio::sync::oneshot::channel::<()>();
    let b = tokio::spawn(async move {
        client::run_use(&api_b, &dev_b, &fast_opts("Reception"), Arc::new(MockClient::default()), ProbeSet::default(), move |e| ev_b.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(e), async move {
            let _ = stop_b_rx.await;
        })
        .await
    });

    // La scansione dura ben oltre il tempo concesso: Banco-1 la deve finire.
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert!(!a.is_finished(), "lavoro in corso: non va interrotto");
    assert!(events_a.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::HandoffRequested { to, .. } if to == "Reception")));
    assert!(events_b.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::Waiting { position: 1, holder: Some(h) } if h == "Banco-1")));
    let status = lanusb::format::device_status(client::find_device(&api.devices().await.unwrap(), "V700").unwrap());
    assert!(status.contains("Banco-1") && status.contains("Reception"), "{status}");

    // Fine scansione: scadenza già passata, lo scanner passa a Reception.
    scanning.0.store(false, Ordering::Relaxed);
    let end_a = tokio::time::timeout(Duration::from_secs(5), a).await.expect("Banco-1 doveva cedere").unwrap().unwrap();
    assert_eq!(end_a, UseEnd::Revoked(RevokeReason::GraceExpired));
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(events_b.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::Attached { .. })));

    // Reception rilascia: lo scanner torna libero.
    stop_b_tx.send(()).unwrap();
    let end_b = tokio::time::timeout(Duration::from_secs(5), b).await.unwrap().unwrap().unwrap();
    assert_eq!(end_b, UseEnd::Released);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let devs = api.devices().await.unwrap();
    assert!(client::find_device(&devs, "V700").unwrap().state.holder.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_can_be_changed_from_the_server_pc() {
    // Da un client abbinato: vedi `tests/logpack.rs`.
    let (api, _stop, _dir) = start_server().await;
    let devs = api.devices().await.unwrap();
    let cam = client::find_device(&devs, "Futudent").unwrap();
    assert_eq!(cam.kind, lanusb_core::model::DeviceKind::Webcam);
    let mut s = api.settings(&cam.key.0).await.unwrap();
    s.mode = Mode::Disabled;
    assert_eq!(api.put_settings(&cam.key.0, &s).await.unwrap().mode, Mode::Disabled);
    let err = api.use_device(&cam.key.0, "Banco-1", false).await.unwrap_err();
    assert!(err.to_string().contains("non è condiviso"), "{err}");
}

/// Collegamento lento (su Windows il primo collegamento di una stampante
/// installa il driver): oltre il limite dei segni di vita del server.
#[derive(Default)]
struct SlowClient(MockClient);

impl lanusb_core::backend::client::ClientBackend for SlowClient {
    fn attach(&self, host: &str, tcp_port: u16, busid: &str) -> lanusb_core::backend::Result<lanusb_core::backend::client::ImportedPort> {
        std::thread::sleep(Duration::from_millis(2500));
        self.0.attach(host, tcp_port, busid)
    }
    fn detach(&self, port: u32) -> lanusb_core::backend::Result<()> {
        self.0.detach(port)
    }
    fn ports(&self) -> lanusb_core::backend::Result<Vec<lanusb_core::backend::client::ImportedPort>> {
        self.0.ports()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn slow_attach_keeps_the_device() {
    let (api, _stop, _dir) = start_server().await;
    let dnp = client::find_device(&api.devices().await.unwrap(), "DS620").unwrap().clone();
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.policy.heartbeat_timeout = Dur::secs(1);
    api.put_settings(&dnp.key.0, &s).await.unwrap();

    let events = Arc::new(Mutex::new(Vec::new()));
    let ev = events.clone();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (api2, dev) = (api.clone(), dnp.clone());
    let run = tokio::spawn(async move {
        client::run_use(&api2, &dev, &fast_opts("BANCO-1"), Arc::new(SlowClient::default()), ProbeSet::default(), move |e| ev.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(e), async move {
            let _ = stop_rx.await;
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(4000)).await;
    assert!(!run.is_finished(), "il dispositivo non doveva essere tolto durante il collegamento");
    assert!(events.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::Attached { .. })));
    let now = client::find_device(&api.devices().await.unwrap(), "DS620").unwrap().state.holder.clone().map(|h| h.client);
    assert_eq!(now.as_deref(), Some("BANCO-1"));
    stop_tx.send(()).unwrap();
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), run).await.unwrap().unwrap().unwrap(), UseEnd::Released);
}

/// Tolto dal server perché fermo: il comando si chiude anche se la finestra
/// tiene aperto il suo ingresso. Restava appeso, e nella scheda c'era ancora
/// «Rilascia» al posto di «Usa in USB fisico» (e i preferiti non tornavano).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn use_command_ends_when_the_server_takes_the_device_back() {
    let (api, _stop, _dir) = start_server().await;
    let devs = api.devices().await.unwrap();
    let dnp = client::find_device(&devs, "DS620").unwrap().clone();
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    assert_eq!(s.policy.idle_release_alone, None, "le stampanti restano collegate");
    s.policy.startup_grace = Dur::secs(0);
    s.policy.idle_release_alone = Some(Dur::secs(1));
    api.put_settings(&dnp.key.0, &s).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_lanusb"))
        .args(["use", &dnp.key.0, "--server", &api.host_port(), "--name", "PC-A", "--mock-client", "--release-on-stdin-close"])
        .env("HOME", home.path())
        .env("XDG_CONFIG_HOME", home.path())
        .env("XDG_DATA_HOME", home.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let _open = child.stdin.take().unwrap();
    let status = tokio::time::timeout(Duration::from_secs(15), child.wait()).await.expect("il comando è rimasto appeso");
    assert!(status.unwrap().success());
    let mut out = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut child.stdout.take().unwrap(), &mut out).await.unwrap();
    assert!(out.contains("DS620"), "{out}");
}

/// Coda finta che ricorda la pausa, come Windows e CUPS dopo un riavvio.
#[derive(Default)]
struct StickySpooler(std::sync::Mutex<std::collections::BTreeSet<String>>);
impl PrintSpooler for StickySpooler {
    fn job_count(&self, _: &str) -> lanusb_core::backend::Result<usize> {
        Ok(0)
    }
    fn pause(&self, q: &str) -> lanusb_core::backend::Result<()> {
        self.0.lock().unwrap().insert(q.into());
        Ok(())
    }
    fn resume(&self, q: &str) -> lanusb_core::backend::Result<()> {
        self.0.lock().unwrap().remove(q);
        Ok(())
    }
    fn queues(&self) -> lanusb_core::backend::Result<Vec<String>> {
        Ok(vec!["EPSON SL-D800 Series".into(), "Ufficio".into()])
    }
}

/// Server riavviato durante un prestito: la coda che avevamo messo in pausa
/// riparte da sola; quella fermata da qualcun altro resta com'è.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queue_paused_for_a_loan_resumes_after_a_server_restart() {
    let q = "EPSON SL-D800 Series";
    let spooler = Arc::new(StickySpooler::default());
    let has = |n: &str| spooler.0.lock().unwrap().contains(n);
    let (api, stop, dir) = start_server_in(tempfile::tempdir().unwrap(), spooler.clone()).await;
    let devs = api.devices().await.unwrap();
    let dnp = client::find_device(&devs, "DS620").unwrap().clone();
    let mut s = api.settings(&dnp.key.0).await.unwrap();
    s.printer_queue = Some(q.into());
    s.policy.shared_quiet_before_borrow = Dur::secs(0);
    api.put_settings(&dnp.key.0, &s).await.unwrap();
    let (a, d) = (api.clone(), dnp.clone());
    let using = tokio::spawn(async move { client::run_use(&a, &d, &fast_opts("PC-A"), Arc::new(MockClient::default()), Default::default(), |_| {}, std::future::pending::<()>()).await });
    for _ in 0..100 {
        if has(q) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(has(q), "in pausa durante il prestito");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(has(q), "e ci resta finché dura");
    spooler.0.lock().unwrap().insert("Ufficio".into());
    // Il PC si riavvia: niente rilascio, la pausa resta in Windows.
    using.abort();
    drop(stop);
    let copy = tempfile::tempdir().unwrap();
    for e in std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.path().is_file()) {
        std::fs::copy(e.path(), copy.path().join(e.file_name())).unwrap();
    }
    spooler.0.lock().unwrap().insert(q.into());
    let (_api, _stop, _dir) = start_server_in(copy, spooler.clone()).await;
    for _ in 0..60 {
        if !has(q) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!has(q), "ripresa da sola");
    assert!(has("Ufficio"), "le code fermate da altri non si toccano");
}

/// Client che non riesce a collegare: ogni tentativo dura e poi fallisce.
#[derive(Default)]
struct BusyClient(MockClient);
impl lanusb_core::backend::client::ClientBackend for BusyClient {
    fn attach(&self, _: &str, _: u16, _: &str) -> lanusb_core::backend::Result<lanusb_core::backend::client::ImportedPort> {
        std::thread::sleep(Duration::from_millis(1500));
        Err(lanusb_core::backend::BackendError::Failed { cmd: "usbip attach".into(), code: Some(1), stderr: "error: Device busy (already exported).".into() })
    }
    fn detach(&self, port: u32) -> lanusb_core::backend::Result<()> {
        self.0.detach(port)
    }
    fn ports(&self) -> lanusb_core::backend::Result<Vec<lanusb_core::backend::client::ImportedPort>> {
        self.0.ports()
    }
}

/// «Rilascia» mentre si sta ancora collegando: il server torna libero
/// subito, senza aspettare la fine dei tentativi.
#[tokio::test(flavor = "multi_thread")]
async fn release_while_connecting_frees_the_device_at_once() {
    let (api, _stop, _dir) = start_server().await;
    let dev = client::find_device(&api.devices().await.unwrap(), "DS620").unwrap().clone();
    let key = dev.key.0.clone();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let events = Arc::new(Mutex::new(Vec::new()));
    let (a, ev) = (api.clone(), events.clone());
    let using = tokio::spawn(async move {
        client::run_use(&a, &dev, &fast_opts("BANCO-1"), Arc::new(BusyClient::default()), ProbeSet::default(), move |e| ev.lock().unwrap().push(e), async move {
            let _ = rx.await;
        })
        .await
    });
    // A metà del secondo tentativo.
    tokio::time::sleep(Duration::from_millis(3000)).await;
    tx.send(()).unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let holder = api.devices().await.unwrap().into_iter().find(|d| d.key.0 == key).unwrap().state.holder;
    assert!(holder.is_none(), "ancora occupato: {holder:?}");
    assert_eq!(tokio::time::timeout(Duration::from_secs(4), using).await.unwrap().unwrap().unwrap(), UseEnd::Released);
    let retry = events.lock().unwrap().iter().any(|e| matches!(e, UseEvent::AttachRetry { error, .. } if error.contains("server") && !error.contains("busy (already")));
    assert!(retry, "il motivo va spiegato: {:?}", events.lock().unwrap());
}
