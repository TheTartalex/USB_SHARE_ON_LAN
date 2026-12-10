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
async fn settings_cannot_be_changed_remotely_is_enforced_by_loopback_check() {
    // Le prove girano su 127.0.0.1, quindi qui si verifica solo il caso
    // ammesso; il rifiuto da indirizzo remoto è nel codice del server.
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
        client::run_use(&api2, &dev, &fast_opts("STRYKERV2"), Arc::new(SlowClient::default()), ProbeSet::default(), move |e| ev.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(e), async move {
            let _ = stop_rx.await;
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(4000)).await;
    assert!(!run.is_finished(), "il dispositivo non doveva essere tolto durante il collegamento");
    assert!(events.lock().unwrap_or_else(std::sync::PoisonError::into_inner).iter().any(|e| matches!(e, UseEvent::Attached { .. })));
    let now = client::find_device(&api.devices().await.unwrap(), "DS620").unwrap().state.holder.clone().map(|h| h.client);
    assert_eq!(now.as_deref(), Some("STRYKERV2"));
    stop_tx.send(()).unwrap();
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), run).await.unwrap().unwrap().unwrap(), UseEnd::Released);
}
