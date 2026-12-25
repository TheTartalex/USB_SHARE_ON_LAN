//! **Identità dei PC** e **approvazione delle postazioni**.
//!
//! Ogni installazione genera una volta sola una coppia di chiavi Ed25519.
//! L'identificativo del PC deriva dalla chiave pubblica: non dipende
//! dall'indirizzo IP né dal nome, quindi non cambia se il DHCP assegna un
//! indirizzo diverso. Se il PC viene reinstallato da zero cambia (è un PC
//! "nuovo" e va riapprovato).
//!
//! * `ABCD-EFGH-JKMN-PQRS`: 16 caratteri base32 (alfabeto di Crockford, senza
//!   I L O U) = primi 80 bit dello SHA-256 della chiave pubblica.
//! * Codice di abbinamento: 6 cifre calcolate da entrambe le chiavi, mostrate
//!   sia sulla postazione sia sul principale; se coincidono l'utente sa che
//!   sta approvando proprio quel PC.
//!
//! Il principale tiene l'elenco delle postazioni (in attesa, approvate,
//! rifiutate); la postazione tiene l'elenco dei principali conosciuti, con
//! la chiave fissata al primo abbinamento e l'ultimo indirizzo visto.

use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Identificativo di un PC derivato dalla sua chiave pubblica.
pub fn id_from_public(public: &[u8; 32]) -> String {
    let h = Sha256::digest(public);
    // 80 bit = 16 caratteri da 5 bit.
    let mut bits: u128 = 0;
    for b in &h[..10] {
        bits = (bits << 8) | *b as u128;
    }
    let mut s = String::with_capacity(19);
    for i in 0..16 {
        if i > 0 && i % 4 == 0 {
            s.push('-');
        }
        let shift = 5 * (15 - i);
        s.push(CROCKFORD[((bits >> shift) & 31) as usize] as char);
    }
    s
}

/// Forma canonica di un identificativo scritto a mano (minuscole, senza
/// trattini, O→0, I/L→1).
pub fn normalize_id(s: &str) -> String {
    let raw: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        })
        .collect();
    raw.as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

/// Codice di abbinamento a 6 cifre (uguale sui due PC).
pub fn pairing_code(server_public: &[u8; 32], client_public: &[u8; 32]) -> String {
    let mut h = Sha256::new();
    h.update(b"lanusb-pair-code-v1");
    h.update(server_public);
    h.update(client_public);
    let d = h.finalize();
    let n = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) % 1_000_000;
    format!("{:03} {:03}", n / 1000, n % 1000)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

pub fn public_from_hex(s: &str) -> Option<[u8; 32]> {
    unhex(s)?.try_into().ok()
}

/// Numero casuale da usare come sfida (hex).
pub fn random_nonce() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("generatore casuale del sistema");
    hex(&b)
}

/// Verifica una firma (chiave e firma in hex).
pub fn verify(public: &[u8; 32], message: &str, signature_hex: &str) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public) else { return false };
    let Some(sig) = unhex(signature_hex).and_then(|b| <[u8; 64]>::try_from(b).ok()) else { return false };
    key.verify(message.as_bytes(), &Signature::from_bytes(&sig)).is_ok()
}

/// Messaggi firmati: il prefisso impedisce di riusare una firma per
/// un'operazione diversa.
pub fn hello_message(server_id: &str, client_nonce: &str, challenge: &str) -> String {
    format!("lanusb-hello-v1|{server_id}|{client_nonce}|{challenge}")
}

pub fn pair_message(server_id: &str, client_id: &str, name: &str) -> String {
    format!("lanusb-pair-v1|{server_id}|{client_id}|{name}")
}

pub fn auth_message(server_id: &str, client_id: &str, challenge: &str) -> String {
    format!("lanusb-auth-v1|{server_id}|{client_id}|{challenge}")
}

pub fn discover_message(server_id: &str, nonce: &str, name: &str, port: u16) -> String {
    format!("lanusb-discover-v1|{server_id}|{nonce}|{name}|{port}")
}

/// Identità di questo PC.
#[derive(Clone)]
pub struct Identity {
    key: SigningKey,
}

#[derive(Serialize, Deserialize)]
struct IdentityFile {
    /// Chiave privata (seme Ed25519, hex).
    secret: String,
    /// Copia dell'identificativo, solo per chi legge il file.
    id: String,
}

impl Identity {
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        getrandom::getrandom(&mut seed).expect("generatore casuale del sistema");
        Self { key: SigningKey::from_bytes(&seed) }
    }

    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("identity.json")
    }

    /// Legge l'identità, o la crea la prima volta.
    pub fn load_or_create(data_dir: &Path) -> std::io::Result<Self> {
        match Self::load(data_dir) {
            Ok(i) => Ok(i),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let i = Self::generate();
                std::fs::create_dir_all(data_dir)?;
                let f = IdentityFile { secret: hex(&i.key.to_bytes()), id: i.id() };
                // Scrittura atomica: due processi che partono insieme non
                // devono lasciare un file a metà.
                let tmp = data_dir.join(format!("identity.json.{}", std::process::id()));
                std::fs::write(&tmp, serde_json::to_vec_pretty(&f)?)?;
                restrict(&tmp);
                match std::fs::hard_link(&tmp, Self::path(data_dir)) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(&tmp);
                        Ok(i)
                    }
                    Err(_) => {
                        // Un altro processo l'ha appena creata: si usa quella.
                        let _ = std::fs::remove_file(&tmp);
                        Self::load(data_dir)
                    }
                }
            }
            Err(e) => Err(e),
        }
    }

    pub fn load(data_dir: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(Self::path(data_dir))?;
        let f: IdentityFile = serde_json::from_slice(&bytes).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let seed: [u8; 32] = unhex(&f.secret)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, crate::tr!("chiave non valida", "invalid key")))?;
        Ok(Self { key: SigningKey::from_bytes(&seed) })
    }

    pub fn public(&self) -> [u8; 32] {
        self.key.verifying_key().to_bytes()
    }

    pub fn public_hex(&self) -> String {
        hex(&self.public())
    }

    pub fn id(&self) -> String {
        id_from_public(&self.public())
    }

    pub fn sign(&self, message: &str) -> String {
        hex(&self.key.sign(message.as_bytes()).to_bytes())
    }
}

/// Il file dell'identità è leggibile dagli utenti del PC (la riga di
/// comando e l'agente la usano), ma non modificabile.
fn restrict(p: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o644));
    }
    #[cfg(not(unix))]
    let _ = p;
}

// ------------------------------------------------------- lato principale

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClientStatus {
    Pending,
    Approved,
    Rejected,
}

impl ClientStatus {
    pub fn label_it(self) -> &'static str {
        match self {
            Self::Pending => crate::tr!("in attesa di approvazione", "waiting for approval"),
            Self::Approved => "approvata",
            Self::Rejected => "rifiutata",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRecord {
    pub id: String,
    pub public_key: String,
    /// Nome della postazione: è quello usato nelle regole dei dispositivi
    /// (postazioni ammesse, priorità).
    pub name: String,
    pub status: ClientStatus,
    pub first_seen: String,
    pub last_seen: String,
    pub last_ip: String,
    /// Codice di abbinamento da confrontare con quello della postazione.
    pub code: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairOutcome {
    New(ClientRecord),
    Known(ClientRecord),
}

/// Elenco delle postazioni conosciute dal principale.
#[derive(Debug, Default)]
pub struct ClientRegistry {
    clients: BTreeMap<String, ClientRecord>,
    path: Option<PathBuf>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PairError {
    #[error("{}", crate::tr!("la chiave non corrisponde all'identificativo", "the key does not match the identifier"))]
    BadId,
    #[error("{}", crate::tr!("firma non valida", "invalid signature"))]
    BadSignature,
    #[error("{}", crate::tr!("nome del client mancante o troppo lungo", "client name missing or too long"))]
    BadName,
    #[error("{}", crate::tr!("troppi client in attesa: approvare o rifiutare quelli presenti", "too many clients waiting: approve or refuse the ones in the list"))]
    TooManyPending,
}

const MAX_PENDING: usize = 50;

impl ClientRegistry {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("clients.json")
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = Self::path(data_dir);
        let list: Vec<ClientRecord> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { clients: list.into_iter().map(|c| (c.id.clone(), c)).collect(), path: Some(path) }
    }

    pub fn in_memory() -> Self {
        Self::default()
    }

    fn save(&self) {
        if let Some(p) = &self.path {
            let list: Vec<&ClientRecord> = self.clients.values().collect();
            if let Ok(b) = serde_json::to_vec_pretty(&list) {
                let tmp = p.with_extension("json.tmp");
                if std::fs::write(&tmp, b).is_ok() {
                    let _ = std::fs::rename(&tmp, p);
                }
            }
        }
    }

    pub fn list(&self) -> Vec<ClientRecord> {
        self.clients.values().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<&ClientRecord> {
        self.clients.get(id)
    }

    /// Richiesta di abbinamento (ripetibile: la postazione la rimanda finché
    /// non è approvata).
    #[allow(clippy::too_many_arguments)]
    pub fn pair(
        &mut self,
        server: &Identity,
        client_id: &str,
        public_hex: &str,
        name: &str,
        signature: &str,
        ip: &str,
        now: &str,
    ) -> Result<PairOutcome, PairError> {
        let public = public_from_hex(public_hex).ok_or(PairError::BadId)?;
        if id_from_public(&public) != client_id {
            return Err(PairError::BadId);
        }
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 || name.chars().any(char::is_control) {
            return Err(PairError::BadName);
        }
        if !verify(&public, &pair_message(&server.id(), client_id, name), signature) {
            return Err(PairError::BadSignature);
        }
        if let Some(c) = self.clients.get_mut(client_id) {
            c.last_seen = now.to_string();
            c.last_ip = ip.to_string();
            // Il nome si aggiorna solo finché la postazione non è approvata:
            // dopo lo cambia solo il principale.
            if c.status == ClientStatus::Pending {
                c.name = name.to_string();
            }
            let out = c.clone();
            self.save();
            return Ok(PairOutcome::Known(out));
        }
        if self.clients.values().filter(|c| c.status == ClientStatus::Pending).count() >= MAX_PENDING {
            return Err(PairError::TooManyPending);
        }
        let rec = ClientRecord {
            id: client_id.to_string(),
            public_key: public_hex.to_string(),
            name: name.to_string(),
            status: ClientStatus::Pending,
            first_seen: now.to_string(),
            last_seen: now.to_string(),
            last_ip: ip.to_string(),
            code: pairing_code(&server.public(), &public),
        };
        self.clients.insert(client_id.to_string(), rec.clone());
        self.save();
        Ok(PairOutcome::New(rec))
    }

    /// Trova una postazione per identificativo (anche scritto a mano o
    /// abbreviato all'inizio) o per nome.
    pub fn find(&self, query: &str) -> Option<&ClientRecord> {
        let n = normalize_id(query);
        if let Some(c) = self.clients.get(&n) {
            return Some(c);
        }
        let by_prefix: Vec<_> = self.clients.values().filter(|c| n.len() >= 4 && c.id.starts_with(&n)).collect();
        if by_prefix.len() == 1 {
            return Some(by_prefix[0]);
        }
        let by_name: Vec<_> = self.clients.values().filter(|c| c.name.eq_ignore_ascii_case(query.trim())).collect();
        (by_name.len() == 1).then(|| by_name[0])
    }

    /// Approva: le altre postazioni approvate con lo stesso nome (es. lo
    /// stesso PC prima di una reinstallazione) vengono tolte, perché le
    /// regole dei dispositivi usano il nome. Restituisce quelle tolte.
    pub fn approve(&mut self, id: &str) -> Option<Vec<ClientRecord>> {
        let name = self.clients.get(id)?.name.clone();
        let replaced: Vec<String> =
            self.clients.values().filter(|c| c.id != id && c.status == ClientStatus::Approved && c.name.eq_ignore_ascii_case(&name)).map(|c| c.id.clone()).collect();
        let removed = replaced.iter().filter_map(|r| self.clients.remove(r)).collect();
        self.clients.get_mut(id)?.status = ClientStatus::Approved;
        self.save();
        Some(removed)
    }

    pub fn reject(&mut self, id: &str) -> bool {
        let Some(c) = self.clients.get_mut(id) else { return false };
        c.status = ClientStatus::Rejected;
        self.save();
        true
    }

    /// Dimentica la postazione: per tornare dovrà chiedere di nuovo.
    pub fn remove(&mut self, id: &str) -> Option<ClientRecord> {
        let c = self.clients.remove(id);
        self.save();
        c
    }

    pub fn rename(&mut self, id: &str, name: &str) -> bool {
        let Some(c) = self.clients.get_mut(id) else { return false };
        c.name = name.trim().to_string();
        self.save();
        true
    }

    pub fn touch(&mut self, id: &str, ip: &str, now: &str) {
        if let Some(c) = self.clients.get_mut(id) {
            let changed = c.last_ip != ip;
            c.last_ip = ip.to_string();
            c.last_seen = now.to_string();
            // Si salva solo se cambia l'indirizzo (non a ogni richiesta).
            if changed {
                self.save();
            }
        }
    }
}

// ------------------------------------------------------- lato postazione

/// Un principale conosciuto dalla postazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownServer {
    pub id: String,
    /// Chiave pubblica fissata al primo abbinamento: se un PC risponde con
    /// lo stesso nome ma un'altra chiave non è lui.
    pub public_key: String,
    pub name: String,
    /// Ultimo indirizzo a cui ha risposto ("192.168.1.20:7340").
    pub last_addr: String,
    pub last_seen: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct KnownServers {
    pub servers: Vec<KnownServer>,
    /// Principale usato per ultimo (quello predefinito per i comandi).
    pub last_used: Option<String>,
    #[serde(skip)]
    path: Option<PathBuf>,
}

impl KnownServers {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join("servers.json")
    }

    pub fn load(data_dir: &Path) -> Self {
        let path = Self::path(data_dir);
        let mut s: Self = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.path = Some(path);
        s
    }

    /// Salva; chi non ha i permessi (utente senza diritti di
    /// amministratore) riceve l'errore ma può proseguire: il servizio
    /// aggiorna comunque l'indirizzo per tutti.
    pub fn save(&self) -> std::io::Result<()> {
        let Some(p) = &self.path else { return Ok(()) };
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let data = serde_json::to_vec_pretty(self)?;
        if p.exists() {
            // Riscritto sul posto: così restano i permessi dati dal servizio
            // (gli utenti abbinano i principali anche dall'interfaccia).
            return std::fs::write(p, data);
        }
        let tmp = p.with_extension(format!("json.{}", std::process::id()));
        std::fs::write(&tmp, data)?;
        restrict(&tmp);
        std::fs::rename(&tmp, p).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })
    }

    /// Il servizio rende l'elenco dei principali modificabile dagli utenti
    /// del PC (abbinamento dall'interfaccia, senza essere amministratori).
    pub fn share_with_users(data_dir: &Path) {
        let p = data_dir.join("servers.json");
        if !p.exists() {
            let _ = Self::load(data_dir).save();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o666));
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // S-1-5-32-545 = Utenti (qualunque lingua di Windows).
            let _ = std::process::Command::new("icacls").arg(&p).args(["/grant", "*S-1-5-32-545:M"]).creation_flags(0x0800_0000).output();
        }
    }

    pub fn get(&self, id: &str) -> Option<&KnownServer> {
        self.servers.iter().find(|s| s.id == id)
    }

    /// Cerca per identificativo (anche abbreviato), nome o indirizzo.
    pub fn find(&self, query: &str) -> Option<&KnownServer> {
        let q = query.trim();
        let n = normalize_id(q);
        if let Some(s) = self.get(&n) {
            return Some(s);
        }
        fn one(v: Vec<&KnownServer>) -> Option<&KnownServer> {
            if v.len() == 1 { Some(v[0]) } else { None }
        }
        one(self.servers.iter().filter(|s| n.len() >= 4 && s.id.starts_with(&n)).collect())
            .or_else(|| one(self.servers.iter().filter(|s| s.name.eq_ignore_ascii_case(q)).collect()))
            .or_else(|| one(self.servers.iter().filter(|s| s.last_addr == q || s.last_addr.split(':').next() == Some(q)).collect()))
    }

    /// Principale predefinito: l'ultimo usato, o l'unico conosciuto.
    pub fn default_server(&self) -> Option<&KnownServer> {
        self.last_used.as_deref().and_then(|id| self.get(id)).or(if self.servers.len() == 1 { self.servers.first() } else { None })
    }

    /// Aggiunge o aggiorna (indirizzo e nome); la chiave non cambia mai per
    /// lo stesso identificativo.
    pub fn upsert(&mut self, s: KnownServer) {
        match self.servers.iter_mut().find(|k| k.id == s.id) {
            Some(k) => {
                k.name = s.name;
                k.last_addr = s.last_addr;
                k.last_seen = s.last_seen;
            }
            None => self.servers.push(s),
        }
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.servers.len();
        self.servers.retain(|s| s.id != id);
        if self.last_used.as_deref() == Some(id) {
            self.last_used = None;
        }
        before != self.servers.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_codes() {
        let a = Identity::generate();
        let b = Identity::generate();
        let id = a.id();
        assert_eq!(id.len(), 19);
        assert_eq!(id.matches('-').count(), 3);
        assert!(id.chars().all(|c| c == '-' || CROCKFORD.contains(&(c as u8))));
        assert_ne!(id, b.id());
        assert_eq!(normalize_id(&id.to_lowercase().replace('-', "")), id);
        assert_eq!(normalize_id("abcO-1iLx"), "ABC0-11 1X".replace(' ', ""));
        let code = pairing_code(&a.public(), &b.public());
        assert_eq!(code.len(), 7);
        assert_eq!(code, pairing_code(&a.public(), &b.public()));
        assert_ne!(code, pairing_code(&b.public(), &a.public()));

        let sig = a.sign("ciao");
        assert!(verify(&a.public(), "ciao", &sig));
        assert!(!verify(&a.public(), "ciaO", &sig));
        assert!(!verify(&b.public(), "ciao", &sig));
        assert!(!verify(&a.public(), "ciao", "zz"));
    }

    #[test]
    fn identity_is_stable() {
        let d = tempfile::tempdir().unwrap();
        let a = Identity::load_or_create(d.path()).unwrap();
        let b = Identity::load_or_create(d.path()).unwrap();
        assert_eq!(a.id(), b.id());
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1, "niente file temporanei rimasti");
    }

    #[test]
    fn registry_flow() {
        let d = tempfile::tempdir().unwrap();
        let server = Identity::generate();
        let c1 = Identity::generate();
        let mut r = ClientRegistry::load(d.path());
        let sig = c1.sign(&pair_message(&server.id(), &c1.id(), "LAB-1"));

        // Firma di un'altra operazione o identificativo falso: rifiutati.
        assert_eq!(r.pair(&server, &c1.id(), &c1.public_hex(), "LAB-1", &c1.sign("altro"), "10.0.0.5", "t0"), Err(PairError::BadSignature));
        assert_eq!(r.pair(&server, &Identity::generate().id(), &c1.public_hex(), "LAB-1", &sig, "10.0.0.5", "t0"), Err(PairError::BadId));

        let PairOutcome::New(rec) = r.pair(&server, &c1.id(), &c1.public_hex(), "LAB-1", &sig, "10.0.0.5", "t0").unwrap() else { panic!() };
        assert_eq!(rec.status, ClientStatus::Pending);
        assert_eq!(rec.code, pairing_code(&server.public(), &c1.public()));
        assert!(matches!(r.pair(&server, &c1.id(), &c1.public_hex(), "LAB-1", &sig, "10.0.0.9", "t1"), Ok(PairOutcome::Known(_))));
        assert_eq!(r.find("lab-1").unwrap().last_ip, "10.0.0.9");
        assert_eq!(r.find(&c1.id()[..4]).unwrap().id, c1.id());

        assert_eq!(r.approve(&c1.id()), Some(vec![]));
        // Persistente.
        let r2 = ClientRegistry::load(d.path());
        assert_eq!(r2.get(&c1.id()).unwrap().status, ClientStatus::Approved);

        // Stesso PC reinstallato (nuova chiave, stesso nome): approvandolo
        // sostituisce il vecchio.
        let c1b = Identity::generate();
        let sig = c1b.sign(&pair_message(&server.id(), &c1b.id(), "LAB-1"));
        r.pair(&server, &c1b.id(), &c1b.public_hex(), "LAB-1", &sig, "10.0.0.5", "t2").unwrap();
        let removed = r.approve(&c1b.id()).unwrap();
        assert_eq!(removed.len(), 1);
        assert!(r.get(&c1.id()).is_none());

        assert!(r.reject(&c1b.id()));
        assert_eq!(r.get(&c1b.id()).unwrap().status, ClientStatus::Rejected);
        assert!(r.remove(&c1b.id()).is_some());
    }

    #[test]
    fn known_servers() {
        let d = tempfile::tempdir().unwrap();
        let mut k = KnownServers::load(d.path());
        assert!(k.default_server().is_none());
        let s = KnownServer { id: "ABCD-EFGH-JKMN-PQRS".into(), public_key: "00".into(), name: "PC-STAMPA".into(), last_addr: "192.168.1.20:7340".into(), last_seen: "t".into() };
        k.upsert(s.clone());
        assert_eq!(k.default_server().unwrap().id, s.id);
        k.upsert(KnownServer { last_addr: "192.168.1.33:7340".into(), public_key: "ff".into(), ..s.clone() });
        assert_eq!(k.servers.len(), 1);
        assert_eq!(k.servers[0].public_key, "00", "la chiave fissata non cambia");
        k.save().unwrap();
        let k = KnownServers::load(d.path());
        assert_eq!(k.find("pc-stampa").unwrap().last_addr, "192.168.1.33:7340");
        assert_eq!(k.find("192.168.1.33").unwrap().id, s.id);
        assert_eq!(k.find("abcd").unwrap().id, s.id);
        assert!(k.find("altro").is_none());
    }
}
