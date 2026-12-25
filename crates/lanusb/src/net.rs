//! Collegamento della postazione ai principali: scelta del principale,
//! ricerca in rete, abbinamento e riconnessione.
//!
//! * Il principale si riconosce dal suo **identificativo** (chiave), non
//!   dall'indirizzo: se il DHCP gli cambia indirizzo la postazione prova
//!   prima l'ultimo noto e, se non risponde lui, lo ritrova in rete.
//! * Un principale mai visto non si usa finché non è **abbinato**: la
//!   postazione chiede l'abbinamento, il principale approva o rifiuta.
//! * Senza indicazioni si usa il principale usato per ultimo; se non ce
//!   n'è uno, l'unico abbinato; se è un principale anche questo PC, lui.

use crate::client::{ApiClient, Unreachable};
use crate::discovery::{self, proto::*, Found};
use anyhow::{bail, Context};
use lanusb_core::identity::{ClientStatus, Identity, KnownServer, KnownServers};
use std::path::PathBuf;
use std::time::Duration;

pub struct Connector {
    pub data_dir: PathBuf,
    pub client_name: String,
    pub discovery_port: u16,
    pub search_wait: Duration,
    /// Questo PC è anche un principale (si usa lui se non si indica altro).
    pub local_server: bool,
    /// Principali scelti all'installazione.
    pub configured: Vec<String>,
}

impl Connector {
    /// Impostazioni dell'installazione di questo PC.
    pub fn system() -> Self {
        let cfg = crate::config::InstallConfig::load();
        Self {
            data_dir: crate::config::data_dir(),
            client_name: crate::client::default_client_name(),
            discovery_port: discovery::DISCOVERY_PORT,
            search_wait: Duration::from_millis(1500),
            local_server: cfg.role.as_ref().is_some_and(|r| r.server()),
            configured: cfg.servers,
        }
    }

    pub fn known(&self) -> KnownServers {
        KnownServers::load(&self.data_dir)
    }

    fn identity(&self) -> anyhow::Result<Identity> {
        Identity::load_or_create(&self.data_dir).with_context(|| {
            lanusb_core::tr!(format!("identità di questo PC non disponibile in {} (LanUSB è installato? Il servizio la crea al primo avvio)", self.data_dir.display()), format!("identity of this PC not available in {} (is LanUSB installed? The service creates it at first start)", self.data_dir.display()))
        })
    }

    pub async fn search(&self) -> Vec<Found> {
        discovery::search_on(self.discovery_port, self.search_wait).await
    }

    /// Collega al principale indicato (identificativo, nome o indirizzo) o
    /// a quello predefinito.
    pub async fn connect(&self, hint: Option<&str>) -> anyhow::Result<ApiClient> {
        let known = self.known();
        let target: KnownServer = match hint.map(str::trim).filter(|h| !h.is_empty()) {
            Some(h) => match known.find(h) {
                Some(k) => k.clone(),
                None => return self.connect_address(h, &known).await,
            },
            None => match known.default_server() {
                Some(k) => k.clone(),
                None if self.local_server => return ApiClient::new("127.0.0.1"),
                None => match self.configured.first() {
                    Some(c) => return Box::pin(self.connect(Some(&c.clone()))).await,
                    None => return Err(self.no_default(&known).await),
                },
            },
        };
        self.connect_known(&target).await
    }

    /// Senza principale predefinito: spiega cosa c'è in rete.
    async fn no_default(&self, known: &KnownServers) -> anyhow::Error {
        if known.servers.len() > 1 {
            let list: Vec<String> = known.servers.iter().map(|s| format!("  {} · {} · {}", s.name, s.id, s.last_addr)).collect();
            return anyhow::anyhow!("{}", lanusb_core::tr!(format!("questo client è abbinato a più server: indicane uno con --server\n{}", list.join("\n")), format!("this client is paired with several servers: pick one with --server\n{}", list.join("\n"))));
        }
        let found = self.search().await;
        match found.len() {
            0 => anyhow::anyhow!("{}", lanusb_core::tr!("nessun server LanUSB trovato in rete: è acceso, con LanUSB avviato, nella stessa rete?", "no LanUSB server found on the network: is it on, with LanUSB running, on the same network?")),
            _ => {
                let list: Vec<String> = found.iter().map(|f| format!("  {} · {} · {}", f.reply.name, f.reply.id, f.address())).collect();
                anyhow::anyhow!("{}", lanusb_core::tr!(format!("questo client non è ancora abbinato a un server. Trovati in rete:\n{}\nAbbinalo con: lanusb pair <nome>", list.join("\n")), format!("this client is not paired with a server yet. Found on the network:\n{}\nPair it with: lanusb pair <name>", list.join("\n"))))
            }
        }
    }

    async fn connect_address(&self, addr: &str, known: &KnownServers) -> anyhow::Result<ApiClient> {
        let api = ApiClient::new(addr)?;
        // Lo stesso PC: il principale si fida di chi è davanti a lui.
        if is_local(&api.host()) {
            return Ok(api);
        }
        let hello = api.hello(None).await?;
        match known.get(&hello.id) {
            Some(k) => {
                let mut k = k.clone();
                k.last_addr = api.host_port();
                self.connect_known(&k).await
            }
            None => bail!("{}", lanusb_core::tr!(format!("il PC {addr} («{}», ID {}) non è ancora abbinato a questo client.\nAbbinalo con: lanusb pair {addr}",
                hello.name,
                hello.id), format!("the PC {addr} («{}», ID {}) is not paired with this client yet.\nPair it with: lanusb pair {addr}",
                hello.name,
                hello.id))),
        }
    }

    async fn connect_known(&self, k: &KnownServer) -> anyhow::Result<ApiClient> {
        let me = self.identity()?;
        let first = match ApiClient::new(&k.last_addr) {
            Ok(api) => api.login(me.clone(), &k.id, &k.public_key).await,
            Err(e) => Err(e),
        };
        let (api, auth) = match first {
            Ok(x) => x,
            Err(e) if e.downcast_ref::<Unreachable>().is_some() => {
                // Indirizzo cambiato (DHCP) o PC spento: lo si cerca per ID.
                let found = self.search().await;
                let Some(f) = found.iter().find(|f| f.reply.id == k.id && f.reply.public_key == k.public_key) else {
                    bail!("{}", lanusb_core::tr!(format!("server «{}» ({}) non trovato in rete: è acceso? ({e})", k.name, k.id), format!("server «{}» ({}) not found on the network: is it on? ({e})", k.name, k.id)));
                };
                tracing::info!("server «{}» ritrovato a {} (prima {})", k.name, f.address(), k.last_addr);
                ApiClient::new(&f.address())?.login(me, &k.id, &k.public_key).await?
            }
            Err(e) => return Err(e.context(lanusb_core::tr!(format!("server «{}»", k.name), format!("server «{}»", k.name)))),
        };
        let _ = auth;
        self.remember(k, &api);
        Ok(api)
    }

    /// Aggiorna indirizzo e "usato per ultimo" (chi non può scrivere il
    /// file prosegue: lo aggiorna il servizio).
    fn remember(&self, k: &KnownServer, api: &ApiClient) {
        let mut known = self.known();
        let addr = api.host_port();
        let changed = known.get(&k.id).is_none_or(|old| old.last_addr != addr) || known.last_used.as_deref() != Some(&k.id);
        if !changed {
            return;
        }
        known.upsert(KnownServer { last_addr: addr, last_seen: lanusb_core::time::now_rfc3339(), ..k.clone() });
        known.last_used = Some(k.id.clone());
        if let Err(e) = known.save() {
            tracing::debug!("elenco dei server non aggiornato: {e}");
        }
    }

    /// Indirizzo del principale da abbinare: indicato, oppure l'unico
    /// trovato in rete.
    pub async fn pick_address(&self, hint: Option<&str>) -> anyhow::Result<String> {
        if let Some(h) = hint.map(str::trim).filter(|h| !h.is_empty()) {
            if let Some(k) = self.known().find(h) {
                return Ok(k.last_addr.clone());
            }
            // Nome di un principale trovato in rete?
            let looks_like_address = h.contains('.') || h.contains(':');
            if !looks_like_address || h.contains('-') {
                let found = self.search().await;
                let hn = lanusb_core::identity::normalize_id(h);
                if let Some(f) = found.iter().find(|f| f.reply.name.eq_ignore_ascii_case(h) || f.reply.id == hn) {
                    return Ok(f.address());
                }
            }
            return Ok(h.to_string());
        }
        let found = self.search().await;
        match found.as_slice() {
            [] => bail!("{}", lanusb_core::tr!("nessun server LanUSB trovato in rete: indica il suo nome o indirizzo", "no LanUSB server found on the network: give its name or address")),
            [one] => Ok(one.address()),
            many => {
                let list: Vec<String> = many.iter().map(|f| format!("  {} · {} · {}", f.reply.name, f.reply.id, f.address())).collect();
                bail!("{}", lanusb_core::tr!(format!("ci sono più server in rete, indica quale:\n{}", list.join("\n")), format!("there are several servers on the network, say which one:\n{}", list.join("\n"))))
            }
        }
    }

    /// Una richiesta di abbinamento; se approvata il principale viene
    /// ricordato. Restituisce la presentazione del principale e lo stato.
    pub async fn request_pairing(&self, addr: &str) -> anyhow::Result<(Hello, PairResponse)> {
        let api = ApiClient::new(addr)?;
        let hello = api.hello(None).await?;
        let known = self.known();
        if let Some(k) = known.get(&hello.id) {
            if k.public_key != hello.public_key {
                bail!("{}", lanusb_core::tr!(format!("il PC {addr} dice di essere «{}» ma la sua chiave è diversa da quella abbinata: possibile impostore", k.name), format!("the PC {addr} claims to be «{}» but its key differs from the paired one: possible impostor", k.name)));
            }
        }
        let me = self.identity()?;
        if me.id() == hello.id {
            bail!("{}", lanusb_core::tr!("è questo stesso PC: non serve abbinarlo", "it is this very PC: no need to pair it"));
        }
        let resp = api.pair_request(&me, &hello.id, &self.client_name).await?;
        if resp.status == ClientStatus::Approved {
            let mut known = known;
            known.upsert(KnownServer {
                id: hello.id.clone(),
                public_key: hello.public_key.clone(),
                name: hello.name.clone(),
                last_addr: api.host_port(),
                last_seen: lanusb_core::time::now_rfc3339(),
            });
            if known.last_used.is_none() {
                known.last_used = Some(hello.id.clone());
            }
            known.save().with_context(|| lanusb_core::tr!(format!("abbinamento approvato ma non salvato in {} (serve un amministratore)", self.data_dir.display()), format!("pairing approved but not saved in {} (an administrator is needed)", self.data_dir.display())))?;
        }
        Ok((hello, resp))
    }

    /// Abbina e aspetta l'approvazione (fino a `wait`). `progress` riceve
    /// presentazione e stato alla prima risposta.
    pub async fn pair(&self, hint: Option<&str>, wait: Duration, mut progress: impl FnMut(&Hello, &PairResponse)) -> anyhow::Result<Hello> {
        let addr = self.pick_address(hint).await?;
        let deadline = tokio::time::Instant::now() + wait;
        let mut shown = false;
        loop {
            let (hello, resp) = self.request_pairing(&addr).await?;
            if !shown {
                progress(&hello, &resp);
                shown = true;
            }
            match resp.status {
                ClientStatus::Approved => {
                    let mut known = self.known();
                    known.last_used = Some(hello.id.clone());
                    let _ = known.save();
                    return Ok(hello);
                }
                ClientStatus::Rejected => bail!("{}", lanusb_core::tr!(format!("il server «{}» ha rifiutato questo client", hello.name), format!("the server «{}» refused this client", hello.name))),
                ClientStatus::Pending if tokio::time::Instant::now() >= deadline => {
                    bail!("{}", lanusb_core::tr!(format!("ancora in attesa di approvazione sul server «{}»: la richiesta resta valida, riprova più tardi", hello.name), format!("still waiting for approval on the server «{}»: the request stays valid, try again later", hello.name)))
                }
                ClientStatus::Pending => tokio::time::sleep(Duration::from_secs(2)).await,
            }
        }
    }

    /// Dimentica un principale.
    pub fn forget(&self, q: &str) -> anyhow::Result<KnownServer> {
        let mut known = self.known();
        let k = known.find(q).cloned().with_context(|| lanusb_core::tr!(format!("nessun server abbinato «{q}»"), format!("no paired server «{q}»")))?;
        known.remove(&k.id);
        known.save()?;
        Ok(k)
    }

    /// Servizio della postazione: ogni minuto chiede l'abbinamento ai
    /// principali scelti all'installazione (o all'unico trovato in rete,
    /// se non ne è stato scelto nessuno) e tiene aggiornati gli indirizzi.
    pub async fn maintain_once(&self) {
        let known = self.known();
        let mut to_pair: Vec<String> = self.configured.iter().filter(|c| known.find(c).is_none() && !is_local(c)).cloned().collect();
        if self.configured.is_empty() && known.servers.is_empty() {
            let found = self.search().await;
            let me = Identity::load(&self.data_dir).ok().map(|i| i.id());
            let others: Vec<&Found> = found.iter().filter(|f| Some(&f.reply.id) != me.as_ref()).collect();
            match others.as_slice() {
                [one] => to_pair.push(one.address()),
                [] => {}
                many => tracing::info!("{} server in rete: scegliere quello giusto con «lanusb pair <nome>»", many.len()),
            }
        }
        for addr in to_pair {
            match self.request_pairing(&addr).await {
                Ok((h, r)) => tracing::info!("abbinamento con «{}» ({}): {} · codice {}", h.name, h.id, r.status.label_it(), r.code),
                Err(e) => tracing::debug!("abbinamento con {addr}: {e:#}"),
            }
        }
        for k in self.known().servers {
            if let Err(e) = self.connect_known(&k).await {
                tracing::debug!("server «{}»: {e:#}", k.name);
            }
        }
    }

    pub async fn maintain(&self, stop: impl std::future::Future<Output = ()>) {
        tokio::pin!(stop);
        loop {
            self.maintain_once().await;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = &mut stop => return,
            }
        }
    }
}

fn is_local(host: &str) -> bool {
    let h = host.trim_start_matches("http://").split(['/']).next().unwrap_or(host);
    let h = h.rsplit_once(':').map(|(a, _)| a).unwrap_or(h).trim_matches(['[', ']']);
    h.eq_ignore_ascii_case("localhost") || h.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Apre `addr` appena chi la occupa la lascia; gli altri errori tornano subito.
pub async fn bind_when_free(addr: std::net::SocketAddr) -> std::io::Result<tokio::net::TcpListener> {
    loop {
        match tokio::net::TcpListener::bind(addr).await {
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => tokio::time::sleep(std::time::Duration::from_secs(1)).await,
            r => return r,
        }
    }
}

/// Ogni pezzo parte subito. Di serie TCP trattiene la coda di ciascuna
/// immagine finché non arriva la conferma della precedente, che Windows può
/// ritardare fino a 200 ms: si vedeva in Guarda live, nei programmi remoti e
/// nell'audio.
pub fn quick(l: tokio::net::TcpListener) -> Quick {
    use axum::serve::ListenerExt;
    fn now(s: &mut tokio::net::TcpStream) {
        let _ = s.set_nodelay(true);
    }
    l.tap_io(now as fn(&mut tokio::net::TcpStream))
}

pub type Quick = axum::serve::TapIo<tokio::net::TcpListener, fn(&mut tokio::net::TcpStream)>;

#[cfg(test)]
mod tests {
    #[test]
    fn local_hosts() {
        assert!(super::is_local("127.0.0.1"));
        assert!(super::is_local("127.0.0.1:7340"));
        assert!(super::is_local("localhost"));
        assert!(super::is_local("[::1]:7340"));
        assert!(!super::is_local("192.168.1.20:7340"));
        assert!(!super::is_local("pc-stampa"));
    }
}
