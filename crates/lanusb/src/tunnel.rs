//! Tunnel USB/IP cifrato, riservato alle postazioni abbinate.
//!
//! Il protocollo USB/IP (porta 3240) non ha né cifratura né controllo di
//! chi si collega. Con il tunnel la postazione non parla più direttamente
//! con il demone USB/IP del principale:
//!
//! 1. apre una connessione alla porta 7343 del principale e i due PC
//!    concordano una chiave (Noise NN: X25519, ChaCha20-Poly1305, SHA-256);
//! 2. ciascuno firma l'impronta della connessione con la propria chiave
//!    ed25519, quella fissata all'abbinamento: la postazione è sicura di
//!    parlare con il suo principale, il principale accetta solo postazioni
//!    approvate;
//! 3. il principale controlla che la postazione abbia in quel momento il
//!    dispositivo (sessione e bus id) e che la prima richiesta USB/IP sia
//!    proprio l'importazione di quel dispositivo; solo allora apre il
//!    collegamento verso il demone USB/IP locale (127.0.0.1:3240).
//!
//! Sulla postazione `usbip` si collega a una porta locale (127.0.0.1) che
//! LanUSB inoltra nel tunnel. Quando il dispositivo passa a un'altra
//! postazione il principale chiude il tunnel.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use lanusb_core::arbiter::SessionId;
use lanusb_core::identity::{self, Identity};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use snow::StatelessTransportState;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

const NOISE: &str = "Noise_NN_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"lanusb-usbip-tunnel/1";
const TAG: usize = 16;
/// Dati in chiaro per messaggio: il massimo Noise (65535 byte cifrati)
/// meno l'etichetta. Chi riceve accetta qualunque lunghezza fino a lì.
const CHUNK: usize = 65535 - TAG;
/// Quanto si legge in una volta dal lato in chiaro: più messaggi cifrati
/// partono con una sola scrittura.
const READ_BUF: usize = 256 * 1024;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Accordi non ancora autenticati in corso allo stesso tempo: oltre, le connessioni nuove
/// vengono chiuse subito (difesa da chi apre connessioni a raffica senza autenticarsi).
const MAX_HANDSHAKES: usize = 64;
/// Il principale aspetta la richiesta USB/IP al massimo per questo tempo.
const FIRST_REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
/// OP_REQ_IMPORT del protocollo USB/IP: intestazione (versione, codice,
/// stato) e bus id di 32 byte.
const OP_REQ_IMPORT: u16 = 0x8003;
const IMPORT_LEN: usize = 8 + 32;

// ---------------------------------------------------------------- messaggi

#[derive(Serialize, Deserialize)]
struct ServerProof {
    id: String,
    sig: String,
}

/// Chi è la postazione e cosa vuole collegare.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientProof {
    pub id: String,
    pub sig: String,
    pub session: SessionId,
    pub busid: String,
}

#[derive(Serialize, Deserialize)]
struct Verdict {
    ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

pub fn server_message(server_id: &str, h: &[u8]) -> String {
    format!("lanusb-tunnel/1|server|{server_id}|{}", identity::hex(h))
}

pub fn client_message(server_id: &str, client_id: &str, session: &SessionId, busid: &str, h: &[u8]) -> String {
    format!("lanusb-tunnel/1|client|{server_id}|{client_id}|{}|{busid}|{}", session.0, identity::hex(h))
}

/// Controlla che la prima richiesta USB/IP sia l'importazione di `busid`.
pub fn check_import(first: &[u8], busid: &str) -> Result<(), String> {
    if first.len() < IMPORT_LEN {
        return Err("richiesta USB/IP incompleta".into());
    }
    let code = u16::from_be_bytes([first[2], first[3]]);
    if code != OP_REQ_IMPORT {
        return Err(lanusb_core::tr!(format!("richiesta USB/IP non ammessa nel tunnel (0x{code:04x})"), format!("USB/IP request not allowed in the tunnel (0x{code:04x})")));
    }
    let raw = &first[8..IMPORT_LEN];
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    match std::str::from_utf8(&raw[..end]) {
        Ok(b) if b == busid => Ok(()),
        Ok(b) => Err(lanusb_core::tr!(format!("dispositivo {b} non assegnato a questo client"), format!("device {b} is not assigned to this client"))),
        Err(_) => Err(lanusb_core::tr!("bus id non valido", "invalid bus id").into()),
    }
}

// ---------------------------------------------------------------- cornici

async fn read_frame<R: AsyncRead + Unpin>(r: &mut R, buf: &mut Vec<u8>) -> std::io::Result<bool> {
    let mut len = [0u8; 2];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(e) => return Err(e),
    }
    let n = u16::from_be_bytes(len) as usize;
    buf.resize(n, 0);
    r.read_exact(buf).await?;
    Ok(true)
}

async fn write_frame<W: AsyncWrite + Unpin>(w: &mut W, data: &[u8]) -> std::io::Result<()> {
    let mut out = Vec::with_capacity(2 + data.len());
    out.extend_from_slice(&(data.len() as u16).to_be_bytes());
    out.extend_from_slice(data);
    w.write_all(&out).await
}

fn bad(e: impl std::fmt::Display) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string())
}

/// Metà in scrittura: cifra e spedisce.
struct Sealer {
    t: Arc<StatelessTransportState>,
    nonce: u64,
    out: Vec<u8>,
}

impl Sealer {
    /// Cifra `plain` (a pezzi da [`CHUNK`]) e spedisce tutti i messaggi
    /// con una sola scrittura.
    async fn send<W: AsyncWrite + Unpin>(&mut self, w: &mut W, plain: &[u8]) -> std::io::Result<()> {
        self.out.clear();
        for part in plain.chunks(CHUNK).chain(plain.is_empty().then_some(&[][..])) {
            let at = self.out.len();
            self.out.resize(at + 2 + part.len() + TAG, 0);
            let n = self.t.write_message(self.nonce, part, &mut self.out[at + 2..]).map_err(bad)?;
            self.nonce += 1;
            self.out[at..at + 2].copy_from_slice(&(n as u16).to_be_bytes());
            self.out.truncate(at + 2 + n);
        }
        w.write_all(&self.out).await
    }
}

/// Metà in lettura: riceve e decifra (None alla chiusura).
struct Opener {
    t: Arc<StatelessTransportState>,
    nonce: u64,
    frame: Vec<u8>,
    plain: Vec<u8>,
}

impl Opener {
    async fn recv<R: AsyncRead + Unpin>(&mut self, r: &mut R) -> std::io::Result<Option<&[u8]>> {
        if !read_frame(r, &mut self.frame).await? {
            return Ok(None);
        }
        self.plain.resize(self.frame.len(), 0);
        let n = self.t.read_message(self.nonce, &self.frame, &mut self.plain).map_err(|_| bad(lanusb_core::tr!("messaggio alterato o fuori ordine", "message altered or out of order")))?;
        self.nonce += 1;
        Ok(Some(&self.plain[..n]))
    }
}

/// C'è già un messaggio intero nel buffer di lettura (si può decifrare
/// senza aspettare la rete)?
fn frame_ready(buf: &[u8]) -> bool {
    buf.len() >= 2 && buf.len() >= 2 + usize::from(u16::from_be_bytes([buf[0], buf[1]]))
}

/// Connessione cifrata già stabilita.
pub struct Channel {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: tokio::net::tcp::OwnedWriteHalf,
    tx: Sealer,
    rx: Opener,
    /// Impronta della connessione (si firma per riconoscersi).
    hash: Vec<u8>,
}

impl Channel {
    fn new(stream: TcpStream, state: snow::HandshakeState) -> std::io::Result<Self> {
        let hash = state.get_handshake_hash().to_vec();
        let t = Arc::new(state.into_stateless_transport_mode().map_err(bad)?);
        let (r, w) = stream.into_split();
        Ok(Self {
            reader: BufReader::with_capacity(READ_BUF, r),
            writer: w,
            tx: Sealer { t: t.clone(), nonce: 0, out: Vec::new() },
            rx: Opener { t, nonce: 0, frame: Vec::new(), plain: Vec::new() },
            hash,
        })
    }

    async fn initiator(mut stream: TcpStream) -> std::io::Result<Self> {
        let mut hs = snow::Builder::new(NOISE.parse().map_err(bad)?).prologue(PROLOGUE).map_err(bad)?.build_initiator().map_err(bad)?;
        let mut buf = vec![0u8; 1024];
        let n = hs.write_message(&[], &mut buf).map_err(bad)?;
        write_frame(&mut stream, &buf[..n]).await?;
        let mut frame = Vec::new();
        if !read_frame(&mut stream, &mut frame).await? {
            return Err(bad(lanusb_core::tr!("il server ha chiuso la connessione", "the server closed the connection")));
        }
        hs.read_message(&frame, &mut buf).map_err(bad)?;
        Self::new(stream, hs)
    }

    async fn responder(mut stream: TcpStream) -> std::io::Result<Self> {
        let mut hs = snow::Builder::new(NOISE.parse().map_err(bad)?).prologue(PROLOGUE).map_err(bad)?.build_responder().map_err(bad)?;
        let mut buf = vec![0u8; 1024];
        let mut frame = Vec::new();
        if !read_frame(&mut stream, &mut frame).await? {
            return Err(bad(lanusb_core::tr!("connessione chiusa", "connection closed")));
        }
        hs.read_message(&frame, &mut buf).map_err(bad)?;
        let n = hs.write_message(&[], &mut buf).map_err(bad)?;
        write_frame(&mut stream, &buf[..n]).await?;
        Self::new(stream, hs)
    }

    /// Il canale come scambio di messaggi di qualunque lunghezza.
    pub fn messages(self) -> (MsgRx, MsgTx) {
        (MsgRx { reader: self.reader, rx: self.rx, buf: Vec::new(), used: 0 }, MsgTx { writer: self.writer, tx: self.tx, out: Vec::new() })
    }

    async fn send_json<T: Serialize>(&mut self, v: &T) -> std::io::Result<()> {
        let data = serde_json::to_vec(v).map_err(bad)?;
        self.tx.send(&mut self.writer, &data).await
    }

    async fn recv_json<T: DeserializeOwned>(&mut self) -> std::io::Result<T> {
        match self.rx.recv(&mut self.reader).await? {
            Some(d) => serde_json::from_slice(d).map_err(bad),
            None => Err(bad(lanusb_core::tr!("connessione chiusa", "connection closed"))),
        }
    }

    /// Inoltra in entrambe le direzioni tra il tunnel e `plain` finché uno
    /// dei due non chiude (o `stop` scatta). `initial` va spedito subito a
    /// `plain` (dati già letti dal tunnel).
    pub async fn splice(self, plain: TcpStream, initial: Vec<u8>, stop: CancellationToken) -> std::io::Result<()> {
        self.splice_counted(plain, initial, stop, None).await
    }

    /// Come [`Channel::splice`], contando i byte che passano in `traffic`.
    pub async fn splice_counted(self, plain: TcpStream, initial: Vec<u8>, stop: CancellationToken, traffic: Option<Arc<Traffic>>) -> std::io::Result<()> {
        let _ = plain.set_nodelay(true);
        let count = |n: usize| {
            if let Some(t) = &traffic {
                t.add(n);
            }
        };
        let (mut pr, pw) = plain.into_split();
        let Channel { mut reader, mut writer, mut tx, mut rx, .. } = self;
        // Ogni direzione, quando la sua sorgente chiude, chiude l'uscita
        // corrispondente (mezza chiusura TCP) e l'altra continua.
        let up = async {
            let mut buf = vec![0u8; READ_BUF];
            loop {
                let n = pr.read(&mut buf).await?;
                if n == 0 {
                    return writer.shutdown().await;
                }
                count(n);
                tx.send(&mut writer, &buf[..n]).await?;
            }
        };
        let down = async {
            // Tanti messaggi piccoli (richieste USB) in una sola scrittura:
            // si svuota quando non ce ne sono altri già arrivati.
            let mut pw = tokio::io::BufWriter::with_capacity(READ_BUF, pw);
            if !initial.is_empty() {
                pw.write_all(&initial).await?;
                pw.flush().await?;
            }
            while let Some(d) = rx.recv(&mut reader).await? {
                count(d.len());
                pw.write_all(d).await?;
                if !frame_ready(reader.buffer()) {
                    pw.flush().await?;
                }
            }
            pw.shutdown().await
        };
        tokio::select! {
            r = async { tokio::try_join!(up, down) } => r.map(drop),
            _ = stop.cancelled() => Ok(()),
        }
    }
}

/// Messaggio più lungo accettato (l'elenco di una copia con migliaia di file).
const MAX_MESSAGE: usize = 8 << 20;

pub struct MsgRx {
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    rx: Opener,
    buf: Vec<u8>,
    used: usize,
}

impl MsgRx {
    /// Prossimo messaggio (None alla chiusura).
    pub async fn recv(&mut self) -> std::io::Result<Option<bytes::Bytes>> {
        self.buf.drain(..self.used);
        self.used = 0;
        loop {
            if let Some(h) = self.buf.get(..4) {
                let n = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
                if n > MAX_MESSAGE {
                    return Err(bad(lanusb_core::tr!("messaggio troppo lungo", "message too long")));
                }
                if let Some(m) = self.buf.get(4..4 + n) {
                    self.used = 4 + n;
                    return Ok(Some(bytes::Bytes::copy_from_slice(m)));
                }
            }
            match self.rx.recv(&mut self.reader).await? {
                Some(d) => self.buf.extend_from_slice(d),
                None => return Ok(None),
            }
        }
    }
}

pub struct MsgTx {
    writer: tokio::net::tcp::OwnedWriteHalf,
    tx: Sealer,
    out: Vec<u8>,
}

impl MsgTx {
    pub async fn send(&mut self, m: &[u8]) -> std::io::Result<()> {
        self.out.clear();
        self.out.extend_from_slice(&(m.len() as u32).to_be_bytes());
        self.out.extend_from_slice(m);
        self.tx.send(&mut self.writer, &self.out).await
    }
}

// ------------------------------------------------------------ principale

/// Cosa il principale lascia passare.
pub struct Admission {
    /// Demone USB/IP locale.
    pub usbip: SocketAddr,
    /// Scatta quando il dispositivo passa ad altri.
    pub stop: CancellationToken,
    /// Tenuto finché il tunnel è aperto (al rilascio lo si toglie
    /// dall'elenco dei tunnel attivi).
    pub guard: Box<dyn Send>,
}

pub trait Gate: Send + Sync + 'static {
    fn identity(&self) -> &Identity;
    /// Verifica la postazione (firma su `hash`) e il dispositivo.
    fn admit(&self, proof: &ClientProof, hash: &[u8], peer: IpAddr) -> Result<Admission, String>;
    /// Appunti condivisi: smistamento, identificativo e nome di chi si
    /// collega.
    fn clip(&self, _proof: &ClientProof, _hash: &[u8], _peer: IpAddr) -> Result<(Arc<crate::clip::hub::Hub>, String, String), String> {
        Err(lanusb_core::tr!("appunti condivisi non disponibili", "shared clipboard not available").into())
    }
    /// Programmi da guardare dai telefoni: come [`Gate::clip`].
    fn cast(&self, _proof: &ClientProof, _hash: &[u8], _peer: IpAddr) -> Result<(Arc<crate::cast::Hub>, String, String), String> {
        Err(lanusb_core::tr!("trasmissione dei programmi non disponibile", "program streaming not available").into())
    }
    /// Mouse e tastiera per più PC: come [`Gate::clip`].
    fn desk(&self, _proof: &ClientProof, _hash: &[u8], _peer: IpAddr) -> Result<(Arc<crate::desk::hub::Hub>, String, String), String> {
        Err(lanusb_core::tr!("mouse condiviso non disponibile", "shared mouse not available").into())
    }
}

/// Accetta tunnel sulla porta indicata finché il compito non viene chiuso.
pub async fn serve(gate: Arc<dyn Gate>, listener: TcpListener) {
    let pending = Arc::new(tokio::sync::Semaphore::new(MAX_HANDSHAKES));
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                tracing::warn!("tunnel USB/IP: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        if crate::portal::hotspot::stranger(peer.ip()) {
            continue;
        }
        let Ok(permit) = pending.clone().try_acquire_owned() else {
            tracing::debug!("tunnel USB/IP: troppi accordi in corso, chiudo la connessione da {peer}");
            continue;
        };
        let gate = gate.clone();
        tokio::spawn(async move {
            if let Err(e) = handle(gate, stream, peer, permit).await {
                // Dallo stesso PC è la Diagnostica che prova la porta.
                if peer.ip().is_loopback() {
                    tracing::debug!("tunnel USB/IP da {peer}: {e}");
                } else {
                    tracing::info!("tunnel USB/IP da {peer}: {e}");
                }
            }
        });
    }
}

async fn handle(gate: Arc<dyn Gate>, stream: TcpStream, peer: SocketAddr, permit: tokio::sync::OwnedSemaphorePermit) -> anyhow::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut ch = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
        let mut ch = Channel::responder(stream).await?;
        let me = gate.identity();
        let id = me.id();
        let proof = ServerProof { sig: me.sign(&server_message(&id, &ch.hash)), id };
        ch.send_json(&proof).await?;
        Ok::<_, std::io::Error>(ch)
    })
    .await
    .map_err(|_| anyhow!(lanusb_core::tr!("tempo scaduto durante l'accordo", "timed out during the handshake")))??;
    let proof: ClientProof = tokio::time::timeout(HANDSHAKE_TIMEOUT, ch.recv_json()).await.map_err(|_| anyhow!(lanusb_core::tr!("tempo scaduto", "timed out")))??;
    if proof.busid == crate::desk::BUSID || proof.busid.starts_with(crate::desk::BUSID_LOCAL) {
        let (hub, id, name) = match gate.desk(&proof, &ch.hash, peer.ip()) {
            Ok(x) => x,
            Err(e) => {
                let _ = ch.send_json(&Verdict { ok: false, error: Some(e.clone()) }).await;
                bail!("rifiutato: {e}");
            }
        };
        ch.send_json(&Verdict { ok: true, error: None }).await?;
        drop(permit);
        return hub.serve(ch, id, name).await;
    }
    if proof.busid == crate::cast::BUSID || proof.busid.starts_with(crate::cast::BUSID_LOCAL) {
        let (hub, id, name) = match gate.cast(&proof, &ch.hash, peer.ip()) {
            Ok(x) => x,
            Err(e) => {
                let _ = ch.send_json(&Verdict { ok: false, error: Some(e.clone()) }).await;
                bail!("rifiutato: {e}");
            }
        };
        ch.send_json(&Verdict { ok: true, error: None }).await?;
        drop(permit);
        return hub.serve(ch, id, name).await;
    }
    if proof.busid == CLIP || proof.busid.starts_with(CLIP_LOCAL) {
        let (hub, id, name) = match gate.clip(&proof, &ch.hash, peer.ip()) {
            Ok(x) => x,
            Err(e) => {
                let _ = ch.send_json(&Verdict { ok: false, error: Some(e.clone()) }).await;
                bail!("rifiutato: {e}");
            }
        };
        ch.send_json(&Verdict { ok: true, error: None }).await?;
        drop(permit);
        return hub.serve(ch, id, name).await;
    }
    let adm = match gate.admit(&proof, &ch.hash, peer.ip()) {
        Ok(a) => a,
        Err(e) => {
            let _ = ch.send_json(&Verdict { ok: false, error: Some(e.clone()) }).await;
            bail!("rifiutato: {e}");
        }
    };
    ch.send_json(&Verdict { ok: true, error: None }).await?;
    drop(permit);

    // Prima richiesta USB/IP: deve essere l'importazione del dispositivo.
    let mut first = Vec::new();
    let read_first = async {
        while first.len() < IMPORT_LEN {
            match ch.rx.recv(&mut ch.reader).await? {
                Some(d) => first.extend_from_slice(d),
                None => return Ok::<_, std::io::Error>(false),
            }
        }
        Ok(true)
    };
    let got = tokio::select! {
        r = tokio::time::timeout(FIRST_REQUEST_TIMEOUT, read_first) => r.map_err(|_| anyhow!(lanusb_core::tr!("nessuna richiesta USB/IP", "no USB/IP request")))??,
        _ = adm.stop.cancelled() => false,
    };
    if !got {
        return Ok(());
    }
    check_import(&first, &proof.busid).map_err(|e| anyhow!(e))?;
    let local = TcpStream::connect(adm.usbip).await.with_context(|| lanusb_core::tr!(format!("demone USB/IP {} non raggiungibile", adm.usbip), format!("USB/IP daemon {} unreachable", adm.usbip)))?;
    #[cfg(target_os = "linux")]
    let speed = lanusb_core::backend::linux::usb_speed(&proof.busid).map(|s| format!(" ({s} Mbit/s)")).unwrap_or_default();
    #[cfg(not(target_os = "linux"))]
    let speed = "";
    tracing::info!("tunnel USB/IP aperto: {}{speed} da {peer}", proof.busid);
    let r = ch.splice(local, first, adm.stop.clone()).await;
    drop(adm.guard);
    tracing::info!("tunnel USB/IP chiuso: {} da {peer}", proof.busid);
    // Perché è caduto lo dice il kernel (reset, errori dei trasferimenti).
    #[cfg(target_os = "linux")]
    {
        let busid = proof.busid.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(2)).await;
            let b = busid.clone();
            for l in tokio::task::spawn_blocking(move || lanusb_core::backend::linux::kernel_notes(&b)).await.unwrap_or_default() {
                tracing::info!("{busid}, dal kernel: {l}");
            }
        });
    }
    r.map_err(Into::into)
}

// ------------------------------------------------------------- postazione

/// Con chi parlare: identità della postazione e chiave fissata del
/// principale.
#[derive(Clone)]
pub struct Peer {
    pub identity: Identity,
    pub server_id: String,
    pub server_key: [u8; 32],
}

/// Al posto del bus id: canale degli appunti condivisi.
pub const CLIP: &str = "clip";
/// Lo stesso, dall'agente del server (solo da questo PC): segue il nome.
pub const CLIP_LOCAL: &str = "clip:";

/// Canale degli appunti condivisi. Senza `peer`: il server di questo PC.
pub async fn connect_clip(peer: Option<&Peer>, addr: &str) -> anyhow::Result<Channel> {
    let nobody = SessionId(uuid::Uuid::nil());
    match peer {
        Some(p) => open(Some(p), addr, nobody, CLIP).await,
        None => open(None, addr, nobody, &format!("{CLIP_LOCAL}{}", crate::client::default_client_name())).await,
    }
}

/// Canale di un servizio tra PC (vedi [`crate::desk`]).
pub async fn connect_service(peer: Option<&Peer>, addr: &str, name: &str) -> anyhow::Result<Channel> {
    let nobody = SessionId(uuid::Uuid::nil());
    match peer {
        Some(p) => open(Some(p), addr, nobody, name).await,
        None => open(None, addr, nobody, &format!("{name}:{}", crate::client::default_client_name())).await,
    }
}

/// Apre un tunnel verso `addr` per il dispositivo `busid` della sessione.
pub async fn connect(peer: &Peer, addr: &str, session: SessionId, busid: &str) -> anyhow::Result<Channel> {
    open(Some(peer), addr, session, busid).await
}

async fn open(peer: Option<&Peer>, addr: &str, session: SessionId, busid: &str) -> anyhow::Result<Channel> {
    let stream = tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(addr))
        .await
        .map_err(|_| anyhow!(lanusb_core::tr!(format!("{addr}: il server non risponde sulla porta del tunnel"), format!("{addr}: the server does not answer on the tunnel port"))))?
        .with_context(|| lanusb_core::tr!(format!("tunnel USB/IP verso {addr}"), format!("USB/IP tunnel to {addr}")))?;
    let _ = stream.set_nodelay(true);
    let mut ch = tokio::time::timeout(HANDSHAKE_TIMEOUT, Channel::initiator(stream)).await.map_err(|_| anyhow!("tunnel USB/IP: tempo scaduto"))??;
    let sp: ServerProof = tokio::time::timeout(HANDSHAKE_TIMEOUT, ch.recv_json()).await.map_err(|_| anyhow!("tunnel USB/IP: tempo scaduto"))??;
    let proof = match peer {
        Some(peer) => {
            if sp.id != peer.server_id || !identity::verify(&peer.server_key, &server_message(&sp.id, &ch.hash), &sp.sig) {
                bail!(lanusb_core::tr!("tunnel USB/IP: il PC che risponde non è il server abbinato", "USB/IP tunnel: the PC answering is not the paired server"));
            }
            let id = peer.identity.id();
            let sig = peer.identity.sign(&client_message(&peer.server_id, &id, &session, busid, &ch.hash));
            ClientProof { id, sig, session, busid: busid.to_string() }
        }
        None => ClientProof { id: String::new(), sig: String::new(), session, busid: busid.to_string() },
    };
    ch.send_json(&proof).await?;
    let v: Verdict = tokio::time::timeout(HANDSHAKE_TIMEOUT, ch.recv_json()).await.map_err(|_| anyhow!("tunnel USB/IP: tempo scaduto"))??;
    if !v.ok {
        bail!(lanusb_core::tr!(format!("il server rifiuta il tunnel: {}", v.error.unwrap_or_default()), format!("the server refuses the tunnel: {}", v.error.unwrap_or_default())));
    }
    Ok(ch)
}

/// Porta locale (127.0.0.1) che inoltra nel tunnel: `usbip` si collega qui.
/// Byte passati nel tunnel (in entrambe le direzioni): dicono se il
/// dispositivo sta lavorando (G-code verso una stampante 3D, comandi di un
/// controller).
#[derive(Debug, Default)]
pub struct Traffic {
    bytes: std::sync::atomic::AtomicU64,
}

impl Traffic {
    pub fn add(&self, n: usize) {
        self.bytes.fetch_add(n as u64, std::sync::atomic::Ordering::Relaxed);
    }
    pub fn total(&self) -> u64 {
        self.bytes.load(std::sync::atomic::Ordering::Relaxed)
    }
}

pub struct LocalEndpoint {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
    stop: CancellationToken,
}

impl Drop for LocalEndpoint {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

impl LocalEndpoint {
    /// Apre subito un primo tunnel (così un rifiuto si vede prima di
    /// lanciare `usbip`), poi ne apre uno nuovo per ogni connessione locale.
    pub async fn open(peer: Peer, addr: String, session: SessionId, busid: String, traffic: Option<Arc<Traffic>>) -> anyhow::Result<Self> {
        let first = connect(&peer, &addr, session, &busid).await?;
        let listener = TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
        let port = listener.local_addr()?.port();
        let stop = CancellationToken::new();
        let stop2 = stop.clone();
        let task = tokio::spawn(async move {
            let mut first = Some(first);
            loop {
                let (local, from) = tokio::select! {
                    r = listener.accept() => match r {
                        Ok(x) => x,
                        Err(_) => continue,
                    },
                    _ = stop2.cancelled() => return,
                };
                if !from.ip().is_loopback() {
                    continue;
                }
                let ch = match first.take() {
                    Some(c) => c,
                    None => match connect(&peer, &addr, session, &busid).await {
                        Ok(c) => c,
                        Err(e) => {
                            tracing::warn!("{e:#}");
                            continue;
                        }
                    },
                };
                let stop3 = stop2.clone();
                let traffic = traffic.clone();
                tokio::spawn(async move {
                    if let Err(e) = ch.splice_counted(local, Vec::new(), stop3, traffic).await {
                        tracing::info!("tunnel USB/IP: {e}");
                    }
                });
            }
        });
        Ok(Self { port, task, stop })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn import(busid: &str) -> Vec<u8> {
        let mut v = vec![0x01, 0x11, 0x80, 0x03, 0, 0, 0, 0];
        let mut b = [0u8; 32];
        b[..busid.len()].copy_from_slice(busid.as_bytes());
        v.extend_from_slice(&b);
        v
    }

    #[test]
    fn only_the_granted_import_passes() {
        assert!(check_import(&import("1-4"), "1-4").is_ok());
        assert!(check_import(&import("1-5"), "1-4").is_err());
        let mut devlist = import("1-4");
        devlist[3] = 0x05;
        assert!(check_import(&devlist, "1-4").is_err());
        assert!(check_import(&[1, 2, 3], "1-4").is_err());
    }

    struct TestGate {
        me: Identity,
        client_key: [u8; 32],
        usbip: SocketAddr,
        busid: String,
        session: SessionId,
        seen: Mutex<Vec<String>>,
    }

    impl Gate for TestGate {
        fn identity(&self) -> &Identity {
            &self.me
        }
        fn admit(&self, p: &ClientProof, hash: &[u8], _peer: IpAddr) -> Result<Admission, String> {
            let msg = client_message(&self.me.id(), &p.id, &p.session, &p.busid, hash);
            if !identity::verify(&self.client_key, &msg, &p.sig) {
                return Err("firma".into());
            }
            if p.session != self.session || p.busid != self.busid {
                return Err("non tua".into());
            }
            self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(p.busid.clone());
            Ok(Admission { usbip: self.usbip, stop: CancellationToken::new(), guard: Box::new(()) })
        }
    }

    /// Un finto demone USB/IP: risponde alla richiesta di importazione con
    /// "OK" e poi fa eco.
    async fn fake_usbipd() -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut req = [0u8; IMPORT_LEN];
                    s.read_exact(&mut req).await.unwrap();
                    s.write_all(b"OK").await.unwrap();
                    let mut buf = vec![0u8; 70000];
                    loop {
                        let n = s.read(&mut buf).await.unwrap();
                        if n == 0 {
                            break;
                        }
                        s.write_all(&buf[..n]).await.unwrap();
                    }
                });
            }
        });
        addr
    }

    #[tokio::test]
    async fn tunnel_end_to_end() {
        let server = Identity::generate();
        let client = Identity::generate();
        let session = SessionId(uuid::Uuid::new_v4());
        let usbip = fake_usbipd().await;
        let gate = Arc::new(TestGate { me: server.clone(), client_key: client.public(), usbip, busid: "1-4".into(), session, seen: Mutex::default() });
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(serve(gate.clone(), l));

        let peer = Peer { identity: client.clone(), server_id: server.id(), server_key: server.public() };
        let traffic = Arc::new(Traffic::default());
        let ep = LocalEndpoint::open(peer.clone(), addr.clone(), session, "1-4".into(), Some(traffic.clone())).await.unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", ep.port)).await.unwrap();
        s.write_all(&import("1-4")).await.unwrap();
        let mut ok = [0u8; 2];
        s.read_exact(&mut ok).await.unwrap();
        assert_eq!(&ok, b"OK");
        // Dati grandi: più messaggi cifrati, l'eco torna identica.
        let big: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let (mut r, mut w) = s.into_split();
        let send = big.clone();
        let writer = tokio::spawn(async move {
            w.write_all(&send).await.unwrap();
            w
        });
        let mut back = vec![0u8; big.len()];
        r.read_exact(&mut back).await.unwrap();
        let mut w = writer.await.unwrap();
        assert_eq!(back, big);
        // Tanti messaggi piccoli uno alla volta (come le richieste USB):
        // nessuno resta fermo nei buffer.
        let t0 = std::time::Instant::now();
        for i in 0..200u8 {
            let msg = [i; 48];
            w.write_all(&msg).await.unwrap();
            let mut got = [0u8; 48];
            tokio::time::timeout(Duration::from_secs(2), r.read_exact(&mut got)).await.expect("risposta trattenuta").unwrap();
            assert_eq!(got, msg);
        }
        assert!(t0.elapsed() < Duration::from_secs(5), "{:?}", t0.elapsed());
        assert_eq!(gate.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len(), 1);
        // Andata e ritorno contati (più la richiesta e la risposta iniziali).
        assert!(traffic.total() >= 2 * big.len() as u64, "{}", traffic.total());

        // Un altro dispositivo: rifiutato dal principale prima di usbip.
        let e = LocalEndpoint::open(peer.clone(), addr.clone(), session, "1-5".into(), None).await.err().unwrap();
        assert!(e.to_string().contains("non tua") || e.to_string().contains("refuses"), "{e}");

        // Una postazione sconosciuta: rifiutata.
        let stranger = Peer { identity: Identity::generate(), ..peer.clone() };
        assert!(connect(&stranger, &addr, session, "1-4").await.is_err());

        // Un principale diverso da quello abbinato: la postazione non si fida.
        let wrong = Peer { server_key: Identity::generate().public(), ..peer };
        assert!(connect(&wrong, &addr, session, "1-4").await.is_err());
    }

    struct ClipGate {
        me: Identity,
        hub: Arc<crate::clip::hub::Hub>,
        desk: Arc<crate::desk::hub::Hub>,
        people: Vec<(String, [u8; 32], String)>,
    }

    impl Gate for ClipGate {
        fn identity(&self) -> &Identity {
            &self.me
        }
        fn admit(&self, _: &ClientProof, _: &[u8], _: IpAddr) -> Result<Admission, String> {
            Err("no".into())
        }
        fn clip(&self, p: &ClientProof, hash: &[u8], _: IpAddr) -> Result<(Arc<crate::clip::hub::Hub>, String, String), String> {
            let (id, key, name) = self.people.iter().find(|x| x.0 == p.id).ok_or("sconosciuto")?;
            identity::verify(key, &client_message(&self.me.id(), id, &p.session, &p.busid, hash), &p.sig).then(|| (self.hub.clone(), id.clone(), name.clone())).ok_or_else(|| "firma".into())
        }
        fn desk(&self, p: &ClientProof, hash: &[u8], _: IpAddr) -> Result<(Arc<crate::desk::hub::Hub>, String, String), String> {
            let (id, key, name) = self.people.iter().find(|x| x.0 == p.id).ok_or("sconosciuto")?;
            identity::verify(key, &client_message(&self.me.id(), id, &p.session, &p.busid, hash), &p.sig).then(|| (self.desk.clone(), id.clone(), name.clone())).ok_or_else(|| "firma".into())
        }
    }

    /// Mouse condiviso: comanda solo chi è stato ammesso, uno per volta, e
    /// se sparisce i tasti di là si rilasciano.
    #[tokio::test]
    async fn shared_mouse_only_where_allowed() {
        use crate::desk::{Ev, Msg, Side, BUSID};
        let me = Identity::generate();
        let ids: Vec<Identity> = (0..3).map(|_| Identity::generate()).collect();
        let desk: Arc<crate::desk::hub::Hub> = Arc::default();
        let people = ids.iter().zip(["UNO", "DUE", "TRE"]).map(|(i, n)| (i.id(), i.public(), n.to_string())).collect();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(serve(Arc::new(ClipGate { me: me.clone(), hub: Arc::default(), desk: desk.clone(), people }), l));
        let peer = |i: &Identity| Peer { identity: i.clone(), server_id: me.id(), server_key: me.public() };
        assert!(connect_service(Some(&peer(&Identity::generate())), &addr, BUSID).await.is_err());
        let enc = |m: &Msg| serde_json::to_vec(m).unwrap();
        let mut ends = Vec::new();
        for (i, allow) in ids.iter().zip([vec![], vec!["uno", "TRE"], vec![]]) {
            let (rx, mut tx) = connect_service(Some(&peer(i)), &addr, BUSID).await.unwrap().messages();
            tx.send(&enc(&Msg::Hello { allow: allow.into_iter().map(String::from).collect() })).await.unwrap();
            ends.push((rx, tx));
        }
        async fn next(rx: &mut MsgRx) -> Option<(String, Ev)> {
            let look = async {
                while let Ok(Some(b)) = rx.recv().await {
                    if let Ok(Msg::From { from, e }) = serde_json::from_slice(&b) {
                        return Some((from, e));
                    }
                }
                None
            };
            tokio::time::timeout(Duration::from_millis(500), look).await.ok().flatten()
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        let to = |to: &str, e: Ev| enc(&Msg::To { to: to.into(), e });
        let key = Ev::Key { k: 30, down: true };
        let enter = Ev::Enter { side: Side::Right, at: 0.25 };
        // UNO non ha ammesso nessuno.
        ends[1].1.send(&to("UNO", enter.clone())).await.unwrap();
        ends[1].1.send(&to("UNO", key.clone())).await.unwrap();
        assert_eq!(next(&mut ends[0].0).await, None);
        // Senza essere entrati i tasti non passano.
        ends[0].1.send(&to("DUE", key.clone())).await.unwrap();
        ends[0].1.send(&to("DUE", enter.clone())).await.unwrap();
        ends[0].1.send(&to("DUE", key.clone())).await.unwrap();
        assert_eq!(next(&mut ends[1].0).await, Some(("UNO".into(), enter.clone())));
        assert_eq!(next(&mut ends[1].0).await, Some(("UNO".into(), key.clone())));
        // Occupato: TRE torna indietro, i suoi tasti non arrivano.
        ends[2].1.send(&to("DUE", enter.clone())).await.unwrap();
        ends[2].1.send(&to("DUE", key.clone())).await.unwrap();
        assert!(matches!(next(&mut ends[2].0).await, Some((n, Ev::Leave { .. })) if n == "DUE"));
        assert_eq!(next(&mut ends[1].0).await, None);
        // DUE restituisce il mouse, a chi lo comanda e basta.
        ends[1].1.send(&to("TRE", Ev::Leave { at: 0.1 })).await.unwrap();
        assert_eq!(next(&mut ends[2].0).await, None);
        ends[1].1.send(&to("UNO", Ev::Leave { at: 0.7 })).await.unwrap();
        assert_eq!(next(&mut ends[0].0).await, Some(("DUE".into(), Ev::Leave { at: 0.7 })));
        // Chi comanda si spegne: di là arriva la fine.
        ends[2].1.send(&to("DUE", enter.clone())).await.unwrap();
        assert_eq!(next(&mut ends[1].0).await, Some(("TRE".into(), enter)));
        drop(ends.pop());
        assert_eq!(next(&mut ends[1].0).await, Some(("TRE".into(), Ev::Quit)));
    }

    /// Gli appunti vanno solo tra chi si è scelto a vicenda, con il nome
    /// messo dal server.
    #[tokio::test]
    async fn shared_clipboard_only_between_mutual_choices() {
        use crate::clip::{decode, encode, Format, Manifest, Msg, Packet};
        let me = Identity::generate();
        let ids: Vec<Identity> = (0..3).map(|_| Identity::generate()).collect();
        let hub: Arc<crate::clip::hub::Hub> = Arc::default();
        let people = ids.iter().zip(["UNO", "DUE", "TRE"]).map(|(i, n)| (i.id(), i.public(), n.to_string())).collect();
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(serve(Arc::new(ClipGate { me: me.clone(), hub: hub.clone(), desk: Arc::default(), people }), l));
        let peer = |i: &Identity| Peer { identity: i.clone(), server_id: me.id(), server_key: me.public() };
        assert!(connect_clip(Some(&peer(&Identity::generate())), &addr).await.is_err());

        let mut ends = Vec::new();
        for (i, with) in ids.iter().zip([vec!["*", "iPhone 📱"], vec!["uno"], vec!["DUE"]]) {
            let (rx, mut tx) = connect_clip(Some(&peer(i)), &addr).await.unwrap().messages();
            tx.send(&encode(&Msg::Hello { with: with.into_iter().map(String::from).collect() })).await.unwrap();
            ends.push((rx, tx));
        }
        async fn until(rx: &mut MsgRx, f: impl Fn(Packet) -> bool) -> bool {
            let look = async {
                while let Ok(Some(b)) = rx.recv().await {
                    if decode(&b).is_some_and(&f) {
                        return true;
                    }
                }
                false
            };
            tokio::time::timeout(Duration::from_millis(700), look).await.unwrap_or(false)
        }
        assert!(until(&mut ends[0].0, |p| matches!(p, Packet::Msg(Msg::Who { names }) if names == ["DUE"])).await);

        // Una copia lunga, a pezzi, che si spaccia per TRE.
        let body = vec![b'x'; 700_000];
        let id = "ab".repeat(16);
        let m = Manifest { id: id.clone(), from: "TRE".into(), formats: vec![Format { m: crate::clip::TEXT.into(), n: body.len() as u64 }], files: vec![] };
        for _ in 0..2 {
            // Mandata due volte: passa una volta sola.
            ends[0].1.send(&encode(&Msg::Clip(m.clone()))).await.unwrap();
        }
        for c in body.chunks(256 * 1024) {
            let mut b = vec![2u8];
            b.extend([0xab; 16]);
            b.extend_from_slice(c);
            ends[0].1.send(&b).await.unwrap();
        }
        assert!(until(&mut ends[1].0, |p| matches!(p, Packet::Msg(Msg::Clip(m)) if m.from == "UNO")).await);
        let mut got = 0;
        while got < body.len() {
            let b = tokio::time::timeout(Duration::from_secs(5), ends[1].0.recv()).await.unwrap().unwrap().unwrap();
            match decode(&b) {
                Some(Packet::Data(_, d)) => got += d.len(),
                Some(Packet::Msg(Msg::Clip(_))) => panic!("due volte"),
                _ => {}
            }
        }
        assert_eq!(got, body.len());
        assert!(!until(&mut ends[2].0, |p| matches!(p, Packet::Msg(Msg::Clip(_)) | Packet::Data(..))).await, "TRE non è stato scelto da DUE né ha scelto UNO");
        // Il telefono scelto per nome la trova; un altro no.
        assert_eq!(hub.latest("iphone 📱").and_then(|k| k.text).map(|t| t.len()), Some(body.len()));
        assert!(hub.latest("altro 📱").is_none());
        assert_eq!(hub.from_phone("iPhone 📱", crate::clip::TEXT, b"dal telefono").await, ["UNO"]);
        assert!(until(&mut ends[0].0, |p| matches!(p, Packet::Data(_, b"dal telefono"))).await);
        // Tolto dal server: staccato subito.
        hub.kick(&ids[1].id());
        assert!(until(&mut ends[0].0, |p| matches!(p, Packet::Msg(Msg::Who { names }) if names.is_empty())).await);
        assert_eq!(hub.online(), ["TRE", "UNO"]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore]
    async fn tunnel_throughput() {
        let server = Identity::generate();
        let client = Identity::generate();
        let session = SessionId(uuid::Uuid::new_v4());
        let usbip = fake_usbipd().await;
        let gate = Arc::new(TestGate { me: server.clone(), client_key: client.public(), usbip, busid: "1-4".into(), session, seen: Mutex::default() });
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap().to_string();
        tokio::spawn(serve(gate.clone(), l));
        let peer = Peer { identity: client.clone(), server_id: server.id(), server_key: server.public() };
        let ep = LocalEndpoint::open(peer.clone(), addr.clone(), session, "1-4".into(), None).await.unwrap();
        let mut s = TcpStream::connect(("127.0.0.1", ep.port)).await.unwrap();
        s.write_all(&import("1-4")).await.unwrap();
        let mut ok = [0u8; 2];
        s.read_exact(&mut ok).await.unwrap();
        let (mut r, mut w) = s.into_split();
        let total = 512usize << 20;
        let t0 = std::time::Instant::now();
        let writer = tokio::spawn(async move {
            let block = vec![7u8; 1 << 20];
            for _ in 0..(total >> 20) { w.write_all(&block).await.unwrap(); }
            w
        });
        let mut buf = vec![0u8; 1 << 20];
        let mut got = 0;
        while got < total { got += r.read(&mut buf).await.unwrap(); }
        let mut w = writer.await.unwrap();
        let bulk = total as f64 / 1e6 / t0.elapsed().as_secs_f64();
        let t1 = std::time::Instant::now();
        for i in 0..5000u32 {
            w.write_all(&[i as u8; 48]).await.unwrap();
            let mut g = [0u8; 48];
            r.read_exact(&mut g).await.unwrap();
        }
        let rtt = t1.elapsed().as_secs_f64() / 5000.0 * 1e6;
        println!("BENCH bulk {bulk:.0} MB/s (andata+ritorno), ping-pong {rtt:.0} µs");
    }
}
