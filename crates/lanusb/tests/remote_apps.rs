//! App remote: il principale offre i programmi, la postazione crea e
//! aggiorna le icone da sola (prova su 127.0.0.1 con dispositivi finti).

use lanusb::client::ApiClient;
use lanusb::server::{self, Server, ServerConfig};
use lanusb::shortcuts_sync;
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use lanusb_core::model::Mode;
use lanusb_core::shortcuts::{Places, Platform};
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn icons_follow_the_main_pc() {
    let dir = tempfile::tempdir().unwrap();
    let srv = Server::new(ServerConfig {
        name: "PC-Lab".into(),
        data_dir: dir.path().join("server"),
        backend: Arc::new(lanusb_core::backend::mock::MockBackend::sample_lab()),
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
    let addr = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv, listener, async move {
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

    // Sul principale: due programmi per il V700, SilverFast solo per Banco-2.
    let mut s = api.settings(&scanner.key.0).await.unwrap();
    s.mode = Mode::AutoShare;
    s.remote_apps = vec![
        RemoteAppConfig { name: "Epson Scan".into(), exe: r"C:\Epson\escndv.exe".into(), ..Default::default() },
        RemoteAppConfig { name: "SilverFast".into(), exe: "sf9.exe".into(), allowed_clients: vec!["Banco-2".into()], ..Default::default() },
    ];
    api.put_settings(&scanner.key.0, &s).await.unwrap();

    let home = dir.path().join("client");
    let places = Places {
        menu_dir: home.join("applications"),
        desktop_dir: Some(home.join("Scrivania")),
        icon_dir: home.join("icons"),
        manifest: home.join("shortcuts.json"),
    };
    std::fs::create_dir_all(home.join("Scrivania")).unwrap();
    let launcher = std::path::Path::new("/usr/bin/lanusb");

    // Di default (dalla 0.3.11) nessuna icona: si scelgono nelle Impostazioni.
    let none = lanusb::client_shortcuts::ShortcutPrefs::default();
    let r = shortcuts_sync::sync_with(&none, std::slice::from_ref(&addr), "Banco-1", &places, Platform::Linux, launcher).await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!((r.offered, r.written, r.removed), (1, 0, 0));
    assert!(!places.menu_dir.exists());

    // Menu e desktop scelti: due icone.
    let both = lanusb::client_shortcuts::ShortcutPrefs { remote_apps_menu: true, remote_apps_desktop: true, ..Default::default() };
    let r = shortcuts_sync::sync_with(&both, std::slice::from_ref(&addr), "Banco-1", &places, Platform::Linux, launcher).await;
    assert!(r.errors.is_empty(), "{:?}", r.errors);
    assert_eq!((r.offered, r.written, r.removed), (1, 2, 0));
    let menu: Vec<_> = std::fs::read_dir(&places.menu_dir).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(menu.len(), 1);
    let text = std::fs::read_to_string(&menu[0]).unwrap();
    assert!(text.contains("Name=Epson Scan · "), "{text}");
    assert!(text.contains("(PC-Lab)"));
    assert!(text.contains(&format!("--server {addr}")));
    // Icona: il principale non ce l'ha (prova), si usa quella di LanUSB.
    assert!(places.icon_dir.join("lanusb.png").exists());

    // Senza --server si usano i principali già noti; nulla da cambiare.
    let r = shortcuts_sync::sync_with(&both, &[], "Banco-1", &places, Platform::Linux, launcher).await;
    assert_eq!((r.written, r.removed), (0, 0));
    // Tolto il desktop nelle Impostazioni: resta solo il menu.
    let menu_only = lanusb::client_shortcuts::ShortcutPrefs { remote_apps_menu: true, ..Default::default() };
    let r = shortcuts_sync::sync_with(&menu_only, &[], "Banco-1", &places, Platform::Linux, launcher).await;
    assert_eq!((r.written, r.removed), (0, 1));
    assert_eq!(std::fs::read_dir(home.join("Scrivania")).unwrap().count(), 0);
    // E di nuovo anche sul desktop.
    let r = shortcuts_sync::sync_with(&both, &[], "Banco-1", &places, Platform::Linux, launcher).await;
    assert_eq!((r.written, r.removed), (1, 0));

    // Aprire dall'icona.
    let o = api.apps("Banco-1").await.unwrap();
    api.open_app(&o[0].id, "Banco-1").await.unwrap();
    assert!(api.open_app(&lanusb_core::shortcuts::offer_id(&scanner.key.0, "SilverFast"), "Banco-1").await.is_err(), "Banco-1 non è ammessa");

    // Il programma viene tolto sul principale: le icone spariscono.
    s.remote_apps.remove(0);
    api.put_settings(&scanner.key.0, &s).await.unwrap();
    let r = shortcuts_sync::sync_with(&both, &[], "Banco-1", &places, Platform::Linux, launcher).await;
    assert_eq!((r.offered, r.removed), (0, 2));
    assert_eq!(std::fs::read_dir(&places.menu_dir).unwrap().count(), 0);

    // Principale spento: le icone restano, si segnala.
    let _ = tx.send(());
    tokio::time::sleep(Duration::from_millis(200)).await;
    let r = shortcuts_sync::sync_with(&both, &[], "Banco-1", &places, Platform::Linux, launcher).await;
    assert_eq!(r.unreachable.len(), 1);
}
