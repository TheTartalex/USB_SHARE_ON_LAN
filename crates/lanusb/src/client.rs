//! Lato postazione: client HTTP delle API e ciclo "usa il dispositivo"
//! (richiesta, attesa del turno, collegamento USB/IP, segni di vita con lo
//! stato di lavoro, cessione). Usato dalla riga di comando e, in seguito,
//! dall'app grafica.

use anyhow::{anyhow, bail, Context};
use lanusb_core::api::*;
use lanusb_core::arbiter::{HeartbeatStatus, PollStatus, RequestId, RevokeReason, SessionId};
use lanusb_core::backend::client::ClientBackend;
use lanusb_core::model::{DeviceKind, Mode};
use lanusb_core::probe::ProbeSet;
use lanusb_core::settings::DeviceSettings;
use lanusb_core::time::Dur;
use serde::de::DeserializeOwned;
use crate::discovery::proto::*;
use lanusb_core::identity::{self, Identity};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// WebSocket verso il principale, aperto con la stessa connessione HTTP
/// delle altre richieste (stessi indirizzi, stessi tempi): se l'elenco dei
/// dispositivi arriva, arriva anche la finestra di un programma.
pub type WsStream = tokio_tungstenite::WebSocketStream<reqwest::Upgraded>;

/// Tempo massimo per aprire un WebSocket con il principale.
const WS_CONNECT: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub struct ApiClient {
    base: String,
    http: reqwest::Client,
    /// Accesso con l'identità di questa postazione (None = senza: PC
    /// locale o prove).
    session: Option<Arc<AuthSession>>,
    /// Funzioni del principale ([`ServerInfo::features`]), chieste una volta.
    features: Arc<tokio::sync::OnceCell<Vec<String>>>,
}

/// Cosa chiede la postazione al flusso della webcam.
#[derive(Debug, Clone, Default)]
pub struct VideoOpts {
    /// Immagini al secondo massime.
    pub fps: Option<u32>,
    /// Codec che si sanno decodificare (vuoto = solo MJPEG).
    pub accept: Vec<lanusb_core::abr::VideoCodec>,
    /// Altezza massima utile.
    pub max_height: Option<u32>,
    /// false = sempre il flusso originale (registrazioni).
    pub adaptive: bool,
}

/// Flusso della webcam ricevuto.
pub struct VideoFeed {
    pub rx: tokio::sync::mpsc::Receiver<crate::video::Part>,
    pub stats: Arc<FeedStats>,
}

/// Quante immagini si mostrano e quanto costano (per il riscontro).
#[derive(Default)]
pub struct FeedStats {
    shown: std::sync::atomic::AtomicU64,
    busy_us: std::sync::atomic::AtomicU64,
}

impl FeedStats {
    /// Un'immagine mostrata, in `took`.
    pub fn shown(&self, took: Duration) {
        self.shown.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.busy_us.fetch_add(took.as_micros() as u64, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Blocchi dei caricamenti (dalla 0.3.9): avanzamento visibile, ripresa
/// senza ricominciare da capo, compressione blocco per blocco.
pub const UPLOAD_CHUNK: usize = 8 << 20;

/// Avanzamento di un trasferimento: byte fatti, totale, byte in rete.
pub type Progress<'a> = &'a (dyn Fn(u64, u64, u64) + Send + Sync);

impl std::fmt::Debug for ApiClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Il token non si mostra.
        f.debug_struct("ApiClient").field("base", &self.base).field("autenticato", &self.session.is_some()).finish()
    }
}

/// Accesso a un principale abbinato: si rinnova da solo se scade o se il
/// principale è stato riavviato.
pub struct AuthSession {
    identity: Identity,
    server_id: String,
    server_key: String,
    token: std::sync::RwLock<Option<String>>,
}

/// Il principale non risponde, o risponde un PC diverso da quello atteso:
/// conviene cercarlo di nuovo in rete.
#[derive(Debug)]
pub struct Unreachable(pub String);

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreachable {}

/// Il motivo vero di un errore di rete: reqwest scrive solo «error sending
/// request for url (…)», la causa (rifiutata, scaduta, os error 10061…) è
/// più in fondo nella catena.
fn net_cause(e: &reqwest::Error) -> String {
    let mut cause: &dyn std::error::Error = e;
    while let Some(s) = cause.source() {
        cause = s;
    }
    cause.to_string()
}

/// Il server risponde nella lingua di questo PC.
fn spoken() -> reqwest::header::HeaderMap {
    [(reqwest::header::ACCEPT_LANGUAGE, reqwest::header::HeaderValue::from_static(lanusb_core::i18n::lang().code()))].into_iter().collect()
}

impl ApiClient {
    /// `server`: "host", "host:porta" o URL completo.
    pub fn new(server: &str) -> anyhow::Result<Self> {
        let base = if server.starts_with("http://") || server.starts_with("https://") {
            server.trim_end_matches('/').to_string()
        } else if server.contains(':') && !server.starts_with('[') && server.matches(':').count() == 1 {
            format!("http://{server}")
        } else if matches!(server, "127.0.0.1" | "localhost" | "::1" | "[::1]") {
            // Servizio di questo PC: la porta scelta nella pagina «Server».
            format!("http://{server}:{}", crate::server_admin::local_control_port())
        } else {
            format!("http://{server}:{}", lanusb_core::CONTROL_PORT)
        };
        let http = reqwest::Client::builder().default_headers(spoken()).timeout(Duration::from_secs(10)).build()?;
        Ok(Self { base, http, session: None, features: Arc::default() })
    }

    /// Il principale offre la funzione `f` (vedi [`ServerInfo::features`])?
    /// Se non risponde si riprova la volta dopo.
    pub async fn has(&self, f: &str) -> bool {
        let list = self.features.get_or_try_init(|| async { self.info().await.map(|i| i.features) }).await;
        list.is_ok_and(|l| l.iter().any(|x| x == f))
    }

    /// "host:porta" del principale (per ricordarlo).
    pub fn host_port(&self) -> String {
        let rest = self.base.split("://").nth(1).unwrap_or(&self.base);
        rest.split('/').next().unwrap_or(rest).to_string()
    }

    /// Il principale si presenta: firma verificata e, se `pinned`, chiave
    /// uguale a quella fissata all'abbinamento.
    pub async fn hello(&self, pinned: Option<(&str, &str)>) -> anyhow::Result<Hello> {
        let nonce = identity::random_nonce();
        let r = self
            .http
            .get(self.url("/hello"))
            .query(&[("nonce", &nonce)])
            .timeout(Duration::from_secs(4))
            .send()
            .await
            .map_err(|e| { let e = net_cause(&e); Unreachable(lanusb_core::tr!(format!("{} non risponde: {e}", self.host_port()), format!("{} does not answer: {e}", self.host_port()))) })?;
        let h: Hello = Self::decode(r).await.map_err(|e| Unreachable(lanusb_core::tr!(format!("{} non è un server LanUSB: {e}", self.host_port()), format!("{} is not a LanUSB server: {e}", self.host_port()))))?;
        let pk = identity::public_from_hex(&h.public_key).ok_or_else(|| Unreachable(lanusb_core::tr!("chiave del server illeggibile", "unreadable server key").into()))?;
        if identity::id_from_public(&pk) != h.id || !identity::verify(&pk, &identity::hello_message(&h.id, &nonce, &h.challenge), &h.signature) {
            return Err(Unreachable(lanusb_core::tr!(format!("{} ha risposto con una firma non valida", self.host_port()), format!("{} answered with an invalid signature", self.host_port()))).into());
        }
        if let Some((id, key)) = pinned {
            if h.id != id || h.public_key != key {
                return Err(Unreachable(lanusb_core::tr!(format!("a {} risponde un altro PC ({} «{}»)", self.host_port(), h.id, h.name), format!("another PC answers at {} ({} “{}”)", self.host_port(), h.id, h.name))).into());
            }
        }
        Ok(h)
    }

    /// Chiede l'abbinamento (si può ripetere: risponde con lo stato).
    pub async fn pair_request(&self, me: &Identity, server_id: &str, name: &str) -> anyhow::Result<PairResponse> {
        let body = PairRequest { client_id: me.id(), public_key: me.public_hex(), name: name.into(), signature: me.sign(&identity::pair_message(server_id, &me.id(), name)) };
        Self::decode(self.http.post(self.url("/pair")).json(&body).send().await?).await
    }

    /// Presentazione reciproca: il principale prova chi è firmando la
    /// sfida della postazione, la postazione firma quella del principale.
    pub async fn authenticate(&self, me: &Identity, server_id: &str, server_key: &str) -> anyhow::Result<AuthResponse> {
        let h = self.hello(Some((server_id, server_key))).await?;
        let body = AuthRequest { client_id: me.id(), signature: me.sign(&identity::auth_message(&h.id, &me.id(), &h.challenge)), challenge: h.challenge };
        Self::decode(self.http.post(self.url("/auth")).json(&body).send().await?).await
    }

    /// Accede al principale abbinato e tiene l'accesso per le richieste.
    pub async fn login(mut self, me: Identity, server_id: &str, server_key: &str) -> anyhow::Result<(Self, AuthResponse)> {
        let a = self.authenticate(&me, server_id, server_key).await?;
        self.session = Some(Arc::new(AuthSession {
            identity: me,
            server_id: server_id.into(),
            server_key: server_key.into(),
            token: std::sync::RwLock::new(Some(a.token.clone())),
        }));
        Ok((self, a))
    }

    async fn send(&self, rb: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
        let Some(sess) = &self.session else { return rb.send().await };
        let retry = rb.try_clone();
        let bearer = |rb: reqwest::RequestBuilder, t: Option<String>| match t {
            Some(t) => rb.bearer_auth(t),
            None => rb,
        };
        let token = sess.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let r = bearer(rb, token).send().await?;
        if r.status() != reqwest::StatusCode::UNAUTHORIZED {
            return Ok(r);
        }
        // Accesso scaduto o principale riavviato: ci si ripresenta.
        let Some(retry) = retry else { return Ok(r) };
        match self.authenticate(&sess.identity, &sess.server_id, &sess.server_key).await {
            Ok(a) => {
                *sess.token.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(a.token.clone());
                bearer(retry, Some(a.token)).send().await
            }
            Err(_) => Ok(r),
        }
    }

    // ------------------------------------------------------------ webcam

    /// Immagini della webcam (JPEG o fotogrammi compressi), una alla volta,
    /// finché il flusso dura. Ogni secondo si riferisce al server quante se
    /// ne riescono a mostrare: il server sceglie misura e codec di conseguenza.
    pub async fn video_feed(&self, key: &str, client: &str, o: &VideoOpts) -> anyhow::Result<VideoFeed> {
        let sid = format!("{:x}{:x}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().subsec_nanos());
        let mut q = vec![("client", client.to_string()), ("sid", sid.clone())];
        if let Some(f) = o.fps {
            q.push(("fps", f.to_string()));
        }
        if !o.accept.is_empty() {
            q.push(("accept", o.accept.iter().map(|c| c.name()).collect::<Vec<_>>().join(",")));
        }
        if let Some(h) = o.max_height {
            q.push(("max_h", h.to_string()));
        }
        if !o.adaptive {
            q.push(("adaptive", "0".into()));
        }
        let r = self.video_request(key, &q).await?;
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        let stats = Arc::new(FeedStats::default());
        tokio::spawn(async move {
            use futures_util::StreamExt;
            let mut parts = crate::video::PartReader::default();
            let mut body = r.bytes_stream();
            let mut wait_key = false;
            while let Some(Ok(chunk)) = body.next().await {
                for p in parts.push(&chunk) {
                    // Chi guarda è lento: si salta l'immagine invece di
                    // accumulare ritardo (nei compressi fino al prossimo
                    // fotogramma chiave).
                    if wait_key && !p.key {
                        continue;
                    }
                    wait_key = false;
                    match tx.try_send(p) {
                        Ok(()) => {}
                        Err(tokio::sync::mpsc::error::TrySendError::Full(p)) => wait_key = p.codec != lanusb_core::abr::VideoCodec::Mjpeg,
                        Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => return,
                    }
                }
            }
        });
        // Riscontro al server, finché si guarda.
        let me = self.clone();
        let (k, c, st) = (key.to_string(), client.to_string(), stats.clone());
        tokio::spawn(async move {
            let mut last = (0u64, 0u64);
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if Arc::strong_count(&st) == 1 {
                    return; // nessuno guarda più
                }
                let now = (st.shown.load(std::sync::atomic::Ordering::Relaxed), st.busy_us.load(std::sync::atomic::Ordering::Relaxed));
                let n = now.0 - last.0;
                let decode_ms = if n > 0 { (now.1 - last.1) as f64 / n as f64 / 1000.0 } else { 0.0 };
                last = now;
                let body = serde_json::json!({ "sid": sid, "fps": n as f64, "decode_ms": decode_ms });
                me.video_feedback(&k, &c, &body).await;
            }
        });
        Ok(VideoFeed { rx, stats })
    }

    /// Il flusso video della webcam così come lo manda il server (parti
    /// multipart), con i parametri `q` (client, sid, accept, max_h...).
    pub async fn video_request(&self, key: &str, q: &[(&str, String)]) -> anyhow::Result<reqwest::Response> {
        self.stream_request(&format!("/devices/{}/video", enc(key)), q, lanusb_core::tr!("video non disponibile", "video not available")).await
    }

    /// Audio in rete: il flusso dell'ingresso del dispositivo `key` (WAV,
    /// o solo campioni con `pcm`). Il formato vero è nell'intestazione
    /// `x-lanusb-audio` (e in quella WAV).
    pub async fn audio_request(&self, key: &str, client: &str, f: &lanusb_core::audio::AudioFormat, pcm: bool) -> anyhow::Result<reqwest::Response> {
        let mut q = vec![("client", client.to_string()), ("rate", f.rate.to_string()), ("channels", f.channels.to_string()), ("bits", f.bits.to_string())];
        if pcm {
            q.push(("format", "pcm".into()));
        }
        self.stream_request(&format!("/devices/{}/audio", enc(key)), &q, lanusb_core::tr!("audio non disponibile", "audio not available")).await
    }

    /// Ingressi audio del principale e stato dell'audio del dispositivo.
    pub async fn audio_info(&self, key: &str) -> anyhow::Result<serde_json::Value> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/audio/info", enc(key)))).timeout(Duration::from_secs(25))).await?;
        Self::decode(r).await
    }

    async fn stream_request(&self, path: &str, q: &[(&str, String)], unavailable: &str) -> anyhow::Result<reqwest::Response> {
        // Nessun limite di tempo sul flusso (solo sulla connessione).
        let http = reqwest::Client::builder().default_headers(spoken()).connect_timeout(Duration::from_secs(10)).build()?;
        let mut rb = http.get(self.url(path)).query(q);
        if let Some(sess) = &self.session {
            if let Some(t) = sess.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                rb = rb.bearer_auth(t);
            }
        }
        let r = rb.send().await?;
        if !r.status().is_success() {
            let msg = r.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| unavailable.to_string());
            bail!("{msg}");
        }
        Ok(r)
    }

    /// Riscontro di chi guarda (`{"sid", "fps", "decode_ms"}`).
    pub async fn video_feedback(&self, key: &str, client: &str, body: &serde_json::Value) {
        let _ = self.send(self.http.post(self.url(&format!("/devices/{}/video/feedback", enc(key)))).query(&[("client", client)]).json(body).timeout(Duration::from_secs(3))).await;
    }

    pub async fn snapshot(&self, key: &str, client: &str) -> anyhow::Result<Vec<u8>> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/snapshot", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(20))).await?;
        if !r.status().is_success() {
            let msg = r.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| lanusb_core::tr!("immagine non disponibile", "image not available").into());
            bail!("{msg}");
        }
        Ok(r.bytes().await?.to_vec())
    }

    // ------------------------------------------------- chiavette e dischi

    fn disk_query<'a>(client: &'a str, vol: usize, path: &'a str) -> [(&'static str, String); 3] {
        [("client", client.to_string()), ("vol", vol.to_string()), ("path", path.to_string())]
    }

    async fn expect_ok(resp: reqwest::Response) -> anyhow::Result<()> {
        let status = resp.status();
        if status.is_success() {
            return Ok(());
        }
        let msg = resp.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| status.to_string());
        bail!("{msg}")
    }

    /// Volumi di un disco in AutoShare.
    pub async fn storage(&self, key: &str, client: &str) -> anyhow::Result<crate::storage::StorageInfo> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/storage", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(60))).await?;
        Self::decode(r).await
    }

    /// WebDAV del disco (per `lanusb drive`): inoltra una richiesta;
    /// `path` parte dal volume ed è già codificato come nell'indirizzo.
    #[allow(clippy::too_many_arguments)]
    pub async fn dav(&self, key: &str, client: &str, vol: usize, method: reqwest::Method, path: &str, headers: reqwest::header::HeaderMap, body: reqwest::Body) -> reqwest::Result<reqwest::Response> {
        let mut rb = self
            .http
            .request(method, format!("{}{path}", self.url(&format!("/devices/{}/dav/{vol}", enc(key)))))
            .query(&[("client", client)])
            .headers(headers)
            .body(body)
            .timeout(Duration::from_secs(24 * 3600));
        if let Some(sess) = &self.session {
            if let Some(t) = sess.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                rb = rb.bearer_auth(t);
            }
        }
        rb.send().await
    }

    pub async fn files(&self, key: &str, client: &str, vol: usize, path: &str) -> anyhow::Result<crate::storage::Listing> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/files", enc(key)))).query(&Self::disk_query(client, vol, path)).timeout(Duration::from_secs(60))).await?;
        Self::decode(r).await
    }

    /// Scarica un file del disco in `dest`. Restituisce i byte scritti.
    pub async fn file_get(&self, key: &str, client: &str, vol: usize, path: &str, dest: &std::path::Path) -> anyhow::Result<u64> {
        self.file_get_with(key, client, vol, path, dest, &|_, _, _| {}).await
    }

    /// Come [`ApiClient::file_get`], con avanzamento. Se la rete cade si
    /// riprende da dove si era arrivati (anche al comando successivo: il
    /// pezzo già scaricato resta in `<nome>.lanusb-part`).
    pub async fn file_get_with(&self, key: &str, client: &str, vol: usize, path: &str, dest: &std::path::Path, progress: Progress<'_>) -> anyhow::Result<u64> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let fname = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let part = dest.with_file_name(format!("{fname}.lanusb-part"));
        let tag_file = dest.with_file_name(format!("{fname}.lanusb-part.etag"));
        let resume = self.has("range").await;
        let mut attempt = 0u32;
        loop {
            let mut have = if resume { tokio::fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0) } else { 0 };
            let tag = tokio::fs::read_to_string(&tag_file).await.unwrap_or_default();
            let mut rb = self.http.get(self.url(&format!("/devices/{}/file", enc(key)))).query(&Self::disk_query(client, vol, path)).timeout(Duration::from_secs(24 * 3600));
            if have > 0 && !tag.is_empty() {
                rb = rb.header(reqwest::header::RANGE, format!("bytes={have}-")).header(reqwest::header::IF_RANGE, tag.trim());
            } else {
                have = 0;
            }
            let r = match self.send(rb).await {
                Ok(r) => r,
                Err(e) if attempt < 5 && (e.is_connect() || e.is_timeout() || e.is_request()) => {
                    attempt += 1;
                    tokio::time::sleep(Duration::from_secs(1 << attempt.min(4))).await;
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let status = r.status();
            if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
                // Pezzo più lungo del file: si ricomincia.
                let _ = tokio::fs::remove_file(&part).await;
                let _ = tokio::fs::remove_file(&tag_file).await;
                attempt += 1;
                if attempt > 5 {
                    bail!("{status}");
                }
                continue;
            }
            if !status.is_success() {
                Self::expect_ok(r).await?;
                unreachable!();
            }
            let partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
            if !partial {
                have = 0;
            }
            let total = if partial {
                r.headers().get(reqwest::header::CONTENT_RANGE).and_then(|v| v.to_str().ok()).and_then(|v| v.rsplit('/').next()).and_then(|v| v.parse().ok()).unwrap_or(0)
            } else {
                r.content_length().unwrap_or(0)
            };
            if let Some(e) = r.headers().get(reqwest::header::ETAG).and_then(|v| v.to_str().ok()) {
                let _ = tokio::fs::write(&tag_file, e).await;
            }
            let mut f = if partial { tokio::fs::OpenOptions::new().append(true).open(&part).await? } else { tokio::fs::File::create(&part).await? };
            let mut n = have;
            let mut st = r.bytes_stream();
            let mut broken = None;
            while let Some(c) = st.next().await {
                match c {
                    Ok(c) => {
                        f.write_all(&c).await?;
                        n += c.len() as u64;
                        progress(n, total.max(n), n);
                    }
                    Err(e) => {
                        broken = Some(e);
                        break;
                    }
                }
            }
            f.flush().await?;
            drop(f);
            if let Some(e) = broken {
                attempt += 1;
                if attempt > 5 || !resume {
                    return Err(e.into());
                }
                tracing::info!("download di {path} interrotto a {n} byte: si riprende");
                tokio::time::sleep(Duration::from_secs(1 << attempt.min(4))).await;
                continue;
            }
            let _ = tokio::fs::remove_file(&tag_file).await;
            tokio::fs::rename(&part, dest).await?;
            return Ok(n);
        }
    }

    /// Byte già arrivati di un caricamento interrotto.
    async fn part_have(&self, key: &str, client: &str, vol: usize, path: &str) -> anyhow::Result<u64> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/file/part", enc(key)))).query(&Self::disk_query(client, vol, path))).await?;
        let v: serde_json::Value = Self::decode(r).await?;
        Ok(v["have"].as_u64().unwrap_or(0))
    }

    /// Carica il file `src` nel disco, in `path` (percorso completo del file).
    pub async fn file_put(&self, key: &str, client: &str, vol: usize, path: &str, src: &std::path::Path) -> anyhow::Result<crate::storage::Entry> {
        self.file_put_with(key, client, vol, path, src, &|_, _, _| {}).await
    }

    /// Come [`ApiClient::file_put`], con avanzamento. Con un principale
    /// 0.3.9 o successivo: a blocchi, compressi con zstd quando conviene, e
    /// ripresi da dove si erano fermati se la rete cade.
    pub async fn file_put_with(&self, key: &str, client: &str, vol: usize, path: &str, src: &std::path::Path, progress: Progress<'_>) -> anyhow::Result<crate::storage::Entry> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let url = self.url(&format!("/devices/{}/file", enc(key)));
        // La data del file resta quella anche sul disco (dalla 0.4.4).
        let mtime = std::fs::metadata(src).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| ("mtime", d.as_secs().to_string()));
        if !self.has("chunks").await {
            let f = tokio::fs::File::open(src).await?;
            let len = f.metadata().await?.len();
            let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(f));
            let r = self.send(self.http.put(&url).query(&Self::disk_query(client, vol, path)).query(&mtime.as_slice()).header(reqwest::header::CONTENT_LENGTH, len).body(body).timeout(Duration::from_secs(24 * 3600))).await?;
            let e: crate::storage::Entry = Self::decode(r).await?;
            progress(len, len, len);
            return Ok(e);
        }
        let mut squeeze = self.has("zstd").await && !crate::transfer::already_compressed(path);
        let mut f = tokio::fs::File::open(src).await?;
        let len = f.metadata().await?.len();
        let mut off = self.part_have(key, client, vol, path).await.unwrap_or(0);
        if off > len {
            off = 0;
        }
        if off > 0 {
            tracing::info!("caricamento di {path}: si riprende da {off} byte");
        }
        let mut wire = 0u64;
        let mut misses = 0;
        let mut attempt = 0u32;
        loop {
            f.seek(std::io::SeekFrom::Start(off)).await?;
            let n = (len - off).min(UPLOAD_CHUNK as u64) as usize;
            let mut buf = vec![0u8; n];
            f.read_exact(&mut buf).await?;
            let done = off + n as u64 == len;
            let (body, zstd) = if squeeze {
                let b = buf.clone();
                match tokio::task::spawn_blocking(move || crate::transfer::squeeze(&b)).await.ok().flatten() {
                    Some(z) => {
                        misses = 0;
                        (z, true)
                    }
                    None => {
                        // Dati che non si comprimono: dopo un po' si smette di provare.
                        misses += 1;
                        squeeze = misses < 3;
                        (buf, false)
                    }
                }
            } else {
                (buf, false)
            };
            let sent = body.len() as u64;
            let mut q = Self::disk_query(client, vol, path).to_vec();
            q.push(("offset", off.to_string()));
            q.push(("size", len.to_string()));
            if done {
                q.push(("done", "true".into()));
                q.extend(mtime.clone());
            }
            let mut rb = self.http.put(&url).query(&q).body(body).timeout(Duration::from_secs(600));
            if zstd {
                rb = rb.header(reqwest::header::CONTENT_ENCODING, "zstd");
            }
            match self.send(rb).await {
                Ok(r) if r.status().is_success() => {
                    let e: crate::storage::Entry = r.json().await?;
                    attempt = 0;
                    off += n as u64;
                    wire += sent;
                    progress(off, len, wire);
                    if done {
                        return Ok(e);
                    }
                }
                Ok(r) if r.status() == reqwest::StatusCode::CONFLICT && attempt < 5 => {
                    // Il server ha un pezzo diverso: si riparte da lì.
                    attempt += 1;
                    off = self.part_have(key, client, vol, path).await.unwrap_or(0).min(len);
                }
                Ok(r) => {
                    Self::expect_ok(r).await?;
                    unreachable!();
                }
                Err(e) if attempt < 5 => {
                    attempt += 1;
                    tracing::info!("caricamento di {path} interrotto ({e}): nuovo tentativo");
                    tokio::time::sleep(Duration::from_secs(1 << attempt.min(4))).await;
                    off = self.part_have(key, client, vol, path).await.unwrap_or(off).min(len);
                }
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub async fn file_delete(&self, key: &str, client: &str, vol: usize, path: &str, recursive: bool) -> anyhow::Result<()> {
        let mut q = Self::disk_query(client, vol, path).to_vec();
        q.push(("recursive", recursive.to_string()));
        Self::expect_ok(self.send(self.http.delete(self.url(&format!("/devices/{}/file", enc(key)))).query(&q)).await?).await
    }

    pub async fn mkdir(&self, key: &str, client: &str, vol: usize, path: &str) -> anyhow::Result<()> {
        Self::expect_ok(self.send(self.http.post(self.url(&format!("/devices/{}/mkdir", enc(key)))).query(&Self::disk_query(client, vol, path))).await?).await
    }

    pub async fn rename(&self, key: &str, client: &str, vol: usize, path: &str, to: &str) -> anyhow::Result<()> {
        let mut q = Self::disk_query(client, vol, path).to_vec();
        q.push(("to", to.to_string()));
        Self::expect_ok(self.send(self.http.post(self.url(&format!("/devices/{}/rename", enc(key)))).query(&q)).await?).await
    }

    /// Rimozione sicura dal principale.
    pub async fn eject(&self, key: &str, client: &str) -> anyhow::Result<()> {
        Self::expect_ok(self.send(self.http.post(self.url(&format!("/devices/{}/eject", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(60))).await?).await
    }

    // ------------------------------------------------- lavori AutoShare

    pub async fn scan(&self, key: &str, client: &str, settings: &lanusb_core::autoshare::scan::ScanSettings) -> anyhow::Result<crate::jobs::JobView> {
        let body = crate::jobs::ScanRequest { client: client.into(), settings: settings.clone() };
        Self::decode(self.send(self.http.post(self.url(&format!("/devices/{}/scan", enc(key)))).json(&body)).await?).await
    }

    pub async fn print(&self, key: &str, client: &str, name: &str, settings: &lanusb_core::autoshare::print::PrintSettings, data: Vec<u8>) -> anyhow::Result<crate::jobs::JobView> {
        let q = crate::server::PrintQuery { client: client.into(), name: name.into(), settings: Some(serde_json::to_string(settings)?) };
        let r = self.http.post(self.url(&format!("/devices/{}/print", enc(key)))).query(&q).body(data).timeout(Duration::from_secs(600));
        Self::decode(self.send(r).await?).await
    }

    pub async fn jobs(&self, key: &str) -> anyhow::Result<Vec<crate::jobs::JobView>> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{}/jobs", enc(key))))).await?).await
    }

    pub async fn job(&self, id: lanusb_core::autoshare::jobs::JobId) -> anyhow::Result<crate::jobs::JobView> {
        Self::decode(self.send(self.http.get(self.url(&format!("/jobs/{}", id.0)))).await?).await
    }

    pub async fn confirm_job(&self, id: lanusb_core::autoshare::jobs::JobId, client: &str) -> anyhow::Result<crate::jobs::JobView> {
        Self::decode(self.send(self.http.post(self.url(&format!("/jobs/{}/confirm", id.0))).query(&[("client", client)])).await?).await
    }

    pub async fn cancel_job(&self, id: lanusb_core::autoshare::jobs::JobId, client: &str) -> anyhow::Result<crate::jobs::JobView> {
        Self::decode(self.send(self.http.delete(self.url(&format!("/jobs/{}", id.0))).query(&[("client", client)])).await?).await
    }

    /// Che cosa sa fare lo scanner (server dalla 0.4.3).
    pub async fn scan_caps(&self, key: &str, client: &str) -> anyhow::Result<lanusb_core::autoshare::scan::ScanCaps> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{}/scan-caps", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(60))).await?).await
    }

    /// Scansione pronta: contenuto e nome del file (uno ZIP per più foto).
    pub async fn job_result(&self, id: lanusb_core::autoshare::jobs::JobId, client: &str) -> anyhow::Result<(Vec<u8>, String)> {
        self.fetch_result(id, client, String::new()).await
    }

    /// Una sola delle foto separate, dalla 1.
    pub async fn job_photo(&self, id: lanusb_core::autoshare::jobs::JobId, client: &str, n: usize) -> anyhow::Result<(Vec<u8>, String)> {
        self.fetch_result(id, client, format!("/{n}")).await
    }

    async fn fetch_result(&self, id: lanusb_core::autoshare::jobs::JobId, client: &str, which: String) -> anyhow::Result<(Vec<u8>, String)> {
        let r = self.send(self.http.get(self.url(&format!("/jobs/{}/result{which}", id.0))).query(&[("client", client)]).timeout(Duration::from_secs(600))).await?;
        if !r.status().is_success() {
            let msg = r.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| lanusb_core::tr!("risultato non disponibile", "result not available").into());
            bail!("{msg}");
        }
        let name = r
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split("filename=\"").nth(1))
            .map(|v| v.trim_end_matches('"').to_string())
            .unwrap_or_else(|| format!("{}.bin", id.0));
        Ok((r.bytes().await?.to_vec(), name))
    }

    // ------------------------------------------- gestione postazioni (sul principale)

    pub async fn clients(&self) -> anyhow::Result<Vec<lanusb_core::identity::ClientRecord>> {
        Self::decode(self.send(self.http.get(self.url("/clients"))).await?).await
    }

    /// Approva; restituisce le postazioni sostituite (stesso nome).
    pub async fn approve_client(&self, q: &str) -> anyhow::Result<Vec<lanusb_core::identity::ClientRecord>> {
        Self::decode(self.send(self.http.post(self.url(&format!("/clients/{}/approve", enc(q))))).await?).await
    }

    /// Telefoni e tablet della pagina web (dalla 0.4).
    pub async fn phones(&self) -> anyhow::Result<Vec<serde_json::Value>> {
        Self::decode(self.send(self.http.get(self.url("/m/devices"))).await?).await
    }

    pub async fn approve_phone(&self, id: &str) -> anyhow::Result<()> {
        Self::status(self.send(self.http.post(self.url(&format!("/m/devices/{}/approve", enc(id))))).await?)
    }

    pub async fn reject_phone(&self, id: &str) -> anyhow::Result<()> {
        Self::status(self.send(self.http.post(self.url(&format!("/m/devices/{}/reject", enc(id))))).await?)
    }

    pub async fn reject_client(&self, q: &str) -> anyhow::Result<()> {
        Self::status(self.send(self.http.post(self.url(&format!("/clients/{}/reject", enc(q))))).await?)
    }

    pub async fn remove_client(&self, q: &str) -> anyhow::Result<()> {
        Self::status(self.send(self.http.delete(self.url(&format!("/clients/{}", enc(q))))).await?)
    }

    pub async fn rename_client(&self, q: &str, name: &str) -> anyhow::Result<()> {
        let body = crate::server::RenameRequest { name: name.into() };
        Self::status(self.send(self.http.post(self.url(&format!("/clients/{}/rename", enc(q)))).json(&body)).await?)
    }

    fn status(r: reqwest::Response) -> anyhow::Result<()> {
        match r.status() {
            s if s.is_success() => Ok(()),
            reqwest::StatusCode::NOT_FOUND => bail!("{}", lanusb_core::tr!("client non trovato", "client not found")),
            reqwest::StatusCode::FORBIDDEN => bail!("{}", lanusb_core::tr!("si può fare solo sul server", "this can only be done on the server")),
            s => bail!("{s}"),
        }
    }

    /// Identità e chiave fissata del principale, per il tunnel USB/IP
    /// cifrato (None senza abbinamento: PC locale o prove).
    pub fn tunnel_peer(&self) -> Option<crate::tunnel::Peer> {
        let s = self.session.as_ref()?;
        let server_key = lanusb_core::identity::public_from_hex(&s.server_key)?;
        Some(crate::tunnel::Peer { identity: s.identity.clone(), server_id: s.server_id.clone(), server_key })
    }

    /// Nome host del server (per collegarsi via USB/IP).
    pub fn host(&self) -> String {
        let rest = self.base.split("://").nth(1).unwrap_or(&self.base);
        let hostport = rest.split('/').next().unwrap_or(rest);
        if let Some(h) = hostport.strip_prefix('[') {
            return h.split(']').next().unwrap_or(h).to_string();
        }
        hostport.rsplit_once(':').map(|(h, _)| h).unwrap_or(hostport).to_string()
    }

    async fn decode<T: DeserializeOwned>(resp: reqwest::Response) -> anyhow::Result<T> {
        let status = resp.status();
        if status.is_success() {
            return Ok(resp.json().await?);
        }
        let msg = resp.json::<ApiError>().await.map(|e| e.error).unwrap_or_else(|_| status.to_string());
        bail!("{msg}")
    }

    fn url(&self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base)
    }

    pub async fn apps(&self, client: &str) -> anyhow::Result<Vec<lanusb_core::shortcuts::RemoteAppOffer>> {
        let r = self.send(self.http.get(self.url("/apps")).query(&[("client", client)])).await?;
        Self::decode(r).await
    }

    /// Icona PNG di un programma offerto (None se il principale non ce l'ha).
    pub async fn app_icon(&self, id: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let r = self.send(self.http.get(self.url(&format!("/apps/{id}/icon")))).await?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            return Ok(None);
        }
        Ok(Some(r.error_for_status()?.bytes().await?.to_vec()))
    }

    pub async fn open_app(&self, id: &str, client: &str) -> anyhow::Result<lanusb_core::apphost::LaunchOutcome> {
        let r = self.send(self.http.post(self.url(&format!("/apps/{id}/open"))).json(&UseRequest { client: client.into(), urgent: false })).await?;
        Self::decode(r).await
    }

    pub async fn update_status(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.send(self.http.get(self.url("/update/status"))).await?).await
    }

    pub async fn update_package(&self, target: lanusb_core::update::PackageTarget) -> anyhow::Result<Vec<u8>> {
        let name = serde_json::to_value(target)?.as_str().unwrap_or_default().to_string();
        // Il pacchetto può essere grande: tempo più lungo.
        let r = self.send(self.http.get(self.url(&format!("/update/package/{name}"))).timeout(Duration::from_secs(900))).await?;
        Ok(r.error_for_status()?.bytes().await?.to_vec())
    }

    pub async fn update_check(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.send(self.http.post(self.url("/update/check")).timeout(Duration::from_secs(900))).await?).await
    }

    pub async fn update_install(&self) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.send(self.http.post(self.url("/update/install"))).await?).await
    }

    pub async fn update_settings(&self, s: &lanusb_core::update::UpdateSettings) -> anyhow::Result<lanusb_core::update::UpdateStatus> {
        Self::decode(self.send(self.http.put(self.url("/update/settings")).json(s)).await?).await
    }

    /// Agente: prossima App remota da aprire (None se nessuna entro 25 s).
    pub async fn agent_next_launch(&self) -> anyhow::Result<Option<(u64, lanusb_core::autoshare::remoteapp::RemoteAppConfig)>> {
        let r = self.send(self.http.get(self.url("/agent/launches")).timeout(Duration::from_secs(40))).await?;
        if r.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        #[derive(serde::Deserialize)]
        struct L {
            id: u64,
            app: lanusb_core::autoshare::remoteapp::RemoteAppConfig,
        }
        let l: L = Self::decode(r).await?;
        Ok(Some((l.id, l.app)))
    }

    /// Gira una richiesta così com'è (interfaccia grafica): `path_and_query`
    /// dopo /api/v1. Tempi lunghi per stampe, scansioni e video.
    /// Inoltra una richiesta della finestra LanUSB al principale. Passano
    /// le intestazioni che servono (tipo, `Range` per riprendere i
    /// download); i caricamenti grandi si comprimono con zstd se il
    /// principale lo accetta e se conviene. Restituisce anche i byte del
    /// corpo davvero spediti.
    pub async fn forward(&self, method: reqwest::Method, path_and_query: &str, headers: &reqwest::header::HeaderMap, body: bytes::Bytes) -> reqwest::Result<(reqwest::Response, usize)> {
        use reqwest::header;
        let long = if path_and_query.contains("/video") { Duration::from_secs(24 * 3600) } else { Duration::from_secs(900) };
        let mut rb = self.http.request(method.clone(), self.url(path_and_query)).timeout(long);
        for h in [header::CONTENT_TYPE, header::RANGE, header::IF_RANGE] {
            if let Some(v) = headers.get(&h) {
                rb = rb.header(h, v);
            }
        }
        let mut sent = body.len();
        if !body.is_empty() {
            let mut body = body;
            if body.len() >= 16 * 1024 && matches!(method, reqwest::Method::PUT | reqwest::Method::POST) && upload_route(path_and_query) && self.has("zstd").await {
                let b = body.clone();
                if let Ok(Some(z)) = tokio::task::spawn_blocking(move || crate::transfer::squeeze(&b)).await {
                    sent = z.len();
                    body = bytes::Bytes::from(z);
                    rb = rb.header(header::CONTENT_ENCODING, "zstd");
                }
            }
            rb = rb.body(body);
        }
        self.send(rb).await.map(|r| (r, sent))
    }

    /// Come [`Self::forward`], per i caricamenti grandi: il corpo passa in
    /// streaming senza essere tenuto in memoria (né copiato per comprimerlo).
    /// Un flusso non si può rispedire: l'accesso si rinnova prima, con una
    /// richiesta leggera. Restituisce anche i byte davvero spediti.
    pub async fn forward_stream<S>(&self, method: reqwest::Method, path_and_query: &str, headers: &reqwest::header::HeaderMap, body: S, len: Option<u64>) -> reqwest::Result<(reqwest::Response, u64)>
    where
        S: futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send + Unpin + 'static,
    {
        use futures_util::StreamExt;
        use reqwest::header;
        use std::sync::atomic::AtomicU64;
        if self.session.is_some() {
            let _ = self.send(self.http.get(self.url("/info")).timeout(Duration::from_secs(20))).await;
        }
        let mut rb = self.http.request(method.clone(), self.url(path_and_query)).timeout(Duration::from_secs(6 * 3600));
        for h in [header::CONTENT_TYPE, header::RANGE, header::IF_RANGE] {
            if let Some(v) = headers.get(&h) {
                rb = rb.header(h, v);
            }
        }
        let sent = Arc::new(AtomicU64::new(0));
        let count = {
            let sent = sent.clone();
            move |r: std::io::Result<bytes::Bytes>| {
                if let Ok(b) = &r {
                    sent.fetch_add(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
                }
                r
            }
        };
        let mut body = body;
        let wants_zstd = matches!(method, reqwest::Method::PUT | reqwest::Method::POST) && upload_route(path_and_query) && self.has("zstd").await;
        // Si guarda l'inizio: se non si comprime (foto, video, archivi), si
        // spedisce così com'è.
        let mut head = bytes::BytesMut::new();
        let mut early: Option<std::io::Result<bytes::Bytes>> = None;
        if wants_zstd {
            while head.len() < crate::transfer::PROBE {
                match body.next().await {
                    Some(Ok(b)) => head.extend_from_slice(&b),
                    // L'errore resta nel flusso: la richiesta fallisce lì.
                    Some(Err(e)) => {
                        early = Some(Err(e));
                        break;
                    }
                    None => break,
                }
            }
        }
        let head = head.freeze();
        let compress = early.is_none() && wants_zstd && crate::transfer::compressible(&head);
        let first = (!head.is_empty()).then(|| Ok(head)).into_iter().chain(early);
        let joined = futures_util::stream::iter(first).chain(body);
        let stream: std::pin::Pin<Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send>> = if compress {
            let enc = async_compression::tokio::bufread::ZstdEncoder::with_quality(tokio_util::io::StreamReader::new(joined), async_compression::Level::Precise(1));
            rb = rb.header(header::CONTENT_ENCODING, "zstd");
            Box::pin(tokio_util::io::ReaderStream::with_capacity(enc, 256 * 1024).map(count))
        } else {
            if let Some(l) = len {
                rb = rb.header(header::CONTENT_LENGTH, l);
            }
            Box::pin(joined.map(count))
        };
        let r = self.send(rb.body(reqwest::Body::wrap_stream(stream))).await?;
        Ok((r, sent.load(std::sync::atomic::Ordering::Relaxed)))
    }

    /// Stato della stampante AutoShare: materiali e avvisi.
    pub async fn printer_supplies(&self, key: &str) -> anyhow::Result<serde_json::Value> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{}/supplies", enc(key))))).await?).await
    }

    // ------------------------------------------------------------ fotocamere

    /// Fotocamera AutoShare: modello e foto sulla scheda.
    pub async fn camera_info(&self, key: &str, client: &str) -> anyhow::Result<crate::camera::CameraInfo> {
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/camera", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(120))).await?;
        Self::decode(r).await
    }

    /// Scarica una foto della fotocamera in `dest` (a pezzi, senza tenerla in
    /// memoria). Restituisce i byte scritti.
    pub async fn camera_get(&self, key: &str, client: &str, path: &str, dest: &std::path::Path) -> anyhow::Result<u64> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let r = self.send(self.http.get(self.url(&format!("/devices/{}/camera/file", enc(key)))).query(&[("client", client), ("path", path)]).timeout(Duration::from_secs(3600))).await?;
        if !r.status().is_success() {
            return Self::decode::<()>(r).await.map(|_| 0);
        }
        let tmp = dest.with_extension("lanusb-part");
        let mut f = tokio::fs::File::create(&tmp).await?;
        let mut n = 0u64;
        let mut body = r.bytes_stream();
        while let Some(b) = body.next().await {
            let b = b?;
            n += b.len() as u64;
            f.write_all(&b).await?;
        }
        f.flush().await?;
        drop(f);
        tokio::fs::rename(&tmp, dest).await?;
        Ok(n)
    }

    /// Impostazioni di scatto della fotocamera.
    pub async fn camera_settings(&self, key: &str, client: &str) -> anyhow::Result<Vec<crate::camera::Setting>> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{}/camera/settings", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(90))).await?).await
    }

    /// Cambia impostazioni di scatto; restituisce quelle nuove.
    pub async fn camera_set_settings(&self, key: &str, client: &str, changes: &std::collections::BTreeMap<String, String>) -> anyhow::Result<Vec<crate::camera::Setting>> {
        Self::decode(self.send(self.http.put(self.url(&format!("/devices/{}/camera/settings", enc(key)))).query(&[("client", client)]).json(changes).timeout(Duration::from_secs(120))).await?).await
    }

    /// Scatta: la foto e il nome che le dà la fotocamera.
    pub async fn camera_capture(&self, key: &str, client: &str) -> anyhow::Result<(bytes::Bytes, String)> {
        let r = self.send(self.http.post(self.url(&format!("/devices/{}/camera/capture", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(120))).await?;
        if !r.status().is_success() {
            return Self::decode::<()>(r).await.map(|_| (bytes::Bytes::new(), String::new()));
        }
        let name = r
            .headers()
            .get(reqwest::header::CONTENT_DISPOSITION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split("filename=\"").nth(1))
            .and_then(|v| v.split('"').next())
            .unwrap_or("foto.jpg")
            .to_string();
        Ok((r.bytes().await?, name))
    }

    /// L'agente chiede la prossima finestra da trasmettere.
    pub async fn agent_next_stream(&self) -> anyhow::Result<Option<crate::server::StreamRequest>> {
        let r = self.send(self.http.get(self.url("/agent/streams")).timeout(Duration::from_secs(40))).await?;
        if r.status() == reqwest::StatusCode::NO_CONTENT {
            return Ok(None);
        }
        Ok(Some(Self::decode(r).await?))
    }

    /// WebSocket verso il principale (`path` dopo /api/v1), con l'accesso
    /// della postazione: si ripresenta se l'accesso è scaduto. La richiesta
    /// passa da reqwest come tutte le altre (dalla 0.4.1: prima tungstenite
    /// apriva una connessione sua, che su alcuni PC Windows restava appesa).
    pub async fn ws_connect(&self, path: &str) -> anyhow::Result<WsStream> {
        use reqwest::header::{CONNECTION, UPGRADE};
        use tokio_tungstenite::tungstenite::{handshake::client::generate_key, protocol::Role};
        // Nessun limite sulla durata (il flusso resta aperto), solo sull'apertura.
        let http = reqwest::Client::builder().default_headers(spoken()).connect_timeout(Duration::from_secs(10)).build()?;
        for attempt in 0..2 {
            let mut rb = http
                .get(self.url(path))
                .header(CONNECTION, "Upgrade")
                .header(UPGRADE, "websocket")
                .header("sec-websocket-version", "13")
                .header("sec-websocket-key", generate_key());
            if let Some(sess) = &self.session {
                if attempt == 1 || sess.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).is_none() {
                    let a = self.authenticate(&sess.identity, &sess.server_id, &sess.server_key).await?;
                    *sess.token.write().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(a.token);
                }
                if let Some(t) = sess.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                    rb = rb.bearer_auth(t);
                }
            }
            let r = match tokio::time::timeout(WS_CONNECT, rb.send()).await {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let e = net_cause(&e);
                    return Err(Unreachable(lanusb_core::tr!(format!("{} non risponde: {e}", self.host_port()), format!("{} does not answer: {e}", self.host_port()))).into());
                }
                Err(_) => {
                    return Err(Unreachable(lanusb_core::tr!(
                        format!("{} non risponde da {} secondi (un antivirus o un firewall può bloccare le connessioni continue sulla porta)", self.host_port(), WS_CONNECT.as_secs()),
                        format!("{} has not answered for {} seconds (an antivirus or firewall may block long-lived connections on the port)", self.host_port(), WS_CONNECT.as_secs())
                    ))
                    .into())
                }
            };
            let status = r.status();
            if status == reqwest::StatusCode::SWITCHING_PROTOCOLS {
                let up = tokio::time::timeout(WS_CONNECT, r.upgrade()).await.map_err(|_| anyhow!(lanusb_core::tr!("il server non ha aperto il collegamento", "the server did not open the connection")))??;
                return Ok(tokio_tungstenite::WebSocketStream::from_raw_socket(up, Role::Client, None).await);
            }
            if status == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 && self.session.is_some() {
                continue;
            }
            let body = r.json::<ApiError>().await.ok().map(|e| e.error);
            bail!("{}", body.unwrap_or_else(|| lanusb_core::tr!(format!("il server ha risposto {status}"), format!("the server answered {status}"))));
        }
        bail!("{}", lanusb_core::tr!("accesso al server non riuscito", "sign-in to the server failed"))
    }

    /// Finestra di un programma dal vivo (immagini e comandi).
    pub async fn view_app(&self, id: &str, client: &str) -> anyhow::Result<WsStream> {
        self.ws_connect(&format!("/apps/{}/view?client={}", enc(id), enc(client))).await
    }

    pub async fn agent_launch_result(&self, id: u64, r: &Result<lanusb_core::apphost::LaunchOutcome, String>) -> anyhow::Result<()> {
        self.send(self.http.post(self.url(&format!("/agent/launches/{id}"))).json(r)).await?.error_for_status()?;
        Ok(())
    }

    /// Differenza tra l'orologio del principale e questo (secondi, positiva
    /// se il principale è avanti) e tempo di risposta in millisecondi.
    pub async fn clock_and_latency(&self) -> anyhow::Result<(Option<i64>, u64)> {
        let t0 = std::time::Instant::now();
        let r = self.send(self.http.get(self.url("/info")).timeout(Duration::from_secs(4))).await?;
        let ms = t0.elapsed().as_millis() as u64;
        let skew = r.headers().get(reqwest::header::DATE).and_then(|v| v.to_str().ok()).and_then(parse_http_date).map(|server| {
            let local = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
            server - local
        });
        Ok((skew, ms))
    }

    pub async fn info(&self) -> anyhow::Result<ServerInfo> {
        Self::decode(self.send(self.http.get(self.url("/info"))).await.with_context(|| lanusb_core::tr!(format!("server {} non raggiungibile", self.base), format!("server {} unreachable", self.base)))?).await
    }

    pub async fn devices(&self) -> anyhow::Result<Vec<DeviceView>> {
        Self::decode(self.send(self.http.get(self.url("/devices"))).await.with_context(|| lanusb_core::tr!(format!("server {} non raggiungibile", self.base), format!("server {} unreachable", self.base)))?).await
    }

    /// Profilo di riconoscimento (JSON libero: il formato può crescere).
    pub async fn profile(&self, key: &str) -> anyhow::Result<serde_json::Value> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{key}/profile")))).await?).await
    }

    pub async fn settings(&self, key: &str) -> anyhow::Result<DeviceSettings> {
        Self::decode(self.send(self.http.get(self.url(&format!("/devices/{key}/settings")))).await?).await
    }

    pub async fn put_settings(&self, key: &str, s: &DeviceSettings) -> anyhow::Result<DeviceView> {
        Self::decode(self.send(self.http.put(self.url(&format!("/devices/{key}/settings"))).json(s)).await?).await
    }

    pub async fn use_device(&self, key: &str, client: &str, urgent: bool) -> anyhow::Result<UseResponse> {
        let body = UseRequest { client: client.into(), urgent };
        Self::decode(self.send(self.http.post(self.url(&format!("/devices/{key}/use"))).json(&body)).await?).await
    }

    pub async fn poll(&self, id: RequestId) -> anyhow::Result<PollResponse> {
        Self::decode(self.send(self.http.get(self.url(&format!("/requests/{}", id.0)))).await?).await
    }

    pub async fn cancel(&self, id: RequestId) -> anyhow::Result<()> {
        self.send(self.http.delete(self.url(&format!("/requests/{}", id.0)))).await?;
        Ok(())
    }

    pub async fn heartbeat(&self, s: SessionId, report: lanusb_core::arbiter::ActivityReport) -> anyhow::Result<HeartbeatResponse> {
        let body = HeartbeatRequest { report };
        Self::decode(self.send(self.http.post(self.url(&format!("/sessions/{}/heartbeat", s.0))).json(&body)).await?).await
    }

    /// Avvenimenti dopo `since` (attesa lunga fino a `wait` secondi).
    pub async fn events(&self, since: u64, wait: u64) -> anyhow::Result<crate::events::EventPage> {
        let req = self.http.get(self.url(&format!("/events?since={since}&wait={wait}&ext=2"))).timeout(Duration::from_secs(wait + 15));
        Self::decode(self.send(req).await?).await
    }

    /// Chiede il pacchetto dei log di tutti i PC. `uploads`: questo PC manda
    /// anche i suoi con [`Self::log_pack_put`].
    pub async fn log_pack_start(&self, client: &str, uploads: bool, send: bool) -> anyhow::Result<String> {
        let r = self.send(self.http.post(self.url("/logs")).json(&serde_json::json!({ "client": client, "uploads": uploads, "send": send }))).await?;
        if matches!(r.status().as_u16(), 404 | 405) {
            anyhow::bail!("{}", lanusb_core::tr!("il server ha una versione precedente alla 0.4.3: aggiornalo", "the server has a version before 0.4.3: update it"));
        }
        let v: serde_json::Value = Self::decode(r).await?;
        Ok(v["id"].as_str().unwrap_or_default().to_string())
    }

    // ------------------------------------------------- invia a un PC

    /// Posta per `me`, aspettando fino a `wait` secondi che ce ne sia.
    pub async fn post_get(&self, me: &str, wait: u64) -> anyhow::Result<crate::post::Mail> {
        let macs = tokio::task::spawn_blocking(crate::lan::macs).await.unwrap_or_default().join(",");
        let r = self.send(self.http.get(self.url("/post")).query(&[("client", me), ("wait", &wait.to_string()), ("macs", &macs)]).timeout(Duration::from_secs(wait + 15))).await?;
        anyhow::ensure!(r.status() != reqwest::StatusCode::NOT_FOUND, "404");
        Self::decode(r).await
    }

    pub async fn post_done(&self, id: &str, me: &str) -> anyhow::Result<()> {
        Self::decode::<serde_json::Value>(self.send(self.http.post(self.url(&format!("/post/{id}/done"))).query(&[("client", me)])).await?).await.map(drop)
    }

    /// Scarica un file della posta in `to`; se la rete cade riprende da dove era.
    pub async fn post_download(&self, id: &str, me: &str, to: &std::path::Path, size: u64) -> anyhow::Result<()> {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let mut tries = 0;
        loop {
            let have = tokio::fs::metadata(to).await.map(|m| m.len()).unwrap_or(0);
            if have == size && (size > 0 || to.exists()) {
                return Ok(());
            }
            let have = if have > size { 0 } else { have };
            let r = async {
                let mut rq = self.http.get(self.url(&format!("/post/{id}/file"))).query(&[("client", me)]);
                if have > 0 {
                    rq = rq.header(reqwest::header::RANGE, format!("bytes={have}-"));
                }
                let r = self.send(rq).await?;
                let part = r.status() == reqwest::StatusCode::PARTIAL_CONTENT;
                anyhow::ensure!(r.status().is_success(), "{}", r.status());
                let mut f = tokio::fs::OpenOptions::new().create(true).write(true).append(part).truncate(!part).open(to).await?;
                let mut s = r.bytes_stream();
                while let Some(b) = tokio::time::timeout(Duration::from_secs(60), s.next()).await? {
                    f.write_all(&b?).await?;
                }
                f.flush().await?;
                Ok::<_, anyhow::Error>(())
            }
            .await;
            if let Err(e) = r {
                tries += 1;
                if tries > 8 {
                    return Err(e);
                }
                tokio::time::sleep(Duration::from_secs(2 * tries)).await;
            }
        }
    }

    /// Manda un testo o un file; `progress` riceve i byte già partiti.
    pub async fn post_send(&self, me: &str, to: &[String], what: Result<&std::path::Path, &str>, progress: impl Fn(u64, u64)) -> anyhow::Result<crate::post::Parcel> {
        use tokio::io::AsyncReadExt;
        let (name, size) = match what {
            Ok(p) => (p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into()), tokio::fs::metadata(p).await?.len()),
            Err(_) => (String::new(), 0),
        };
        let new = crate::post::NewParcel { client: me.into(), to: to.to_vec(), name, size, text: what.err().unwrap_or_default().into() };
        let p: crate::post::Parcel = Self::decode(self.send(self.http.post(self.url("/post")).json(&new)).await?).await?;
        if let Ok(path) = what {
            let mut f = tokio::fs::File::open(path).await?;
            let mut off = 0;
            loop {
                let mut buf = Vec::new();
                (&mut f).take(8 << 20).read_to_end(&mut buf).await?;
                let n = buf.len() as u64;
                Self::decode::<serde_json::Value>(self.send(self.http.put(self.url(&format!("/post/{}", p.id))).query(&[("client", me), ("offset", &off.to_string())]).body(buf).timeout(Duration::from_secs(300))).await?).await?;
                off += n;
                progress(off, size);
                if off >= size || n == 0 {
                    break;
                }
            }
        }
        Ok(p)
    }

    /// Manda un file nella cartella di scambio, a blocchi se il server li
    /// conosce: se la rete cade riprende da dove era. `progress`: byte mandati.
    pub async fn exchange_send(&self, client: &str, batch: &str, name: &str, path: &std::path::Path, chunks: bool, progress: impl Fn(u64)) -> anyhow::Result<()> {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        let total = tokio::fs::metadata(path).await?.len();
        let url = self.url(&format!("/exchange/{}", enc(name)));
        let mut f = tokio::fs::File::open(path).await?;
        if !chunks {
            anyhow::ensure!(total <= crate::exchange::MAX_UPLOAD as u64, "{}", lanusb_core::tr!("file troppo grande (massimo 1 GB): aggiorna il server", "file too large (1 GB at most): update the server"));
            let mut b = Vec::new();
            f.read_to_end(&mut b).await?;
            Self::decode::<serde_json::Value>(self.send(self.http.put(url).query(&[("client", client)]).body(b).timeout(Duration::from_secs(1800))).await?).await?;
            progress(total);
            return Ok(());
        }
        let (mut off, mut tries) = (0u64, 0u32);
        loop {
            f.seek(std::io::SeekFrom::Start(off)).await?;
            let mut buf = Vec::new();
            (&mut f).take(8 << 20).read_to_end(&mut buf).await?;
            let q = [("client", client), ("batch", batch), ("offset", &off.to_string()), ("total", &total.to_string())];
            let r = match self.send(self.http.put(&url).query(&q).body(buf).timeout(Duration::from_secs(180))).await {
                Ok(r) if r.status().is_server_error() && r.status() != reqwest::StatusCode::INSUFFICIENT_STORAGE => Err(anyhow::anyhow!("{}", r.status())),
                // Rifiuti veri (nome, spazio, permessi): inutile riprovare.
                Ok(r) => Ok(Self::decode::<crate::exchange::FileEntry>(r).await?),
                Err(e) => Err(e.into()),
            };
            match r {
                Ok(e) => {
                    // Il server ha più o meno di quanto pensavamo: si segue lui.
                    tries = if e.size > off { 0 } else { tries + 1 };
                    off = e.size;
                    progress(off);
                    if off >= total {
                        return Ok(());
                    }
                }
                Err(e) if tries >= 6 => return Err(e),
                Err(_) => tries += 1,
            }
            anyhow::ensure!(tries <= 6, "{}", lanusb_core::tr!("il server non accetta il file", "the server does not accept the file"));
            if tries > 0 {
                tokio::time::sleep(Duration::from_secs(u64::from(tries))).await;
            }
        }
    }

    // ------------------------------------------------- prova della rete

    pub async fn probe_ping(&self) -> anyhow::Result<()> {
        let r = self.send(self.http.get(self.url("/probe/ping")).timeout(Duration::from_secs(2))).await?;
        anyhow::ensure!(r.status().is_success(), "{}", r.status());
        Ok(())
    }

    pub async fn probe_down(&self) -> anyhow::Result<reqwest::Response> {
        let r = self.send(self.http.get(self.url("/probe/down")).header(reqwest::header::ACCEPT_ENCODING, "identity")).await?;
        anyhow::ensure!(r.status().is_success(), "{}", r.status());
        Ok(r)
    }

    pub async fn probe_up(&self, body: reqwest::Body) -> anyhow::Result<()> {
        let r = self.send(self.http.post(self.url("/probe/up")).header(reqwest::header::CONTENT_TYPE, "image/jpeg").body(body)).await?;
        anyhow::ensure!(r.status().is_success(), "{}", r.status());
        Ok(())
    }

    /// Appunti condivisi: indirizzo del canale cifrato.
    pub async fn clip_addr(&self) -> anyhow::Result<String> {
        let v: serde_json::Value = Self::decode(self.send(self.http.get(self.url("/clip")).timeout(Duration::from_secs(5))).await?).await?;
        let port = v["port"].as_u64().context(lanusb_core::tr!("il server non ha il canale cifrato", "the server has no encrypted channel"))?;
        let host = self.host();
        Ok(if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") })
    }

    /// Schede di rete del server.
    pub async fn wake_info(&self) -> anyhow::Result<Vec<String>> {
        let v: serde_json::Value = Self::decode(self.send(self.http.get(self.url("/wake")).timeout(Duration::from_secs(5))).await?).await?;
        Ok(serde_json::from_value(v["macs"].clone())?)
    }

    /// Come staccare e riattaccare il cavo del dispositivo sul server.
    pub async fn restart(&self, key: &str, client: &str) -> anyhow::Result<String> {
        let r: serde_json::Value = Self::decode(self.send(self.http.post(self.url(&format!("/devices/{}/restart", enc(key)))).query(&[("client", client)]).timeout(Duration::from_secs(60))).await?).await?;
        Ok(r["done"].as_str().unwrap_or_default().to_string())
    }

    /// Stampe tenute sul server, dalla più recente.
    /// Prova di velocità e capacità di un disco: `f` riceve lo stato man mano.
    pub async fn disk_test(&self, key: &str, client: &str, vol: usize, mb: Option<u64>, mut f: impl FnMut(&crate::disktest::Status)) -> anyhow::Result<crate::disktest::Status> {
        let url = self.url(&format!("/devices/{}/storage/test", enc(key)));
        let q = [("client", client.to_string()), ("vol", vol.to_string())];
        let mut s: crate::disktest::Status = Self::decode(self.send(self.http.post(&url).query(&q).json(&serde_json::json!({ "mb": mb }))).await?).await?;
        while s.running {
            f(&s);
            tokio::select! {
                () = tokio::time::sleep(Duration::from_millis(700)) => {}
                // Ctrl+C: il server toglie i suoi file, poi si esce.
                _ = tokio::signal::ctrl_c() => { self.send(self.http.delete(&url).query(&q)).await?; }
            }
            s = Self::decode(self.send(self.http.get(&url).query(&q)).await?).await?;
        }
        Ok(s)
    }

    pub async fn prints(&self) -> anyhow::Result<Vec<crate::reprint::Print>> {
        let r: serde_json::Value = Self::decode(self.send(self.http.get(self.url("/prints"))).await?).await?;
        anyhow::ensure!(r["conf"]["days"] != 0, "{}", lanusb_core::tr!("il server non tiene le stampe: si attiva da «Attività e code» → Ristampa", "the server does not keep the prints: turn it on in “Activity and queues” → Reprint"));
        Ok(serde_json::from_value(r["prints"].clone())?)
    }

    pub async fn reprint(&self, id: uuid::Uuid, client: &str, copies: Option<u32>) -> anyhow::Result<crate::jobs::JobView> {
        Self::decode(self.send(self.http.post(self.url(&format!("/prints/{id}"))).json(&serde_json::json!({ "client": client, "copies": copies }))).await?).await
    }

    /// Console seriale nel terminale, finché la porta resta aperta.
    pub async fn serial(&self, key: &str, client: &str, baud: u32, port: &str) -> anyhow::Result<()> {
        use base64::Engine;
        use std::io::Write;
        let b64 = base64::engine::general_purpose::STANDARD;
        let url = self.url(&format!("/devices/{}/serial", enc(key)));
        let open = self.http.post(&url).query(&[("client", client)]).json(&serde_json::json!({ "baud": baud, "port": port })).timeout(Duration::from_secs(30));
        Self::expect_ok(self.send(open).await?).await?;
        eprintln!("{}", lanusb_core::tr!(format!("Porta aperta a {baud} baud. Ctrl+C per uscire."), format!("Port open at {baud} baud. Ctrl+C to leave.")));
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        std::thread::spawn(move || {
            for l in std::io::stdin().lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    break;
                }
            }
        });
        let write = async {
            while let Some(l) = rx.recv().await {
                let r = self.http.post(format!("{url}/send")).query(&[("client", client)]).json(&serde_json::json!({ "data": b64.encode(l + "\n") })).timeout(Duration::from_secs(15));
                let sent = match self.send(r).await {
                    Ok(r) => Self::expect_ok(r).await,
                    Err(e) => Err(e.into()),
                };
                if let Err(e) = sent {
                    eprintln!("{e}");
                }
            }
            // Finito l'ingresso (una pipe): si continua ad ascoltare.
            std::future::pending::<()>().await
        };
        let read = async {
            let mut seq = 0u64;
            loop {
                let q = self.http.get(&url).query(&[("client", client), ("since", &seq.to_string()), ("wait", "20")]).timeout(Duration::from_secs(35));
                let p: serde_json::Value = Self::decode(self.send(q).await?).await?;
                seq = p["seq"].as_u64().unwrap_or(seq);
                let mut out = std::io::stdout().lock();
                for c in p["chunks"].as_array().into_iter().flatten().filter(|c| c["dir"] == "in") {
                    out.write_all(&b64.decode(c["data"].as_str().unwrap_or_default()).unwrap_or_default())?;
                }
                out.flush()?;
                if p["open"] != true {
                    anyhow::ensure!(p["error"].is_null(), "{}", p["error"].as_str().unwrap_or_default());
                    return Ok(());
                }
            }
        };
        tokio::select! { r = read => r, () = write => Ok(()) }
    }

    pub async fn wake_pc(&self, name: &str) -> anyhow::Result<()> {
        Self::decode::<serde_json::Value>(self.send(self.http.post(self.url("/wake")).json(&serde_json::json!({ "name": name }))).await?).await.map(drop)
    }

    /// Log di questo PC per il pacchetto `id`.
    pub async fn log_pack_put(&self, id: &str, client: &str, logs: &crate::logpack::PcLogs) -> anyhow::Result<()> {
        let req = self.http.post(self.url(&format!("/logs/{id}"))).query(&[("client", client)]).json(logs).timeout(Duration::from_secs(60));
        Self::decode::<serde_json::Value>(self.send(req).await?).await.map(|_| ())
    }

    /// Stato del pacchetto più recente e destinazione degli invii.
    pub async fn log_pack(&self) -> anyhow::Result<serde_json::Value> {
        Self::decode(self.send(self.http.get(self.url("/logs"))).await?).await
    }

    pub async fn log_pack_file(&self, id: &str) -> anyhow::Result<Vec<u8>> {
        let r = self.send(self.http.get(self.url(&format!("/logs/{id}/file")))).await?.error_for_status()?;
        Ok(r.bytes().await?.to_vec())
    }

    /// Destinazione dei pacchetti (solo dal server). Token vuoto: quello che c'è.
    pub async fn log_dest_set(&self, repo: &str, token: &str, auto: crate::logpack::Auto) -> anyhow::Result<serde_json::Value> {
        let body = serde_json::json!({ "repo": repo, "token": token, "auto": auto });
        Self::decode(self.send(self.http.put(self.url("/admin/logs")).json(&body).timeout(Duration::from_secs(60))).await?).await
    }

    pub async fn extend(&self, s: SessionId) -> anyhow::Result<bool> {
        let r: ExtendResponse = Self::decode(self.send(self.http.post(self.url(&format!("/sessions/{}/extend", s.0)))).await?).await?;
        Ok(r.extended)
    }

    pub async fn release(&self, s: SessionId) -> anyhow::Result<()> {
        self.send(self.http.post(self.url(&format!("/sessions/{}/release", s.0)))).await?;
        Ok(())
    }

    pub async fn print_queues(&self) -> anyhow::Result<Vec<String>> {
        Self::decode(self.send(self.http.get(self.url("/print-queues"))).await?).await
    }
}

/// Esegue una scansione dall'invio al file: `confirm` viene chiamata
/// quando tocca a questa postazione e serve posizionare l'originale
/// (restituisce false per annullare); `progress` riceve gli stati.
pub async fn run_scan(
    api: &ApiClient,
    key: &str,
    client: &str,
    settings: &lanusb_core::autoshare::scan::ScanSettings,
    confirm: impl FnMut(&crate::jobs::JobView) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send>>,
    progress: impl FnMut(&crate::jobs::JobView),
) -> anyhow::Result<(Vec<u8>, String)> {
    let job = run_scan_job(api, key, client, settings, confirm, progress).await?;
    api.job_result(job.id, client).await
}

/// Come [`run_scan`], ma si ferma alla scansione finita, senza scaricarla.
pub async fn run_scan_job(
    api: &ApiClient,
    key: &str,
    client: &str,
    settings: &lanusb_core::autoshare::scan::ScanSettings,
    mut confirm: impl FnMut(&crate::jobs::JobView) -> std::pin::Pin<Box<dyn Future<Output = bool> + Send>>,
    mut progress: impl FnMut(&crate::jobs::JobView),
) -> anyhow::Result<crate::jobs::JobView> {
    use lanusb_core::autoshare::jobs::JobState;
    let mut job = api.scan(key, client, settings).await?;
    let id = job.id;
    let mut last = String::new();
    loop {
        let label = serde_json::to_string(&(&job.state, job.position)).unwrap_or_default();
        if label != last {
            progress(&job);
            last = label;
        }
        match &job.state {
            JobState::WaitingConfirm => {
                if !confirm(&job).await {
                    let _ = api.cancel_job(id, client).await;
                    bail!("{}", lanusb_core::tr!("scansione annullata", "scan cancelled"));
                }
                // Se nel frattempo la conferma è scaduta il lavoro è tornato in coda.
                if let Err(e) = api.confirm_job(id, client).await {
                    tracing::debug!("conferma: {e}");
                }
            }
            JobState::Done => return Ok(job),
            JobState::Failed { error } => bail!("{}", lanusb_core::tr!(format!("scansione non riuscita: {error}"), format!("scan failed: {error}"))),
            JobState::Cancelled => bail!("{}", lanusb_core::tr!("scansione annullata", "scan cancelled")),
            JobState::Queued | JobState::Running => tokio::time::sleep(Duration::from_millis(400)).await,
        }
        job = api.job(id).await?;
    }
}

/// Parte di percorso sicura (nomi con spazi o simboli).
fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Trova un dispositivo per chiave, nome o parte del nome.
pub fn find_device<'a>(devices: &'a [DeviceView], query: &str) -> anyhow::Result<&'a DeviceView> {
    if let Some(d) = devices.iter().find(|d| d.key.0 == query || d.busid == query) {
        return Ok(d);
    }
    let q = query.to_lowercase();
    let matches: Vec<&DeviceView> = devices
        .iter()
        .filter(|d| d.name.to_lowercase().contains(&q) || d.description.to_lowercase().contains(&q))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one),
        [] => Err(anyhow!("{}", lanusb_core::tr!(format!("nessun dispositivo corrisponde a «{query}»"), format!("no device matches “{query}”")))),
        many => Err(anyhow!("{}", lanusb_core::tr!(format!("«{query}» corrisponde a più dispositivi: {}",
            many.iter().map(|d| format!("{} ({})", d.name, d.key)).collect::<Vec<_>>().join(", ")), format!("“{query}” matches several devices: {}",
            many.iter().map(|d| format!("{} ({})", d.name, d.key)).collect::<Vec<_>>().join(", "))))),
    }
}

/// Motivo di un collegamento USB/IP non riuscito, senza il comando intero.
fn attach_reason(e: &lanusb_core::backend::BackendError) -> String {
    use lanusb_core::backend::BackendError;
    match e {
        BackendError::Failed { code, stderr, .. } => {
            let why = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" · ");
            // Il server risponde così quando non riesce a prendersi il
            // dispositivo: di solito lo tiene un programma aperto lì.
            if why.to_ascii_lowercase().contains("device busy") {
                return lanusb_core::tr!(
                    "occupato sul server: chiudi lì i programmi che lo usano (es. Epson Scan) oppure stacca e riattacca il cavo USB",
                    "busy on the server: close the programs using it there (e.g. Epson Scan) or unplug and replug its USB cable"
                )
                .to_string();
            }
            match (why.is_empty(), code) {
                (false, _) => format!("usbip: {why}"),
                (true, Some(c)) => lanusb_core::tr!(format!("usbip non riuscito (codice {c}), nessun messaggio"), format!("usbip failed (code {c}), no message")),
                (true, None) => lanusb_core::tr!("usbip non riuscito, nessun messaggio", "usbip failed, no message").to_string(),
            }
        }
        e => e.to_string(),
    }
}

/// Eventi del ciclo d'uso, per riga di comando, notifiche e interfaccia.
#[derive(Debug, Clone, PartialEq)]
pub enum UseEvent {
    Waiting { position: usize, holder: Option<String> },
    Granted,
    Attached { port: u32 },
    /// Il server è questo stesso PC: il dispositivo torna a Windows,
    /// niente USB/IP.
    Local,
    AttachRetry { attempt: u32, error: String },
    /// `session` serve ai pulsanti della notifica (cedi ora, proroga).
    HandoffRequested { to: String, remaining: Dur, can_extend: bool, extension: Dur, session: SessionId },
    HandoffCleared,
    /// Stampanti 3D, laser, CNC: porte seriali comparse su questo PC.
    SerialPorts { ports: Vec<String> },
    /// Dati che passano adesso verso il dispositivo (byte al secondo); zero
    /// quando è fermo. Serve all'interfaccia: rilasciandolo a metà lavoro
    /// avvisa, da fermo no.
    Flow { per_sec: u64 },
}

/// Dati nel tunnel negli ultimi 60 secondi: il dispositivo è «in uso»; per
/// stampanti, scanner e lavori lunghi (G-code verso la stampante 3D o il
/// laser) c'è un «lavoro in corso» da non interrompere.
pub struct TrafficProbe {
    traffic: Arc<crate::tunnel::Traffic>,
    usage: lanusb_core::special::Usage,
    kind: DeviceKind,
    samples: std::collections::VecDeque<(std::time::Instant, u64)>,
}

impl TrafficProbe {
    pub const WINDOW: Duration = Duration::from_secs(60);
    /// Sotto questa soglia è solo rumore di fondo (richieste in attesa).
    pub const MIN_BYTES: u64 = 512;

    /// Stampanti, dischi e simili: il driver chiede lo stato di continuo anche
    /// da fermo (qualche decina di kB al minuto); un lavoro vero ne muove molti di più.
    pub const MIN_BYTES_POLLED: u64 = 128 * 1024;

    pub fn new(traffic: Arc<crate::tunnel::Traffic>, usage: lanusb_core::special::Usage, kind: DeviceKind) -> Self {
        Self { traffic, usage, kind, samples: Default::default() }
    }

    fn min_bytes(&self) -> u64 {
        if self.usage != lanusb_core::special::Usage::Standard || self.kind == DeviceKind::Input {
            Self::MIN_BYTES
        } else {
            Self::MIN_BYTES_POLLED
        }
    }

    fn sample_at(&mut self, now: std::time::Instant) -> lanusb_core::probe::ProbeSample {
        let total = self.traffic.total();
        self.samples.push_back((now, total));
        while self.samples.len() > 1 && self.samples.front().is_some_and(|(t, _)| now.duration_since(*t) > Self::WINDOW) {
            self.samples.pop_front();
        }
        let moved = total - self.samples.front().map(|(_, b)| *b).unwrap_or(total);
        if moved < self.min_bytes() {
            return Default::default();
        }
        let busy = (self.usage.traffic_is_job() || matches!(self.kind, DeviceKind::Printer | DeviceKind::Scanner)).then(|| lanusb_core::tr!("lavoro in corso (passano dati)", "job in progress (data flowing)").to_string());
        lanusb_core::probe::ProbeSample { busy, active: true }
    }
}

impl lanusb_core::probe::ActivityProbe for TrafficProbe {
    fn sample(&mut self) -> lanusb_core::probe::ProbeSample {
        self.sample_at(std::time::Instant::now())
    }
}

/// Quanti dati passano adesso (media degli ultimi secondi), senza contare le
/// domande che il driver fa di continuo a un dispositivo fermo.
pub struct FlowMeter {
    traffic: Arc<crate::tunnel::Traffic>,
    /// Sotto questi byte al secondo il dispositivo è fermo; `None` = non si
    /// può dire (volanti, controller e tastiere parlano sempre).
    floor: Option<u64>,
    samples: std::collections::VecDeque<(std::time::Instant, u64)>,
    last: u64,
}

impl FlowMeter {
    pub const WINDOW: Duration = Duration::from_secs(10);

    pub fn new(traffic: Arc<crate::tunnel::Traffic>, usage: lanusb_core::special::Usage, kind: DeviceKind) -> Self {
        use lanusb_core::special::Usage;
        let floor = match (usage, kind) {
            (Usage::Gaming, _) | (_, DeviceKind::Input) => None,
            (Usage::LongJobs, _) => Some(1024),
            _ => Some(16 * 1024),
        };
        Self { traffic, floor, samples: Default::default(), last: 0 }
    }

    /// Il valore nuovo, solo se è cambiato.
    fn step(&mut self, now: std::time::Instant) -> Option<u64> {
        let floor = self.floor?;
        let total = self.traffic.total();
        while self.samples.front().is_some_and(|(t, _)| now.duration_since(*t) > Self::WINDOW) {
            self.samples.pop_front();
        }
        let v = self.samples.front().map_or(0, |(t, b)| ((total - b) as f64 / now.duration_since(*t).as_secs_f64().max(1.0)) as u64);
        self.samples.push_back((now, total));
        let v = if v < floor { 0 } else { v };
        (v != std::mem::replace(&mut self.last, v)).then_some(v)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum UseEnd {
    /// L'utente ha chiuso o rilasciato.
    Released,
    /// Il server ha passato il dispositivo ad altri.
    Revoked(RevokeReason),
    /// Il server non riconosce più la sessione (es. riavviato).
    Lost,
}

pub struct UseOptions {
    pub client_name: String,
    pub urgent: bool,
    pub poll_every: Duration,
    pub heartbeat_every: Duration,
    pub attach_attempts: u32,
}

impl Default for UseOptions {
    fn default() -> Self {
        Self {
            client_name: default_client_name(),
            urgent: false,
            poll_every: Duration::from_secs(1),
            heartbeat_every: Duration::from_secs(2),
            attach_attempts: 8,
        }
    }
}

pub fn default_client_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "client".into())
}

/// Usa un dispositivo in USB fisico (o in prestito, se è in AutoShare)
/// finché `stop` non termina o il server non lo passa ad altri.
pub async fn run_use(
    api: &ApiClient,
    device: &DeviceView,
    opts: &UseOptions,
    backend: Arc<dyn ClientBackend>,
    mut probes: ProbeSet,
    mut on_event: impl FnMut(UseEvent),
    stop: impl Future<Output = ()>,
) -> anyhow::Result<UseEnd> {
    tokio::pin!(stop);
    let key = device.key.0.clone();
    let host = api.host();

    // 1. Richiesta e attesa del turno.
    let (session, busid, tunnel_port, local) = match api.use_device(&key, &opts.client_name, opts.urgent).await? {
        UseResponse::AlreadyHolding { session, busid, tunnel_port, local, .. } => (session, busid, tunnel_port, local),
        UseResponse::Queued { request_id } => {
            let mut last: Option<(usize, Option<String>)> = None;
            loop {
                let r = tokio::select! {
                    r = api.poll(request_id) => r?,
                    _ = &mut stop => {
                        api.cancel(request_id).await.ok();
                        return Ok(UseEnd::Released);
                    }
                };
                match r.status {
                    PollStatus::Granted { session } => break (session, r.busid.unwrap_or_else(|| device.busid.clone()), r.tunnel_port, r.local),
                    PollStatus::Waiting { position, holder } => {
                        let now = (position, holder);
                        if last.as_ref() != Some(&now) {
                            on_event(UseEvent::Waiting { position: now.0, holder: now.1.clone() });
                            last = Some(now);
                        }
                    }
                    PollStatus::Unknown => return Ok(UseEnd::Lost),
                }
                tokio::select! {
                    _ = tokio::time::sleep(opts.poll_every) => {}
                    _ = &mut stop => {
                        api.cancel(request_id).await.ok();
                        return Ok(UseEnd::Released);
                    }
                }
            }
        }
    };
    on_event(UseEvent::Granted);

    // Il server è questo PC: lo sgancia da usbipd (USB fisico) e Windows
    // lo usa con il suo driver; qui restano solo i segni di vita.
    if local {
        on_event(UseEvent::Local);
    }

    // 2. Collegamento USB/IP (chi l'aveva prima potrebbe non aver ancora
    //    scollegato: si riprova per qualche secondo).
    //    Con un principale abbinato che lo offre si passa dal tunnel
    //    cifrato: `usbip` si collega a una porta locale.
    let peer = tunnel_port.and_then(|_| api.tunnel_peer());
    let mut endpoint: Option<crate::tunnel::LocalEndpoint> = None;
    // Il traffico nel tunnel dice se si sta lavorando. Fino alla 0.4.2 si
    // guardava solo per gaming e lavori lunghi: una stampante in USB fisico
    // risultava ferma anche mentre stampava e veniva tolta dopo 10 minuti.
    let traffic = peer.is_some().then(|| Arc::new(crate::tunnel::Traffic::default()));
    if let Some(t) = &traffic {
        probes.push(TrafficProbe::new(t.clone(), device.usage, device.kind));
    }
    let mut flow = traffic.as_ref().map(|t| FlowMeter::new(t.clone(), device.usage, device.kind));
    // Segni di vita per tutto il collegamento, a parte: su Windows il primo
    // collegamento di una stampante (installazione del driver) o un tunnel
    // lento possono durare più del limite del server (15 s). Senza, il server
    // toglieva il dispositivo a metà e i tentativi successivi venivano
    // rifiutati con «non è assegnato».
    let lost: Arc<std::sync::Mutex<Option<UseEnd>>> = Arc::default();
    let keeper = (!local).then(|| {
        let (api, lost, every) = (api.clone(), lost.clone(), opts.heartbeat_every);
        AbortOnDrop(tokio::spawn(async move {
            loop {
                match api.heartbeat(session, Default::default()).await {
                    Ok(r) => {
                        let end = match r.status {
                            HeartbeatStatus::Revoked { reason } => Some(UseEnd::Revoked(reason)),
                            HeartbeatStatus::Unknown => Some(UseEnd::Lost),
                            HeartbeatStatus::Holding { .. } => None,
                        };
                        if end.is_some() {
                            *lost.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = end;
                            return;
                        }
                    }
                    Err(e) => tracing::warn!("segno di vita durante il collegamento non riuscito: {e:#}"),
                }
                tokio::time::sleep(every).await;
            }
        }))
    });
    let lost_now = || lost.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    let mut port = None;
    for attempt in 1..=opts.attach_attempts {
        if local {
            break;
        }
        if lost_now().is_some() {
            break;
        }
        let target = match (&peer, tunnel_port) {
            (Some(peer), Some(tp)) => {
                if endpoint.is_none() {
                    let addr = if host.contains(':') { format!("[{host}]:{tp}") } else { format!("{host}:{tp}") };
                    match crate::tunnel::LocalEndpoint::open(peer.clone(), addr, session, busid.clone(), traffic.clone()).await {
                        Ok(ep) => endpoint = Some(ep),
                        Err(e) => {
                            if lost_now().is_some() {
                                break;
                            }
                            on_event(UseEvent::AttachRetry { attempt, error: format!("{e:#}") });
                            tokio::time::sleep(Duration::from_secs(1)).await;
                            continue;
                        }
                    }
                }
                ("127.0.0.1".to_string(), endpoint.as_ref().map(|e| e.port).unwrap_or(lanusb_core::USBIP_PORT))
            }
            _ => (host.clone(), lanusb_core::USBIP_PORT),
        };
        let (b, id) = (backend.clone(), busid.clone());
        let mut job = tokio::task::spawn_blocking(move || b.attach(&target.0, target.1, &id));
        // «Rilascia» premuto mentre si collega: si smette subito. Prima si
        // finivano tutti i tentativi e il dispositivo restava occupato (e
        // quello scelto dopo non si collegava) anche per mezzo minuto.
        let attached = tokio::select! {
            r = &mut job => r?,
            _ = &mut stop => {
                drop(endpoint.take());
                api.release(session).await.ok();
                if let Ok(Ok(Ok(p))) = tokio::time::timeout(Duration::from_secs(8), job).await {
                    let b = backend.clone();
                    let _ = tokio::task::spawn_blocking(move || b.detach(p.port)).await;
                }
                return Ok(UseEnd::Released);
            }
        };
        match attached {
            Ok(p) => {
                port = Some(p.port);
                on_event(UseEvent::Attached { port: p.port });
                if is_serial(device) {
                    if let (Some(vid), Some(pid)) = (device.vid, device.pid) {
                        let ports = tokio::task::spawn_blocking(move || crate::serial::find_ports(vid, pid, Duration::from_secs(15))).await.unwrap_or_default();
                        if !ports.is_empty() {
                            on_event(UseEvent::SerialPorts { ports });
                        }
                    }
                }
                break;
            }
            Err(e) => {
                // Il tunnel si riapre al prossimo tentativo (permesso nuovo).
                endpoint = None;
                if lost_now().is_some() {
                    break;
                }
                // Il comando intero finisce nel registro; nella scheda della
                // finestra (tre righe) il motivo, che prima restava tagliato.
                tracing::warn!("collegamento {busid}, tentativo {attempt}: {e}");
                on_event(UseEvent::AttachRetry { attempt, error: attach_reason(&e) });
                // Dopo un collegamento caduto il server reimposta il
                // dispositivo (una webcam ci mette qualche secondo): si
                // lascia sempre un po' più di tempo.
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(u64::from(attempt.clamp(1, 4)))) => {}
                    _ = &mut stop => {
                        api.release(session).await.ok();
                        return Ok(UseEnd::Released);
                    }
                }
            }
        }
    }
    drop(keeper);
    if port.is_none() && !local {
        // Il server l'ha tolto (o non conosce più la sessione) durante il
        // collegamento: si finisce qui, senza altri tentativi inutili.
        if let Some(end) = lost_now() {
            drop(endpoint);
            return Ok(end);
        }
        api.release(session).await.ok();
        bail!("{}", lanusb_core::tr!(format!("collegamento USB/IP a {host} ({busid}) non riuscito"), format!("USB/IP connection to {host} ({busid}) failed")));
    }

    // 3. Segni di vita con lo stato di lavoro, fino a fine uso.
    let mut handoff_shown = false;
    let end = loop {
        let report = probes.report();
        if let Some(per_sec) = flow.as_mut().and_then(|f| f.step(std::time::Instant::now())) {
            on_event(UseEvent::Flow { per_sec });
        }
        match api.heartbeat(session, report).await {
            Ok(r) => match r.status {
                HeartbeatStatus::Holding { handoff: Some(h), .. } => {
                    if !handoff_shown {
                        on_event(UseEvent::HandoffRequested { to: h.to, remaining: h.remaining, can_extend: h.can_extend, extension: h.extension, session });
                        handoff_shown = true;
                    }
                }
                HeartbeatStatus::Holding { handoff: None, .. } => {
                    if handoff_shown {
                        on_event(UseEvent::HandoffCleared);
                        handoff_shown = false;
                    }
                }
                HeartbeatStatus::Revoked { reason } => break UseEnd::Revoked(reason),
                HeartbeatStatus::Unknown => break UseEnd::Lost,
            },
            Err(e) => tracing::warn!("segno di vita non riuscito: {e:#}"),
        }
        tokio::select! {
            _ = tokio::time::sleep(opts.heartbeat_every) => {}
            _ = &mut stop => {
                break UseEnd::Released;
            }
        }
    };

    // 4. Scollega e rilascia. Chiavette e dischi: prima la rimozione
    //    sicura, così nessun file resta a metà.
    if device.kind == lanusb_core::model::DeviceKind::Storage {
        let id = crate::storage::Ident { busid: None, vid: device.vid, pid: device.pid, serial: device.serial.clone() };
        match tokio::task::spawn_blocking(move || crate::storage::eject(&id, false)).await? {
            Ok(done) => tracing::info!("disco smontato prima di scollegarlo: {done}"),
            Err(e) => tracing::warn!("rimozione sicura non riuscita prima di scollegare: {e}"),
        }
    }
    if let Some(port) = port {
        let b = backend.clone();
        // Con un tempo massimo: il server lo stacca comunque al rilascio.
        match tokio::time::timeout(Duration::from_secs(8), tokio::task::spawn_blocking(move || b.detach(port))).await {
            Ok(Ok(Err(e))) => tracing::warn!("scollegamento non riuscito: {e}"),
            Err(_) => tracing::warn!("scollegamento della porta {port} oltre 8 s: si rilascia lo stesso"),
            _ => {}
        }
    }
    drop(endpoint);
    if end == UseEnd::Released {
        api.release(session).await.ok();
    }
    Ok(end)
}

/// Chiude il compito quando esce di scena (anche su `return` anticipato o `?`).
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Scheda con porta seriale (stampante 3D, laser, CNC).
fn is_serial(d: &DeviceView) -> bool {
    use lanusb_core::special::Special;
    matches!(d.special, Some(Special::Serial | Special::Printer3d | Special::Laser | Special::Cnc | Special::Radio))
}

/// Il dispositivo si usa senza collegamento USB (AutoShare)?
pub fn shared_usage_hint(d: &DeviceView, server_host: &str) -> Option<String> {
    if d.mode != Mode::AutoShare {
        return None;
    }
    Some(match (d.kind, &d.printer_queue) {
        (DeviceKind::Printer, Some(q)) => lanusb_core::tr!(format!(
            "{} è in AutoShare: stampa sulla stampante di rete \\\\{server_host}\\{q} (Windows) o sulla coda IPP del server (Mac). Per manutenzione usa --borrow.",
            d.name
        ), format!(
            "{} is in AutoShare: print to the network printer \\\\{server_host}\\{q} (Windows) or to the server's IPP queue (Mac). For maintenance use --borrow.",
            d.name
        )),
        _ => lanusb_core::tr!(format!("{} è in AutoShare. Per collegarlo in USB fisico temporaneamente usa --borrow.", d.name), format!("{} is in AutoShare. To attach it as physical USB temporarily use --borrow.", d.name)),
    })
}

/// Data HTTP ("Tue, 09 Dec 2026 07:12:00 GMT") in secondi dal 1970.
pub fn parse_http_date(s: &str) -> Option<i64> {
    let p: Vec<&str> = s.split_whitespace().collect();
    if p.len() != 6 || p[5] != "GMT" {
        return None;
    }
    let day: i64 = p[1].parse().ok()?;
    let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == p[2])? as i64 + 1;
    let year: i64 = p[3].parse().ok()?;
    let hms: Vec<i64> = p[4].split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    if hms.len() != 3 {
        return None;
    }
    // Giorni dal 1970 (algoritmo dei giorni civili).
    let (y, m) = if month <= 2 { (year - 1, month + 9) } else { (year, month - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hms[0] * 3600 + hms[1] * 60 + hms[2])
}

/// Caricamenti che vale la pena comprimere: file del disco, cartelle di
/// scambio, stampe e invii Bluetooth, quando il nome non dice già che il
/// contenuto è compresso.
fn upload_route(pq: &str) -> bool {
    let (path, query) = pq.split_once('?').unwrap_or((pq, ""));
    let routed = path.ends_with("/file") || path.contains("/exchange/") || path.ends_with("/print") || path.ends_with("/bluetooth/send");
    if !routed {
        return false;
    }
    let name = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "path" || *k == "name")
        .map(|(_, v)| v.to_string())
        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or("").to_string());
    !crate::transfer::already_compressed(&name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_marks_jobs_and_play() {
        use lanusb_core::special::Usage;
        let t0 = std::time::Instant::now();
        let traffic = Arc::new(crate::tunnel::Traffic::default());
        let mut job = TrafficProbe::new(traffic.clone(), Usage::LongJobs, DeviceKind::Other);
        let mut pad = TrafficProbe::new(traffic.clone(), Usage::Gaming, DeviceKind::Input);
        assert_eq!(job.sample_at(t0), Default::default());
        pad.sample_at(t0);
        // Poco traffico: solo rumore.
        traffic.add(100);
        assert_eq!(job.sample_at(t0 + Duration::from_secs(5)), Default::default());
        // G-code che scorre: lavoro in corso; per un controller solo «in uso».
        traffic.add(4000);
        let s = job.sample_at(t0 + Duration::from_secs(10));
        assert!(s.active && s.busy.is_some());
        let s = pad.sample_at(t0 + Duration::from_secs(10));
        assert!(s.active && s.busy.is_none());
        // Più di un minuto fermo: di nuovo inattivo.
        job.sample_at(t0 + Duration::from_secs(50));
        assert_eq!(job.sample_at(t0 + Duration::from_secs(80)), Default::default());
    }

    #[test]
    fn flow_tells_work_from_idle() {
        use lanusb_core::special::Usage;
        let t0 = std::time::Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let traffic = Arc::new(crate::tunnel::Traffic::default());
        let mut p = FlowMeter::new(traffic.clone(), Usage::Standard, DeviceKind::Printer);
        assert_eq!(p.step(at(0)), None);
        // Il driver chiede lo stato: ferma.
        traffic.add(3000);
        assert_eq!(p.step(at(2)), None);
        // Arriva una foto.
        traffic.add(8_000_000);
        assert!(p.step(at(4)).is_some_and(|v| v > 1_000_000));
        // Finita: dopo pochi secondi torna ferma, e lo dice una volta sola.
        assert!((1..=8).filter_map(|i| p.step(at(4 + i * 2))).last() == Some(0));
        assert_eq!(p.step(at(24)), None);
        // Un volante parla sempre: non si può dire se lavora.
        let mut w = FlowMeter::new(traffic.clone(), Usage::Gaming, DeviceKind::Input);
        w.step(at(0));
        traffic.add(8_000_000);
        assert_eq!(w.step(at(2)), None);
    }

    #[test]
    fn printing_over_usb_is_a_job() {
        let t0 = std::time::Instant::now();
        let traffic = Arc::new(crate::tunnel::Traffic::default());
        let mut p = TrafficProbe::new(traffic.clone(), lanusb_core::special::Usage::Standard, DeviceKind::Printer);
        p.sample_at(t0);
        // Il driver che chiede lo stato ogni secondo non è una stampa.
        traffic.add(30_000);
        assert_eq!(p.sample_at(t0 + Duration::from_secs(50)), Default::default());
        // Una foto sì.
        traffic.add(8_000_000);
        let s = p.sample_at(t0 + Duration::from_secs(52));
        assert!(s.active && s.busy.is_some());
    }

    #[test]
    fn http_dates() {
        assert_eq!(parse_http_date("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
        assert_eq!(parse_http_date("Wed, 09 Dec 2026 07:12:00 GMT"), Some(1_796_800_320));
        assert_eq!(parse_http_date("Sun, 29 Feb 2004 12:00:01 GMT"), Some(1_078_056_001));
        assert_eq!(parse_http_date("ieri"), None);
    }

    #[test]
    fn server_address_forms() {
        assert_eq!(ApiClient::new("pc-stampa").unwrap().base, "http://pc-stampa:7340");
        assert_eq!(ApiClient::new("192.168.1.10:8000").unwrap().base, "http://192.168.1.10:8000");
        assert_eq!(ApiClient::new("http://x:1/").unwrap().base, "http://x:1");
        assert_eq!(ApiClient::new("pc-stampa").unwrap().host(), "pc-stampa");
        assert_eq!(ApiClient::new("http://[fe80::1]:7340").unwrap().host(), "fe80::1");
    }
}
