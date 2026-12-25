//! HTTPS della pagina per telefoni e tablet.
//!
//! Fotocamera e microfono nel browser funzionano solo in HTTPS. Il server si
//! fa una sua autorità di certificazione (10 anni, nella cartella dei dati)
//! e con quella firma il certificato del sito, valido per il nome del PC e
//! per i suoi indirizzi in rete locale. Il telefono installa una volta il
//! certificato dell'autorità (`/m/ca.crt`) e da lì la pagina è sicura.
//! Se cambiano gli indirizzi del PC il certificato del sito si rifà da solo.

use rcgen::{BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// Durata del certificato del sito: iOS non accetta più di 825 giorni.
const LEAF_DAYS: i64 = 800;
const CA_DAYS: i64 = 3650;

pub struct Tls {
    dir: PathBuf,
    name: String,
    ca_key: KeyPair,
    ca_params: CertificateParams,
    ca_pem: String,
    ca_der: Vec<u8>,
    current: RwLock<(Vec<IpAddr>, Arc<CertifiedKey>)>,
}

impl std::fmt::Debug for Tls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tls")
    }
}

fn ca_params(name: &str) -> CertificateParams {
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, format!("LanUSB {name} CA"));
    dn.push(DnType::OrganizationName, "LanUSB");
    p.distinguished_name = dn;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign, KeyUsagePurpose::DigitalSignature];
    p.use_authority_key_identifier_extension = false;
    p
}

/// Nome del PC adatto a un certificato (lettere, cifre e trattini).
fn dns_name(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "lanusb".into()
    } else {
        s
    }
}

/// Indirizzi IPv4 di questo PC in rete locale (e Tailscale).
pub fn lan_ips() -> Vec<IpAddr> {
    let mut v: Vec<IpAddr> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.addr {
            if_addrs::IfAddr::V4(a) if !a.ip.is_loopback() && !a.ip.is_link_local() => Some(IpAddr::V4(a.ip)),
            _ => None,
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

impl Tls {
    /// Legge o crea l'autorità e fa il certificato del sito.
    pub fn load_or_create(data_dir: &Path, name: &str) -> anyhow::Result<Arc<Self>> {
        let dir = data_dir.join("portal");
        std::fs::create_dir_all(&dir)?;
        let key_path = dir.join("ca-key.pem");
        let cert_path = dir.join("ca.crt");
        let params = ca_params(name);
        let (ca_key, ca_pem, ca_der) = match (std::fs::read_to_string(&key_path), std::fs::read_to_string(&cert_path)) {
            (Ok(k), Ok(c)) if KeyPair::from_pem(&k).is_ok() && c.contains("BEGIN CERTIFICATE") => {
                let der = pem_to_der(&c).ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("certificato dell'autorità illeggibile", "the authority certificate cannot be read")))?;
                (KeyPair::from_pem(&k)?, c, der)
            }
            _ => {
                let key = KeyPair::generate()?;
                let mut p = params.clone();
                let now = time::OffsetDateTime::now_utc();
                p.not_before = now - time::Duration::days(1);
                p.not_after = now + time::Duration::days(CA_DAYS);
                let cert = p.self_signed(&key)?;
                lanusb_core::fsutil::write_atomic(&key_path, key.serialize_pem().as_bytes())?;
                restrict(&key_path);
                lanusb_core::fsutil::write_atomic(&cert_path, cert.pem().as_bytes())?;
                (key, cert.pem(), cert.der().to_vec())
            }
        };
        let ips = lan_ips();
        let leaf = make_leaf(&dir, name, &ips, &params, &ca_key, &ca_der)?;
        Ok(Arc::new(Self { dir, name: name.to_string(), ca_key, ca_params: params, ca_pem, ca_der, current: RwLock::new((ips, leaf)) }))
    }

    /// Certificato dell'autorità da installare sul telefono (PEM).
    pub fn ca_pem(&self) -> &str {
        &self.ca_pem
    }

    /// Impronta SHA-256 dell'autorità, da confrontare sul telefono.
    pub fn ca_fingerprint(&self) -> String {
        let d = ring::digest::digest(&ring::digest::SHA256, &self.ca_der);
        d.as_ref().iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().chunks(2).map(|c| c.concat()).collect::<Vec<_>>().join(" ")
    }

    /// Se gli indirizzi del PC sono cambiati rifà il certificato del sito.
    pub fn refresh(&self) {
        let ips = lan_ips();
        if self.current.read().map(|c| c.0 == ips).unwrap_or(true) {
            return;
        }
        match make_leaf(&self.dir, &self.name, &ips, &self.ca_params, &self.ca_key, &self.ca_der) {
            Ok(leaf) => {
                tracing::info!("pagina telefoni: certificato rifatto per i nuovi indirizzi {ips:?}");
                if let Ok(mut c) = self.current.write() {
                    *c = (ips, leaf);
                }
            }
            Err(e) => tracing::warn!("pagina telefoni: certificato non rifatto: {e}"),
        }
    }

    fn server_config(self: &Arc<Self>) -> anyhow::Result<Arc<rustls::ServerConfig>> {
        // ring basta per la rete locale (niente aws-lc da compilare).
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut cfg = rustls::ServerConfig::builder_with_provider(provider).with_safe_default_protocol_versions()?.with_no_client_auth().with_cert_resolver(Arc::new(Resolver(self.clone())));
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }
}

fn restrict(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn pem_to_der(text: &str) -> Option<Vec<u8>> {
    pem::parse(text).ok().map(|p| p.into_contents())
}

fn make_leaf(dir: &Path, name: &str, ips: &[IpAddr], ca_params: &CertificateParams, ca_key: &KeyPair, ca_der: &[u8]) -> anyhow::Result<Arc<CertifiedKey>> {
    let host = dns_name(name);
    let mut p = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, format!("{host}.local"));
    p.distinguished_name = dn;
    p.subject_alt_names = vec![SanType::DnsName(host.clone().try_into()?), SanType::DnsName(format!("{host}.local").try_into()?), SanType::DnsName("localhost".to_string().try_into()?)];
    p.subject_alt_names.extend(ips.iter().map(|ip| SanType::IpAddress(*ip)));
    p.subject_alt_names.push(SanType::IpAddress(IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)));
    p.is_ca = IsCa::ExplicitNoCa;
    p.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment];
    p.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    p.use_authority_key_identifier_extension = true;
    let now = time::OffsetDateTime::now_utc();
    p.not_before = now - time::Duration::days(1);
    p.not_after = now + time::Duration::days(LEAF_DAYS);
    let key = KeyPair::generate()?;
    // L'autorità si ricostruisce dagli stessi parametri e dalla stessa chiave.
    let issuer = ca_params.clone().self_signed(ca_key)?;
    let cert = p.signed_by(&key, &issuer, ca_key)?;
    let _ = std::fs::write(dir.join("site.crt"), cert.pem());
    let chain = vec![CertificateDer::from(cert.der().to_vec()), CertificateDer::from(ca_der.to_vec())];
    let pk = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    let signer = rustls::crypto::ring::sign::any_supported_type(&pk)?;
    Ok(Arc::new(CertifiedKey::new(chain, signer)))
}

#[derive(Debug)]
struct Resolver(Arc<Tls>);

impl ResolvesServerCert for Resolver {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.0.current.read().ok().map(|c| c.1.clone())
    }
}

/// Ascolto TLS per axum: accetta e fa la stretta di mano in un compito a
/// parte (un telefono lento non blocca gli altri).
pub struct TlsListener {
    rx: tokio::sync::mpsc::Receiver<(tokio_rustls::server::TlsStream<tokio::net::TcpStream>, SocketAddr)>,
    local: SocketAddr,
}

impl TlsListener {
    pub fn new(tcp: tokio::net::TcpListener, tls: Arc<Tls>) -> anyhow::Result<Self> {
        let local = tcp.local_addr()?;
        let acceptor = tokio_rustls::TlsAcceptor::from(tls.server_config()?);
        let (tx, rx) = tokio::sync::mpsc::channel(64);
        tokio::spawn(async move {
            loop {
                let (sock, peer) = match tcp.accept().await {
                    Ok(x) => x,
                    Err(e) => {
                        tracing::debug!("pagina telefoni: accept: {e}");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                if tx.is_closed() {
                    return;
                }
                let (acceptor, tx) = (acceptor.clone(), tx.clone());
                tokio::spawn(async move {
                    let _ = sock.set_nodelay(true);
                    match tokio::time::timeout(Duration::from_secs(15), acceptor.accept(sock)).await {
                        Ok(Ok(s)) => {
                            let _ = tx.send((s, peer)).await;
                        }
                        Ok(Err(e)) => tracing::debug!("pagina telefoni: TLS da {peer}: {e}"),
                        Err(_) => {}
                    }
                });
            }
        });
        // Ogni minuto: indirizzi cambiati → certificato nuovo.
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                let t = tls.clone();
                let _ = tokio::task::spawn_blocking(move || t.refresh()).await;
            }
        });
        Ok(Self { rx, local })
    }
}

impl axum::serve::Listener for TlsListener {
    type Io = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.rx.recv().await {
            Some(x) => x,
            // Non succede (il compito che accetta non finisce): si resta fermi.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.local)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ca_and_leaf_survive_reload() {
        let dir = tempfile::tempdir().unwrap();
        let a = Tls::load_or_create(dir.path(), "PC Ufficio").unwrap();
        let fp = a.ca_fingerprint();
        let b = Tls::load_or_create(dir.path(), "PC Ufficio").unwrap();
        assert_eq!(fp, b.ca_fingerprint(), "l'autorità resta la stessa");
        assert!(b.ca_pem().contains("BEGIN CERTIFICATE"));
        assert_eq!(dns_name("PC Ufficio"), "pc-ufficio");
        let site = std::fs::read_to_string(dir.path().join("portal/site.crt")).unwrap();
        assert!(site.contains("BEGIN CERTIFICATE"));
    }
}
