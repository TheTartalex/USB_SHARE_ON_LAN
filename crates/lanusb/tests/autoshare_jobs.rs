//! AutoShare: coda di scansioni e stampe tra più postazioni.

use lanusb::client::{self, ApiClient};
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::autoshare::jobs::JobState;
use lanusb_core::autoshare::print::{FitMode, MockSink, PrintSettings};
use lanusb_core::autoshare::scan::{MockScanner, ScanSettings, ScanSource};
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

async fn wait_state(api: &ApiClient, id: lanusb_core::autoshare::jobs::JobId, want: fn(&JobState) -> bool) -> lanusb::jobs::JobView {
    for _ in 0..100 {
        let j = api.job(id).await.unwrap();
        if want(&j.state) {
            return j;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("stato atteso non raggiunto: {:?}", api.job(id).await.unwrap().state);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn scans_and_prints_are_queued_fairly() {
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(MockSink::default());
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
        scanner: Arc::new(MockScanner { delay: Duration::from_millis(150) }),
        print_sink: sink.clone(),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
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
    let v700 = client::find_device(&devs, "V700").unwrap().key.0.clone();
    let dnp = client::find_device(&devs, "DS620").unwrap().key.0.clone();

    // Non condiviso: niente coda.
    let mut s = api.settings(&v700).await.unwrap();
    s.mode = Mode::Disabled;
    api.put_settings(&v700, &s).await.unwrap();
    let e = api.scan(&v700, "LAB-1", &ScanSettings::default()).await.unwrap_err().to_string();
    assert!(e.contains("non è condiviso"), "{e}");

    // Condiviso: ogni client sceglie la coda (AutoShare) o l'USB fisico.
    s.mode = Mode::AutoShare;
    api.put_settings(&v700, &s).await.unwrap();

    // Due postazioni: la prima tiene lo scanner riservato finché non mette l'originale.
    let a = api.scan(&v700, "LAB-1", &ScanSettings { dpi: 600, ..Default::default() }).await.unwrap();
    let b = api.scan(&v700, "LAB-2", &ScanSettings::default()).await.unwrap();
    let a = wait_state(&api, a.id, |s| *s == JobState::WaitingConfirm).await;
    assert_eq!(a.title, "Scansione 600 dpi");
    let bj = api.job(b.id).await.unwrap();
    assert_eq!(bj.state, JobState::Queued);
    assert_eq!(bj.position, Some(2));
    // Solo chi l'ha mandata può confermare o scaricare.
    assert!(api.confirm_job(a.id, "LAB-2").await.is_err());
    api.confirm_job(a.id, "LAB-1").await.unwrap();
    let a = wait_state(&api, a.id, |s| *s == JobState::Done).await;
    assert!(a.has_result);
    assert!(api.job_result(a.id, "LAB-2").await.is_err());
    let (bytes, name) = api.job_result(a.id, "LAB-1").await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("600 dpi"));
    assert!(name.ends_with(".tiff"), "{name}");

    // Ora tocca a LAB-2: annulla.
    wait_state(&api, b.id, |s| *s == JobState::WaitingConfirm).await;
    api.cancel_job(b.id, "LAB-2").await.unwrap();
    assert_eq!(api.job(b.id).await.unwrap().state, JobState::Cancelled);

    // Alimentatore: niente conferma; giro completo con il comando della postazione.
    let feeder = ScanSettings { source: ScanSource::Feeder, ..Default::default() };
    let (bytes, _) = client::run_scan(&api, &v700, "LAB-2", &feeder, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("Feeder"));
    // Piano: la conferma arriva dalla funzione della postazione.
    let (bytes, _) = client::run_scan(&api, &v700, "LAB-3", &ScanSettings { preview: true, ..Default::default() }, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert!(String::from_utf8_lossy(&bytes).contains("75 dpi"), "anteprima a 75 dpi");

    // Stampa con preset del principale.
    let mut p = api.settings(&dnp).await.unwrap();
    p.mode = Mode::AutoShare;
    p.printer_queue = Some("DNP_DS620".into());
    p.print_presets.insert("15x20 opaco".into(), PrintSettings { media: Some("w432h576".into()), fit: Some(FitMode::Fill), options: [("Finish".into(), "Matte".into())].into(), ..Default::default() });
    api.put_settings(&dnp, &p).await.unwrap();
    let req = PrintSettings { copies: 2, preset: Some("15x20 opaco".into()), ..Default::default() };
    let j = api.print(&dnp, "LAB-1", "../foto 01.jpg", &req, vec![0xFF, 0xD8, 1, 2, 3]).await.unwrap();
    let j = wait_state(&api, j.id, |s| *s == JobState::Done).await;
    assert_eq!(j.title, "foto 01.jpg ×2");
    let got = sink.received.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].0, "DNP_DS620");
    assert!(got[0].1.ends_with("foto 01.jpg"));
    assert_eq!(got[0].2.media.as_deref(), Some("w432h576"));
    assert_eq!(got[0].2.copies, 2);
    // Preset inesistente: rifiutato subito.
    let bad = PrintSettings { preset: Some("A4".into()), ..Default::default() };
    assert!(api.print(&dnp, "LAB-1", "x.jpg", &bad, vec![1]).await.unwrap_err().to_string().contains("preset"));
    // Uno scanner non stampa.
    assert!(api.print(&v700, "LAB-1", "x.jpg", &req, vec![1]).await.is_err());

    let list = api.jobs(&v700).await.unwrap();
    assert!(list.len() >= 4);
}

/// Da 127.0.0.1 si fidano solo i programmi di LanUSB: una pagina web aperta
/// sul server (stessa macchina) non può approvare postazioni né usare
/// dispositivi senza abbinarsi.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn web_pages_on_the_server_are_not_trusted() {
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
        scanner: Arc::new(MockScanner::default()),
        print_sink: Arc::new(MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
        let _ = rx.await;
    }));
    let http = reqwest::Client::new();
    let url = |p: &str| format!("http://{addr}/api/v1{p}");
    // Programma di LanUSB: passa.
    let r = http.get(url("/clients")).send().await.unwrap();
    assert_eq!(r.status(), 200);
    // Modulo di un sito che punta a 127.0.0.1 (CSRF).
    let r = http.post(url("/clients/LAB-1/approve")).header("origin", "http://sito.example").header("sec-fetch-site", "cross-site").send().await.unwrap();
    assert_eq!(r.status(), 401);
    // DNS rebinding: stessa origine per il browser, ma resta un browser.
    let r = http.get(url("/clients")).header("sec-fetch-mode", "cors").header("sec-fetch-site", "same-origin").send().await.unwrap();
    assert_eq!(r.status(), 401);
    // Le presentazioni restano aperte a tutti.
    let r = http.get(url("/hello?nonce=abc")).header("origin", "http://sito.example").send().await.unwrap();
    assert_ne!(r.status(), 401);
}

/// Stampante che si ferma (spenta o scollegata a metà lavoro): la stampa
/// AutoShare resta in corso con il motivo, e quando è ferma la può togliere
/// anche un'altra postazione, così la coda riparte.
#[derive(Default)]
struct StuckSink {
    stuck: std::sync::atomic::AtomicBool,
    submitted: std::sync::Mutex<Vec<String>>,
    removed: std::sync::Mutex<Vec<String>>,
}
impl lanusb_core::autoshare::print::PrintSink for StuckSink {
    fn name(&self) -> &'static str {
        "stuck"
    }
    fn submit(&self, _: &str, _: &std::path::Path, title: &str, _: &PrintSettings) -> lanusb_core::backend::Result<String> {
        let mut g = self.submitted.lock().unwrap();
        g.push(title.to_string());
        Ok(format!("job-{}", g.len()))
    }
    fn is_done(&self, _: &str, r: &str) -> lanusb_core::backend::Result<bool> {
        // Solo la prima stampa si pianta.
        Ok(r != "job-1")
    }
    fn problem(&self, _: &str, _: &str) -> lanusb_core::backend::Result<Option<String>> {
        Ok(self.stuck.load(std::sync::atomic::Ordering::SeqCst).then(|| "Errore della stampante".to_string()))
    }
    fn remove(&self, _: &str, r: &str) -> lanusb_core::backend::Result<()> {
        self.removed.lock().unwrap().push(r.to_string());
        Ok(())
    }
}

/// Coda del sistema finta: lavori mandati da altri programmi e postazioni.
#[derive(Default)]
struct FakeSpooler {
    jobs: std::sync::Mutex<Vec<lanusb_core::spooler::SysJob>>,
    actions: std::sync::Mutex<Vec<(u32, lanusb_core::spooler::JobAction)>>,
    purged: std::sync::Mutex<Vec<u32>>,
}
impl PrintSpooler for FakeSpooler {
    fn job_count(&self, _: &str) -> lanusb_core::backend::Result<usize> {
        Ok(self.jobs.lock().unwrap().len())
    }
    fn pause(&self, _: &str) -> lanusb_core::backend::Result<()> {
        Ok(())
    }
    fn resume(&self, _: &str) -> lanusb_core::backend::Result<()> {
        Ok(())
    }
    fn queues(&self) -> lanusb_core::backend::Result<Vec<String>> {
        Ok(vec!["DNP_DS620".into()])
    }
    fn jobs(&self, _: &str) -> lanusb_core::backend::Result<Vec<lanusb_core::spooler::SysJob>> {
        Ok(self.jobs.lock().unwrap().clone())
    }
    fn control(&self, _: &str, id: u32, a: lanusb_core::spooler::JobAction) -> lanusb_core::backend::Result<()> {
        use lanusb_core::spooler::{job_status, JobAction};
        self.actions.lock().unwrap().push((id, a));
        let mut g = self.jobs.lock().unwrap();
        match a {
            JobAction::Delete => g.retain(|j| j.id != id),
            JobAction::Restart | JobAction::Resume => g.iter_mut().filter(|j| j.id == id).for_each(|j| j.status &= !(job_status::ERROR | job_status::OFFLINE | job_status::BLOCKED | job_status::PAUSED)),
        }
        Ok(())
    }
    fn purge_stuck(&self, _: &str, ids: &[u32]) -> lanusb_core::backend::Result<()> {
        self.purged.lock().unwrap().extend_from_slice(ids);
        self.jobs.lock().unwrap().retain(|j| !ids.contains(&j.id));
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stuck_prints_do_not_block_the_queue() {
    use lanusb_core::spooler::{job_status, JobAction, SysJob};
    let dir = tempfile::tempdir().unwrap();
    let sink = Arc::new(StuckSink::default());
    let spooler = Arc::new(FakeSpooler::default());
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    spooler.jobs.lock().unwrap().extend([
        SysJob { id: 7, document: "Fattura.pdf".into(), owner: "utente1".into(), status: job_status::ERROR, position: 1, submitted: Some(now - 120), ..Default::default() },
        SysJob { id: 8, document: "Foto.jpg".into(), owner: "utente2".into(), position: 2, submitted: Some(now - 60), ..Default::default() },
    ]);
    let srv = Server::new(ServerConfig {
        name: "PC-Stampa".into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::sample_lab()),
        spooler: spooler.clone(),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: false,
        trust_loopback: true,
        discovery_port: None,
        scanner: Arc::new(MockScanner { delay: Duration::from_millis(50) }),
        print_sink: sink.clone(),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (_tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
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
    let dnp = client::find_device(&devs, "DS620").unwrap().key.0.clone();
    let mut p = api.settings(&dnp).await.unwrap();
    p.mode = Mode::AutoShare;
    p.printer_queue = Some("DNP_DS620".into());
    api.put_settings(&dnp, &p).await.unwrap();

    // --- Coda AutoShare: la prima stampa si pianta.
    let a = api.print(&dnp, "LAB-1", "a.jpg", &PrintSettings::default(), vec![1, 2, 3]).await.unwrap();
    let b = api.print(&dnp, "LAB-2", "b.jpg", &PrintSettings::default(), vec![4, 5, 6]).await.unwrap();
    wait_state(&api, a.id, |s| *s == JobState::Running).await;
    // Finché va avanti normalmente è solo di chi l'ha mandata.
    let e = api.cancel_job(a.id, "LAB-2").await.unwrap_err().to_string();
    assert!(!e.is_empty());
    sink.stuck.store(true, std::sync::atomic::Ordering::SeqCst);
    let mut note = None;
    for _ in 0..80 {
        let j = api.job(a.id).await.unwrap();
        if j.note.is_some() {
            note = Some(j);
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let j = note.expect("il motivo del blocco compare nella coda");
    assert!(j.blocked && j.note.as_deref() == Some("Errore della stampante"), "{j:?}");
    assert_eq!(api.job(b.id).await.unwrap().state, JobState::Queued);
    // Ferma: la toglie anche LAB-2, la stampa sparisce dalla coda del sistema
    // e tocca alla stampa successiva.
    api.cancel_job(a.id, "LAB-2").await.unwrap();
    assert_eq!(api.job(a.id).await.unwrap().state, JobState::Cancelled);
    wait_state(&api, b.id, |s| *s == JobState::Done).await;
    assert_eq!(*sink.removed.lock().unwrap(), vec!["job-1".to_string()]);
    assert_eq!(sink.submitted.lock().unwrap().len(), 2);

    // --- Coda del sistema: lavori di altri programmi.
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let base = format!("http://{addr}/api/v1/devices/{}/print-queue", urlencode(&dnp));
    let v: serde_json::Value = http.get(format!("{base}?client=LAB-2")).send().await.unwrap().json().await.unwrap();
    assert_eq!(v["blocked"], true, "{v}");
    assert!(v["reason"].as_str().unwrap().contains("Fattura.pdf"), "{v}");
    let jobs = v["jobs"].as_array().unwrap();
    assert_eq!(jobs[0]["id"], 7);
    assert_eq!(jobs[0]["can_delete"], true, "bloccato: lo toglie chiunque");
    assert_eq!(jobs[1]["can_delete"], false, "in attesa e di un altro: no");
    // Il lavoro di un altro che non è bloccato non si tocca...
    let r = http.delete(format!("{base}/8?client=LAB-2")).send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::FORBIDDEN);
    // ...quello fermo sì.
    let r = http.delete(format!("{base}/7?client=LAB-2")).send().await.unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    assert_eq!(v["blocked"], false, "{v}");
    assert!(spooler.actions.lock().unwrap().contains(&(7, JobAction::Delete)));
    // Coda non bloccata: «Sblocca» da una postazione non serve.
    let r = http.post(format!("{base}/unblock?client=LAB-2")).send().await.unwrap();
    assert_eq!(r.status(), reqwest::StatusCode::CONFLICT);

    // Un lavoro rimasto «in eliminazione» e uno in errore: «Sblocca» toglie il
    // primo (spooler riavviato) e rimanda in stampa il secondo.
    spooler.jobs.lock().unwrap().extend([
        SysJob { id: 9, document: "Vecchio.pdf".into(), owner: "utente1".into(), status: job_status::DELETING, position: 1, submitted: Some(now - 3600), ..Default::default() },
        SysJob { id: 10, document: "Nuovo.pdf".into(), owner: "utente3".into(), status: job_status::ERROR | job_status::OFFLINE, position: 3, submitted: Some(now - 30), ..Default::default() },
    ]);
    // La prima lettura memorizza da quando sono fermi; «in eliminazione»
    // diventa un blocco dopo un po': si va indietro nel tempo.
    let _ = http.get(format!("{base}?client=LAB-2")).send().await.unwrap();
    let r = http.post(format!("{base}/unblock")).send().await.unwrap();
    assert!(r.status().is_success());
    let v: serde_json::Value = r.json().await.unwrap();
    assert!(v["done"].as_array().unwrap().len() >= 2, "{v}");
    assert_eq!(*spooler.purged.lock().unwrap(), vec![9]);
    assert!(spooler.actions.lock().unwrap().contains(&(10, JobAction::Restart)));
    assert_eq!(v["queue"]["blocked"], false, "{v}");
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Scanner finto con due foto sul vetro (rettangoli scuri su fondo chiaro).
struct TwoPhotos(std::sync::atomic::AtomicUsize);
impl lanusb_core::autoshare::scan::ScanBackend for TwoPhotos {
    fn name(&self) -> &'static str {
        "due foto"
    }
    fn capabilities(&self, _: &lanusb_core::autoshare::scan::ScanTarget) -> lanusb_core::backend::Result<lanusb_core::autoshare::scan::ScanCaps> {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(lanusb_core::autoshare::scan::ScanCaps { known: true, resolutions: vec![100, 1200, 4800], deep: true, ..Default::default() })
    }
    fn scan(&self, _: &lanusb_core::autoshare::scan::ScanTarget, s: &ScanSettings, out: &std::path::Path) -> lanusb_core::backend::Result<()> {
        assert_eq!(out.extension().unwrap(), "png", "per separare le foto serve un PNG");
        assert!(!s.split && s.bit_depth == 8);
        let (w, h) = (827u32, 1169u32);
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| if (100..500).contains(&y) && ((50..350).contains(&x) || (400..700).contains(&x)) { 70 } else { 245 })).collect();
        let mut e = png::Encoder::new(std::fs::File::create(out)?, w, h);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().unwrap().write_image_data(&px).unwrap();
        Ok(())
    }
}

/// Più foto sul vetro: un lavoro, un file per foto e lo ZIP con tutte. Le
/// capacità dello scanner si chiedono una volta sola.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn several_photos_come_back_as_separate_files() {
    use lanusb_core::autoshare::scan::{ColorMode, ScanFormat};
    let dir = tempfile::tempdir().unwrap();
    let scanner = Arc::new(TwoPhotos(Default::default()));
    let srv = Server::new(ServerConfig {
        name: "PC-Foto".into(),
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
        scanner: scanner.clone(),
        print_sink: Arc::new(MockSink::default()),
    })
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(server::serve(srv, listener, std::future::pending::<()>()));
    let api = ApiClient::new(&addr.to_string()).unwrap();
    let mut devs = vec![];
    for _ in 0..50 {
        devs = api.devices().await.unwrap_or_default();
        if !devs.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let v700 = client::find_device(&devs, "V700").unwrap().key.0.clone();
    let mut s = api.settings(&v700).await.unwrap();
    s.mode = Mode::AutoShare;
    s.escl = true;
    api.put_settings(&v700, &s).await.unwrap();

    assert_eq!(api.scan_caps(&v700, "LAB-1").await.unwrap().resolutions, [100, 1200, 4800]);
    // Le stesse capacità vanno in rete (eSCL), senza richiederle.
    let xml = reqwest::get(format!("http://{addr}/eSCL/{}/ScannerCapabilities", lanusb::escl::escl_id(&v700))).await.unwrap().text().await.unwrap();
    assert!(xml.contains("<scan:XResolution>4800</scan:XResolution>"), "{xml}");
    assert_eq!(scanner.0.load(std::sync::atomic::Ordering::SeqCst), 1);

    let set = ScanSettings { split: true, dpi: 100, color: ColorMode::Gray, format: ScanFormat::Jpeg, ..Default::default() };
    let job = client::run_scan_job(&api, &v700, "LAB-1", &set, |_| Box::pin(async { true }), |_| {}).await.unwrap();
    assert_eq!(job.files.len(), 2, "{job:?}");
    assert!(job.result_name.as_deref().unwrap().ends_with(".zip"));
    for n in [1, 2] {
        let (b, name) = api.job_photo(job.id, "LAB-1", n).await.unwrap();
        let (w, h, c) = lanusb_core::autoshare::pdf::jpeg_info(&b).unwrap();
        assert!(name.ends_with(&format!("-{n}.jpg")), "{name}");
        assert!((295..=302).contains(&w) && (395..=402).contains(&h) && c == 1, "{w}x{h}");
    }
    assert!(api.job_photo(job.id, "LAB-1", 3).await.is_err());
    assert!(api.job_photo(job.id, "LAB-2", 1).await.is_err(), "le foto sono di chi le ha scansionate");
    let (zip, _) = api.job_result(job.id, "LAB-1").await.unwrap();
    assert!(zip.starts_with(b"PK"));
    // La scansione intera non resta sul disco.
    assert_eq!(std::fs::read_dir(dir.path().join("jobs")).unwrap().count(), 2);
}
