//! Ricerca in rete, abbinamento con approvazione, riconnessione dopo un
//! cambio di indirizzo, PC impostore, rifiuto.

use lanusb::client::ApiClient;
use lanusb::net::Connector;
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::backend::mock::MockBackend;
use lanusb_core::identity::{ClientStatus, KnownServers};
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

async fn start(name: &str, discovery_port: Option<u16>) -> (Arc<Server>, String, tokio::sync::oneshot::Sender<()>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let srv = Server::new(ServerConfig {
        name: name.into(),
        data_dir: dir.path().to_path_buf(),
        backend: Arc::new(MockBackend::sample_lab()),
        spooler: Arc::new(NoSpooler),
        share_keeps_local_access: true,
        tick: Duration::from_millis(50),
        refresh: Duration::from_millis(100),
        gather_facts: false,
        updates: false,
        launch_via_agent: false,
        // Come una postazione vera: anche da 127.0.0.1 bisogna presentarsi.
        trust_loopback: false,
        discovery_port,
        scanner: Arc::new(lanusb_core::autoshare::scan::MockScanner::default()),
        print_sink: Arc::new(lanusb_core::autoshare::print::MockSink::default()),
    })
    .unwrap();
    // Come il servizio vero: in ascolto su tutte le schede di rete.
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let addr = format!("127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(server::serve(srv.clone(), listener, async move {
        let _ = rx.await;
    }));
    tokio::time::sleep(Duration::from_millis(200)).await;
    (srv, addr, tx, dir)
}

fn port_of(a: &str) -> u16 {
    a.rsplit(':').next().unwrap().parse().unwrap()
}

fn free_udp_port() -> u16 {
    std::net::UdpSocket::bind("0.0.0.0:0").unwrap().local_addr().unwrap().port()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discover_pair_approve_reconnect_reject() {
    let port = free_udp_port();
    let (srv, addr, _stop, _sdir) = start("PC-Stampa", Some(port)).await;
    let cdir = tempfile::tempdir().unwrap();
    let c = Connector {
        data_dir: cdir.path().to_path_buf(),
        client_name: "LAB-1".into(),
        discovery_port: port,
        search_wait: Duration::from_millis(800),
        local_server: false,
        configured: vec![],
    };
    let server_id = srv.identity().id();

    // Ricerca: il principale risponde con il suo identificativo.
    let found = c.search().await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].reply.id, server_id);
    assert_eq!(found[0].reply.name, "PC-Stampa");
    // Risponde dalla scheda di rete (o da 127.0.0.1 se non ce n'è un'altra).
    assert_eq!(found[0].addr.port(), port_of(&addr));
    // Da qui si usa l'indirizzo trovato, come farebbe una postazione.
    let addr = found[0].address();

    // Senza abbinamento non si entra.
    assert!(ApiClient::new(&addr).unwrap().devices().await.is_err());
    let e = c.connect(Some(&addr)).await.unwrap_err().to_string();
    assert!(e.contains("non è ancora abbinato"), "{e}");
    let e = c.connect(None).await.unwrap_err().to_string();
    assert!(e.contains("PC-Stampa"), "elenca i principali trovati: {e}");

    // Richiesta di abbinamento: in attesa, stesso codice sui due lati.
    let (hello, r) = c.request_pairing(&addr).await.unwrap();
    assert_eq!(hello.id, server_id);
    assert_eq!(r.status, ClientStatus::Pending);
    let rec = srv.clients().into_iter().find(|x| x.name == "LAB-1").unwrap();
    assert_eq!(rec.code, r.code);
    let e = format!("{:#}", c.connect(Some(&addr)).await.unwrap_err());
    assert!(e.contains("non è ancora abbinato"), "{e}");

    // `pair` aspetta l'approvazione fatta sul principale.
    let srv2 = srv.clone();
    let approver = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        srv2.approve_client("LAB-1").unwrap();
    });
    let h = c.pair(None, Duration::from_secs(20), |_, _| {}).await.unwrap();
    approver.await.unwrap();
    assert_eq!(h.id, server_id);

    // Abbinata: si collega senza indicare nulla.
    let api = c.connect(None).await.unwrap();
    assert!(!api.devices().await.unwrap().is_empty());
    // Il nome usato è quello registrato sul principale, non quello dichiarato.
    let offers_as_other = api.apps("ALTRO").await.unwrap();
    let _ = offers_as_other;

    // Il DHCP cambia indirizzo: quello ricordato non risponde più, la
    // postazione ritrova il principale per identificativo.
    let mut known = KnownServers::load(cdir.path());
    known.servers[0].last_addr = "127.0.0.1:1".into();
    known.save().unwrap();
    let api = c.connect(Some(&server_id)).await.unwrap();
    assert!(!api.devices().await.unwrap().is_empty());
    let now = KnownServers::load(cdir.path()).servers[0].last_addr.clone();
    assert_eq!(port_of(&now), port_of(&addr), "indirizzo aggiornato: {now}");

    // All'indirizzo ricordato risponde un altro PC (impostore): non si usa,
    // e il principale vero viene ritrovato in rete.
    let (_fake, fake_addr, _fstop, _fdir) = start("PC-Stampa", None).await;
    let mut known = KnownServers::load(cdir.path());
    known.servers[0].last_addr = fake_addr.clone();
    known.save().unwrap();
    let api = c.connect(Some("PC-Stampa")).await.unwrap();
    assert!(api.devices().await.is_ok());
    assert_eq!(port_of(&KnownServers::load(cdir.path()).servers[0].last_addr), port_of(&addr));
    // Con lo stesso nome ma un'altra chiave è un altro PC: ha un altro
    // identificativo e va abbinato (e approvato) a parte.
    let (h, r) = c.request_pairing(&fake_addr).await.unwrap();
    assert_ne!(h.id, server_id);
    assert_eq!(r.status, ClientStatus::Pending);

    // Rifiutata: l'accesso in corso finisce subito e non si rientra.
    assert!(srv.reject_client("LAB-1"));
    assert!(api.devices().await.is_err());
    let e = format!("{:#}", c.connect(None).await.unwrap_err());
    assert!(e.contains("rifiutata"), "{e}");
}
