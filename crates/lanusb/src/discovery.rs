//! **Ricerca dei principali in rete** (UDP, porta 7341).
//!
//! La postazione manda in broadcast `LANUSB-DISCOVER 1 <sfida>` su ogni
//! scheda di rete; ogni principale risponde con identificativo, nome,
//! chiave pubblica e porta, firmando la sfida. Così una risposta non si può
//! falsificare né riutilizzare: un PC che finge di essere un principale
//! conosciuto non ha la sua chiave privata.

use crate::server::Server;
use lanusb_core::identity;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

pub use lanusb_core::{DISCOVERY_PORT, DISCOVERY_REPLY_PORT};
const PREFIX: &str = "LANUSB-DISCOVER 1 ";

/// Messaggi dello scambio tra postazione e principale.
pub mod proto {
    use lanusb_core::identity::ClientStatus;
    use serde::{Deserialize, Serialize};

    /// Il principale si presenta: firma la sfida della postazione e ne
    /// propone una sua per l'accesso.
    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct Hello {
        pub id: String,
        pub name: String,
        pub public_key: String,
        pub version: String,
        pub challenge: String,
        pub signature: String,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct PairRequest {
        pub client_id: String,
        pub public_key: String,
        pub name: String,
        pub signature: String,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct PairResponse {
        pub status: ClientStatus,
        pub code: String,
        /// Nome registrato sul principale.
        pub name: String,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct AuthRequest {
        pub client_id: String,
        pub challenge: String,
        pub signature: String,
    }

    #[derive(Debug, Clone, Serialize, Deserialize)]
    pub struct AuthResponse {
        pub token: String,
        pub expires_in_secs: u64,
        pub name: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    pub struct DiscoveryReply {
        pub id: String,
        pub name: String,
        pub public_key: String,
        /// Porta HTTP del principale.
        pub port: u16,
        pub version: String,
        pub signature: String,
    }
}

use proto::DiscoveryReply;

/// Principale trovato in rete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub reply: DiscoveryReply,
    /// Indirizzo HTTP ("192.168.1.20:7340").
    pub addr: SocketAddr,
}

impl Found {
    pub fn address(&self) -> String {
        self.addr.to_string()
    }
}

/// Lato principale: risponde alle ricerche.
pub async fn responder(server: Arc<Server>, port: u16, http_port: u16) -> std::io::Result<tokio::task::JoinHandle<()>> {
    let sock = tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)).await?;
    tracing::info!("ricerca in rete attiva sulla porta UDP {port} · ID {}", server.identity().id());
    Ok(tokio::spawn(async move {
        let mut buf = [0u8; 256];
        loop {
            let Ok((n, from)) = sock.recv_from(&mut buf).await else { continue };
            if crate::portal::hotspot::stranger(from.ip()) {
                continue;
            }
            let Some(nonce) = std::str::from_utf8(&buf[..n]).ok().and_then(|t| t.strip_prefix(PREFIX)) else { continue };
            let nonce = nonce.trim();
            if nonce.is_empty() || nonce.len() > 64 {
                continue;
            }
            let reply = server.discovery_reply(nonce, http_port);
            if let Ok(b) = serde_json::to_vec(&reply) {
                let _ = sock.send_to(&b, from).await;
            }
        }
    }))
}

/// Indirizzi IPv4 di questo PC da dare ai client (rete locale prima, poi
/// VPN e gli altri), senza loopback e indirizzi automatici 169.254.
pub fn local_addresses() -> Vec<Ipv4Addr> {
    let mut v: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .map(|ifs| ifs.into_iter().filter_map(|i| if let if_addrs::IfAddr::V4(a) = i.addr { Some(a.ip) } else { None }).collect())
        .unwrap_or_default();
    v.retain(|ip| !ip.is_loopback() && !ip.is_link_local() && !ip.is_unspecified());
    v.sort_by_key(|ip| (!ip.is_private(), u32::from(*ip)));
    v.dedup();
    v
}

/// «192.168.1.20:7340, 100.64.0.3:7340» per i messaggi.
pub fn local_addresses_text(port: u16) -> String {
    let v = local_addresses();
    if v.is_empty() {
        return lanusb_core::tr!("nessuna rete collegata", "no network connected").to_string();
    }
    v.iter().map(|ip| format!("{ip}:{port}")).collect::<Vec<_>>().join(", ")
}

/// Indirizzi a cui mandare la ricerca: broadcast generale, broadcast di
/// ogni scheda di rete (alcuni router non inoltrano il primo) e questo PC.
fn targets(port: u16) -> Vec<SocketAddr> {
    let mut v = vec![SocketAddr::new(IpAddr::V4(Ipv4Addr::BROADCAST), port), SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port)];
    if let Ok(ifs) = if_addrs::get_if_addrs() {
        for i in ifs {
            if let if_addrs::IfAddr::V4(a) = i.addr {
                if let Some(b) = a.broadcast {
                    let t = SocketAddr::new(IpAddr::V4(b), port);
                    if !v.contains(&t) {
                        v.push(t);
                    }
                }
            }
        }
    }
    v
}

/// Cerca i principali per `wait` (di solito 1,5 s).
pub async fn search(wait: Duration) -> Vec<Found> {
    search_on(DISCOVERY_PORT, wait).await
}

pub async fn search_on(port: u16, wait: Duration) -> Vec<Found> {
    let sock = match tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, DISCOVERY_REPLY_PORT)).await {
        Ok(s) => s,
        // Un'altra ricerca in corso su questo PC: porta qualsiasi.
        Err(_) => match tokio::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).await {
            Ok(s) => s,
            Err(_) => return vec![],
        },
    };
    let _ = sock.set_broadcast(true);
    let nonce = identity::random_nonce();
    let msg = format!("{PREFIX}{nonce}");
    let targets = targets(port);
    // Due giri: un pacchetto UDP può perdersi.
    for round in 0..2 {
        for t in &targets {
            let _ = sock.send_to(msg.as_bytes(), t).await;
        }
        if round == 0 {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }
    let mut found: Vec<Found> = Vec::new();
    let deadline = tokio::time::Instant::now() + wait;
    let mut buf = [0u8; 2048];
    while let Ok(Ok((n, from))) = tokio::time::timeout_at(deadline, sock.recv_from(&mut buf)).await {
        let Ok(reply) = serde_json::from_slice::<DiscoveryReply>(&buf[..n]) else { continue };
        if !valid_reply(&reply, &nonce) {
            continue;
        }
        let addr = SocketAddr::new(from.ip(), reply.port);
        match found.iter_mut().find(|f| f.reply.id == reply.id) {
            // Lo stesso PC risponde su più schede (o anche da 127.0.0.1):
            // si preferisce l'indirizzo di rete vero.
            Some(f) => {
                if f.addr.ip().is_loopback() && !addr.ip().is_loopback() {
                    f.addr = addr;
                }
            }
            None => found.push(Found { reply, addr }),
        }
    }
    // Nessuna risposta: router, switch o Wi-Fi che non lasciano passare il
    // broadcast. Si chiede direttamente ai PC della propria rete.
    if found.is_empty() && port == DISCOVERY_PORT {
        found = scan_subnet(lanusb_core::CONTROL_PORT).await;
    }
    found.sort_by_key(|f| f.reply.name.to_lowercase());
    found
}

/// Indirizzi della rete locale di ogni scheda (al più 1022 per scheda; per
/// reti più grandi le 254 vicine).
fn subnet_hosts() -> Vec<Ipv4Addr> {
    let mut v = Vec::new();
    let Ok(ifs) = if_addrs::get_if_addrs() else { return v };
    for i in ifs {
        let if_addrs::IfAddr::V4(a) = i.addr else { continue };
        let ip = a.ip;
        // Solo reti private (niente VPN aziendali enormi o indirizzi pubblici).
        if ip.is_loopback() || ip.is_link_local() || !ip.is_private() {
            continue;
        }
        let mut prefix = u32::from(a.netmask).leading_ones();
        if !(8..=30).contains(&prefix) {
            continue;
        }
        if prefix < 22 {
            prefix = 24;
        }
        let mask = u32::MAX << (32 - prefix);
        let net = u32::from(ip) & mask;
        for h in 1..(!mask) {
            let cand = Ipv4Addr::from(net | h);
            if cand != ip && !v.contains(&cand) {
                v.push(cand);
            }
        }
    }
    v
}

/// Ricerca diretta: chi risponde sulla porta di LanUSB e firma la sfida
/// come principale.
async fn scan_subnet(http_port: u16) -> Vec<Found> {
    use futures_util::StreamExt;
    let hosts = subnet_hosts();
    if hosts.is_empty() {
        return vec![];
    }
    tracing::debug!("ricerca diretta su {} indirizzi", hosts.len());
    let open: Vec<Ipv4Addr> = futures_util::stream::iter(hosts)
        .map(|ip| async move {
            let addr = SocketAddr::new(IpAddr::V4(ip), http_port);
            matches!(tokio::time::timeout(Duration::from_millis(400), tokio::net::TcpStream::connect(addr)).await, Ok(Ok(_))).then_some(ip)
        })
        .buffer_unordered(128)
        .filter_map(|x| async move { x })
        .collect()
        .await;
    let mut found: Vec<Found> = Vec::new();
    for ip in open {
        let addr = SocketAddr::new(IpAddr::V4(ip), http_port);
        let Ok(api) = crate::client::ApiClient::new(&addr.to_string()) else { continue };
        // La firma della sfida è verificata da `hello`.
        let Ok(h) = api.hello(None).await else { continue };
        if found.iter().any(|f| f.reply.id == h.id) {
            continue;
        }
        found.push(Found { reply: DiscoveryReply { id: h.id, name: h.name, public_key: h.public_key, port: http_port, version: h.version, signature: h.signature }, addr });
    }
    found
}

fn valid_reply(r: &DiscoveryReply, nonce: &str) -> bool {
    let Some(pk) = identity::public_from_hex(&r.public_key) else { return false };
    identity::id_from_public(&pk) == r.id && identity::verify(&pk, &identity::discover_message(&r.id, nonce, &r.name, r.port), &r.signature)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanusb_core::identity::Identity;

    #[test]
    fn reply_signature() {
        let i = Identity::generate();
        let mut r = DiscoveryReply {
            id: i.id(),
            name: "PC-STAMPA".into(),
            public_key: i.public_hex(),
            port: 7340,
            version: "0.1.0".into(),
            signature: i.sign(&identity::discover_message(&i.id(), "abc", "PC-STAMPA", 7340)),
        };
        assert!(valid_reply(&r, "abc"));
        assert!(!valid_reply(&r, "abd"), "risposta riutilizzata");
        r.port = 7350;
        assert!(!valid_reply(&r, "abc"), "porta cambiata");
        let other = Identity::generate();
        r.port = 7340;
        r.id = other.id();
        assert!(!valid_reply(&r, "abc"), "ID non della chiave");
    }
}
