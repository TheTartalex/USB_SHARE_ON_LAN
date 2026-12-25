//! **App remota dal vivo**: la finestra di un programma del principale
//! arriva alle postazioni come una sequenza di immagini JPEG, e mouse e
//! tastiera della postazione tornano al programma.
//!
//! ```text
//! postazione (finestra LanUSB) ──WS──▶ servizio del principale ◀──WS── agente (sessione utente)
//!        immagini ◀───────────────────── hub ◀───────────────── cattura della finestra
//!        mouse/tastiera ────────────────▶ hub ─────────────────▶ input al programma
//! ```
//!
//! Su Windows il servizio gira come SYSTEM, senza schermo: cattura e input
//! li fa l'agente nella sessione dell'utente collegato, che si aggancia al
//! servizio su 127.0.0.1. Su Debian (e nelle prove) il servizio lo fa da sé.
//!
//! Più postazioni possono guardare lo stesso programma; **una alla volta lo
//! comanda**. Il comando passa a chi lo chiede quando chi lo ha è fermo da
//! qualche secondo, o quando lo lascia.

use bytes::Bytes;
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};

#[cfg(target_os = "linux")]
mod x11;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod win;

// ------------------------------------------------------------ protocollo

/// Dalla postazione. Coordinate normalizzate sulla finestra (0..1), così
/// non contano risoluzione né scala dello schermo di chi guarda.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ViewerMsg {
    Move { x: f64, y: f64 },
    /// `b`: 0 sinistro, 1 centrale, 2 destro (come nel browser).
    Down { b: u8, x: f64, y: f64 },
    Up { b: u8, x: f64, y: f64 },
    /// `dy` > 0: rotella verso di sé (giù), in scatti.
    Wheel { dy: f64, x: f64, y: f64 },
    /// Tasto fisico (KeyboardEvent.code: "Enter", "KeyC", "ShiftLeft"...).
    Key { code: String, down: bool },
    /// Caratteri scritti (lettere, accenti, simboli già composti).
    Text { text: String },
    /// Chiede il comando.
    Take,
    /// Lascia il comando.
    Release,
    /// Chiude la finestra (la X della finestra flottante sulla postazione).
    Close,
    /// Chiede immagini complete di tutte le finestre (chi arriva dopo, chi
    /// ne ha perse). Dalla 0.3.9.
    Refresh,
    /// Dal servizio alla cattura: tutti quelli che guardano sanno
    /// ricomporre le zone cambiate (vedi [`tag_patch`]).
    Patches { on: bool },
}

impl ViewerMsg {
    fn is_input(&self) -> bool {
        !matches!(self, ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Refresh | ViewerMsg::Patches { .. })
    }
}

/// Messaggio della postazione con la finestra a cui è diretto (None = la
/// finestra principale, come nelle versioni con una finestra sola).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Input {
    #[serde(flatten)]
    pub msg: ViewerMsg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub win: Option<u64>,
}

impl From<ViewerMsg> for Input {
    fn from(msg: ViewerMsg) -> Self {
        Self { msg, win: None }
    }
}

/// Una finestra del programma sul principale. Le finestre con la barra del
/// titolo diventano finestre flottanti sulla postazione; menu, tendine e
/// suggerimenti (`overlay`) si disegnano sopra la finestra `parent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteWindow {
    pub id: u64,
    pub title: String,
    /// Posizione sullo schermo del principale (pixel veri).
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default)]
    pub overlay: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
}

/// Immagine di una finestra: con più finestre i primi 8 byte sono il suo
/// numero (big endian); un JPEG puro (FF D8...) è la finestra principale.
pub fn tag_frame(id: u64, jpeg: &[u8]) -> Bytes {
    if id == 0 {
        return Bytes::copy_from_slice(jpeg);
    }
    let mut v = Vec::with_capacity(8 + jpeg.len());
    v.extend_from_slice(&id.to_be_bytes());
    v.extend_from_slice(jpeg);
    Bytes::from(v)
}

/// Segna nel numero di finestra una zona cambiata invece di un'immagine
/// intera (i numeri veri delle finestre non arrivano mai a questo bit).
pub const PATCH_BIT: u64 = 1 << 63;

/// Zona cambiata di una finestra (dalla 0.3.9): numero con [`PATCH_BIT`],
/// posizione x e y (u16 big endian) e il JPEG della sola zona, da
/// disegnare sopra l'immagine che il client ha già.
pub fn tag_patch(id: u64, x: u16, y: u16, jpeg: &[u8]) -> Bytes {
    let mut v = Vec::with_capacity(12 + jpeg.len());
    v.extend_from_slice(&(id | PATCH_BIT).to_be_bytes());
    v.extend_from_slice(&x.to_be_bytes());
    v.extend_from_slice(&y.to_be_bytes());
    v.extend_from_slice(jpeg);
    Bytes::from(v)
}

/// È una zona ([`tag_patch`]) e non un'immagine intera?
pub fn is_patch(b: &[u8]) -> bool {
    b.len() >= 12 && !(b[0] == 0xFF && b[1] == 0xD8) && b[0] & 0x80 != 0
}

/// Numero della finestra di un'immagine (0 = principale) e JPEG. Per una
/// zona: il numero senza [`PATCH_BIT`] e il JPEG dopo la posizione.
pub fn split_frame(b: &[u8]) -> (u64, &[u8]) {
    if is_patch(b) {
        (u64::from_be_bytes(b[..8].try_into().unwrap()) & !PATCH_BIT, &b[12..])
    } else if b.len() >= 8 && !(b[0] == 0xFF && b[1] == 0xD8) {
        (u64::from_be_bytes(b[..8].try_into().unwrap()), &b[8..])
    } else {
        (0, b)
    }
}

/// Immagine per un client che conosce una finestra sola (0.3.4 e prima):
/// solo la principale, come JPEG puro.
pub fn legacy_frame(f: &Bytes, main: u64) -> Option<Bytes> {
    if is_patch(f) {
        return None;
    }
    match split_frame(f) {
        (0, _) => Some(f.clone()),
        (id, _) if id == main => Some(f.slice(8..)),
        _ => None,
    }
}

/// Dall'agente al servizio (oltre alle immagini, mandate come binario).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum HostMsg {
    Window { title: String, w: u32, h: u32 },
    /// Tutte le finestre del programma (la prima è quella in primo piano).
    Windows { list: Vec<RemoteWindow> },
    Error { msg: String },
    /// Avviso che non ferma la trasmissione (es. "schermo virtuale non
    /// installato: il programma resta visibile sul principale").
    Notice { msg: String },
}

/// Stato della cattura sul principale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum HostStatus {
    Starting,
    Running,
    Failed { msg: String },
}

/// Dal servizio alla postazione (oltre alle immagini).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ServerMsg {
    State {
        /// Nome della postazione che comanda.
        controller: Option<String>,
        /// Comanda chi riceve il messaggio.
        you: bool,
        viewers: Vec<String>,
        title: String,
        w: u32,
        h: u32,
        host: HostStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        notice: Option<String>,
        /// Finestre del programma (vuoto = una sola, quella principale).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        windows: Vec<RemoteWindow>,
    },
}

/// Uscita della cattura.
#[derive(Debug, Clone)]
pub enum HostOut {
    Frame(Bytes),
    Msg(HostMsg),
}

// ------------------------------------------------------------ hub

/// Chi comanda è fermo da almeno tanto: un'altra postazione può prendere.
pub const CONTROL_IDLE: Duration = Duration::from_secs(3);
/// Dopo l'ultima postazione la cattura resta pronta ancora un po'
/// (chi chiude e riapre la finestra non aspetta).
pub const HUB_LINGER: Duration = Duration::from_secs(10);
/// In Nascosto il programma vive solo per le postazioni: chiudendo la
/// trasmissione si chiude anche lui, quindi si aspetta di più (una
/// postazione che si scollega un momento ritrova il lavoro).
pub const HIDDEN_LINGER: Duration = Duration::from_secs(300);

impl RemoteHub {
    /// Quanto aspettare, senza postazioni, prima di fermare la cattura.
    pub fn linger(&self) -> Duration {
        if self.app.mode == lanusb_core::autoshare::remoteapp::RemoteAppMode::Hidden {
            HIDDEN_LINGER
        } else {
            HUB_LINGER
        }
    }
}

static NEXT_VIEWER: AtomicU64 = AtomicU64::new(1);

struct HubState {
    viewers: Vec<(u64, String)>,
    controller: Option<u64>,
    last_input: Instant,
    title: String,
    w: u32,
    h: u32,
    host: HostStatus,
    notice: Option<String>,
    windows: Vec<RemoteWindow>,
    input: Option<mpsc::UnboundedSender<Input>>,
    /// Aumenta a ogni avvio della cattura: una cattura vecchia non tocca
    /// quella nuova.
    host_gen: u64,
    /// Chi guarda e non sa ricomporre le zone (client prima della 0.3.9).
    nopatch: std::collections::HashSet<u64>,
    last_refresh: Option<Instant>,
}

impl HubState {
    /// Zone solo se tutti quelli che guardano le sanno ricomporre.
    fn patch_mode(&self) -> bool {
        !self.viewers.is_empty() && self.nopatch.is_empty()
    }
}

/// Un programma condiviso dal vivo.
pub struct RemoteHub {
    pub id: String,
    pub app: RemoteAppConfig,
    frames: broadcast::Sender<Bytes>,
    /// Ultima immagine di ogni finestra (per chi arriva dopo).
    last: Mutex<HashMap<u64, Bytes>>,
    st: Mutex<HubState>,
    changed: watch::Sender<u64>,
    /// Input ricevuto dalla cattura finta (prove).
    pub mock_log: Arc<Mutex<Vec<ViewerMsg>>>,
}

/// Iscrizione di chi guarda.
pub struct Subscription {
    pub frames: broadcast::Receiver<Bytes>,
    /// Ultime immagini delle finestre già aperte.
    pub first: Vec<Bytes>,
    pub changed: watch::Receiver<u64>,
}

impl RemoteHub {
    fn new(id: &str, app: RemoteAppConfig) -> Self {
        let (frames, _) = broadcast::channel(8);
        let (changed, _) = watch::channel(0);
        Self {
            id: id.into(),
            app,
            frames,
            last: Mutex::new(HashMap::new()),
            st: Mutex::new(HubState {
                viewers: Vec::new(),
                controller: None,
                last_input: Instant::now(),
                title: String::new(),
                w: 0,
                h: 0,
                host: HostStatus::Starting,
                notice: None,
                windows: Vec::new(),
                input: None,
                host_gen: 0,
                nopatch: Default::default(),
                last_refresh: None,
            }),
            changed,
            mock_log: Arc::default(),
        }
    }

    fn bump(&self) {
        self.changed.send_modify(|v| *v += 1);
    }

    /// Una postazione inizia a guardare; la prima prende il comando.
    pub fn join(&self, name: &str) -> (u64, Subscription) {
        self.join_with(name, false)
    }

    /// Come [`RemoteHub::join`]; `patches`: il client sa ricomporre le zone.
    pub fn join_with(&self, name: &str, patches: bool) -> (u64, Subscription) {
        let id = NEXT_VIEWER.fetch_add(1, Ordering::Relaxed);
        let sub = Subscription { frames: self.frames.subscribe(), first: self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).values().cloned().collect(), changed: self.changed.subscribe() };
        {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = st.patch_mode();
            st.viewers.push((id, name.to_string()));
            if !patches {
                st.nopatch.insert(id);
            }
            if st.controller.is_none() {
                st.controller = Some(id);
                st.last_input = Instant::now();
            }
            let now = st.patch_mode();
            if let Some(tx) = &st.input {
                if now != before {
                    let _ = tx.send(ViewerMsg::Patches { on: now }.into());
                }
                // Chi arriva riceve subito immagini complete e fresche.
                let _ = tx.send(ViewerMsg::Refresh.into());
            }
        }
        self.bump();
        (id, sub)
    }

    /// La postazione chiude; il comando passa a chi guarda da più tempo.
    /// Restituisce quante postazioni restano.
    pub fn leave(&self, viewer: u64) -> usize {
        let n = {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let before = st.patch_mode();
            st.viewers.retain(|(v, _)| *v != viewer);
            st.nopatch.remove(&viewer);
            if st.controller == Some(viewer) {
                st.controller = st.viewers.first().map(|(v, _)| *v);
                st.last_input = Instant::now();
            }
            let now = st.patch_mode();
            if now != before && !st.viewers.is_empty() {
                if let Some(tx) = &st.input {
                    let _ = tx.send(ViewerMsg::Patches { on: now }.into());
                }
            }
            st.viewers.len()
        };
        self.bump();
        n
    }

    /// Immagini complete a tutti (un client ne ha perse per la rete lenta).
    pub fn refresh(&self) {
        let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if st.last_refresh.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        st.last_refresh = Some(Instant::now());
        if let Some(tx) = &st.input {
            let _ = tx.send(ViewerMsg::Refresh.into());
        }
    }

    pub fn viewer_count(&self) -> usize {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner).viewers.len()
    }

    /// Messaggio di una postazione. Restituisce se l'input è passato al
    /// programma (chi non comanda è ignorato).
    pub fn input(&self, viewer: u64, input: impl Into<Input>) -> bool {
        let input = input.into();
        let msg = input.msg.clone();
        match msg {
            ViewerMsg::Refresh => {
                self.refresh();
                return false;
            }
            // Solo il servizio decide le zone.
            ViewerMsg::Patches { .. } => return false,
            _ => {}
        }
        let mut changed = false;
        let mut forward = None;
        {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match &msg {
                ViewerMsg::Take => {
                    if st.controller != Some(viewer) && (st.controller.is_none() || st.last_input.elapsed() >= CONTROL_IDLE) {
                        st.controller = Some(viewer);
                        st.last_input = Instant::now();
                        changed = true;
                    }
                }
                ViewerMsg::Release => {
                    if st.controller == Some(viewer) {
                        // Passa a un'altra postazione, se c'è.
                        st.controller = st.viewers.iter().map(|(v, _)| *v).find(|v| *v != viewer);
                        st.last_input = Instant::now();
                        changed = true;
                    }
                }
                _ => {
                    if st.controller.is_none() {
                        st.controller = Some(viewer);
                        changed = true;
                    }
                    if st.controller == Some(viewer) {
                        st.last_input = Instant::now();
                        forward = st.input.clone();
                    }
                }
            }
        }
        if changed {
            self.bump();
        }
        match forward {
            Some(tx) if msg.is_input() => tx.send(input).is_ok(),
            _ => false,
        }
    }

    /// Stato visto da una postazione.
    pub fn state_for(&self, viewer: u64) -> ServerMsg {
        let st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let name = |id: u64| st.viewers.iter().find(|(v, _)| *v == id).map(|(_, n)| n.clone());
        ServerMsg::State {
            controller: st.controller.and_then(name),
            you: st.controller == Some(viewer),
            viewers: st.viewers.iter().map(|(_, n)| n.clone()).collect(),
            title: st.title.clone(),
            w: st.w,
            h: st.h,
            host: st.host.clone(),
            notice: st.notice.clone(),
            windows: st.windows.clone(),
        }
    }

    /// Numero della finestra principale (0 = una finestra sola, modo di prima).
    pub fn main_window(&self) -> u64 {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner).windows.first().map(|w| w.id).unwrap_or(0)
    }

    /// Serve una cattura? (nessuna collegata né in partenza)
    pub fn needs_host(&self) -> bool {
        let st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        st.input.is_none() && (st.host_gen == 0 || st.host != HostStatus::Starting)
    }

    /// Si sta per avviare la cattura: restituisce il suo numero.
    pub fn host_starting(&self) -> u64 {
        let gen = {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            st.host_gen += 1;
            st.host = HostStatus::Starting;
            st.host_gen
        };
        self.bump();
        gen
    }

    /// La cattura `gen` è pronta a ricevere l'input.
    pub fn attach_host(&self, gen: u64) -> Option<mpsc::UnboundedReceiver<Input>> {
        let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if st.host_gen != gen {
            return None;
        }
        let (tx, rx) = mpsc::unbounded_channel();
        let _ = tx.send(ViewerMsg::Patches { on: st.patch_mode() }.into());
        st.input = Some(tx);
        Some(rx)
    }

    /// La cattura `gen` è finita (o non è mai partita). Senza `why` resta
    /// il motivo già dato dalla cattura, se c'è.
    pub fn host_ended(&self, gen: u64, why: Option<String>) {
        {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if st.host_gen != gen {
                return;
            }
            st.input = None;
            match why {
                Some(msg) => st.host = HostStatus::Failed { msg },
                None if !matches!(st.host, HostStatus::Failed { .. }) => st.host = HostStatus::Failed { msg: lanusb_core::tr!("la trasmissione dal server si è fermata", "the stream from the server stopped").into() },
                None => {}
            }
        }
        self.bump();
    }

    /// Nessuna cattura ha ancora risposto alla richiesta `gen`.
    pub fn host_unclaimed(&self, gen: u64) -> bool {
        let st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        st.host_gen == gen && st.input.is_none() && st.host == HostStatus::Starting
    }

    /// La cattura `gen` è ancora quella giusta (e qualcuno la vuole)?
    pub fn host_current(&self, gen: u64) -> bool {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner).host_gen == gen
    }

    /// Stato della cattura, per l'attesa dell'agente.
    pub fn host_status(&self) -> HostStatus {
        self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner).host.clone()
    }

    /// Ferma la cattura (nessuno guarda più).
    fn stop_host(&self) {
        let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        st.host_gen += 1;
        st.input = None;
    }

    /// Immagini e messaggi dalla cattura `gen`.
    pub fn host_out(&self, gen: u64, out: HostOut) -> bool {
        let mut changed = false;
        {
            let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if st.host_gen != gen {
                return false;
            }
            match &out {
                HostOut::Frame(_) => {
                    if st.host != HostStatus::Running {
                        st.host = HostStatus::Running;
                        changed = true;
                    }
                }
                HostOut::Msg(HostMsg::Window { title, w, h }) => {
                    st.title = title.clone();
                    st.w = *w;
                    st.h = *h;
                    st.host = HostStatus::Running;
                    changed = true;
                }
                HostOut::Msg(HostMsg::Windows { list }) => {
                    st.windows = list.clone();
                    // Le immagini delle finestre chiuse non servono più.
                    let keep: Vec<u64> = list.iter().map(|w| w.id).collect();
                    self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|id, _| *id == 0 || keep.contains(id));
                    st.host = HostStatus::Running;
                    changed = true;
                }
                HostOut::Msg(HostMsg::Error { msg }) => {
                    st.host = HostStatus::Failed { msg: msg.clone() };
                    changed = true;
                }
                HostOut::Msg(HostMsg::Notice { msg }) => {
                    st.notice = Some(msg.clone());
                    changed = true;
                }
            }
        }
        if let HostOut::Frame(f) = out {
            // Per chi arriva dopo servono immagini intere, non zone.
            if !is_patch(&f) {
                let (id, _) = split_frame(&f);
                self.last.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, f.clone());
            }
            let _ = self.frames.send(f);
        }
        if changed {
            self.bump();
        }
        true
    }
}

/// Programmi condivisi dal vivo, uno per voce offerta.
#[derive(Default)]
pub struct RemoteHubs {
    hubs: Mutex<HashMap<String, Arc<RemoteHub>>>,
}

impl RemoteHubs {
    pub fn get_or_create(&self, id: &str, app: RemoteAppConfig) -> Arc<RemoteHub> {
        self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).entry(id.to_string()).or_insert_with(|| Arc::new(RemoteHub::new(id, app))).clone()
    }

    pub fn get(&self, id: &str) -> Option<Arc<RemoteHub>> {
        self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(id).cloned()
    }

    /// Toglie il programma se nessuno lo guarda più, fermando la cattura.
    pub fn remove_if_idle(&self, hub: &Arc<RemoteHub>) -> bool {
        let mut g = self.hubs.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if hub.viewer_count() > 0 || !g.get(&hub.id).is_some_and(|h| Arc::ptr_eq(h, hub)) {
            return false;
        }
        g.remove(&hub.id);
        hub.stop_host();
        hub.bump();
        true
    }

    /// (programma, postazioni che guardano, chi comanda).
    pub fn status(&self) -> Vec<(String, Vec<String>, Option<String>)> {
        self.hubs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .map(|h| match h.state_for(0) {
                ServerMsg::State { viewers, controller, .. } => (h.app.name.clone(), viewers, controller),
            })
            .collect()
    }
}

// ------------------------------------------------------------ cattura

/// Finestra trovata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowInfo {
    pub title: String,
    pub w: u32,
    pub h: u32,
}

/// Cattura e input di una finestra (una per piattaforma, più quella finta).
/// Tutte le chiamate arrivano dallo stesso thread.
pub trait Surface: Send {
    /// La finestra del programma da mostrare (la più in alto: così si
    /// vedono anche le finestre di dialogo). None = non c'è ancora.
    fn locate(&mut self) -> Result<Option<WindowInfo>, String>;
    /// Nuova immagine JPEG (None = nulla di nuovo).
    fn grab(&mut self) -> Result<Option<Bytes>, String>;
    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String>;
    /// Tutte le finestre del programma. Di base una sola, numero 0.
    fn list(&mut self) -> Result<Vec<RemoteWindow>, String> {
        Ok(self.locate()?.map(|w| vec![RemoteWindow { id: 0, title: w.title, x: 0, y: 0, w: w.w, h: w.h, overlay: false, parent: None }]).unwrap_or_default())
    }
    /// Immagine della finestra `id` (come [`Surface::grab`] con una sola).
    fn grab_window(&mut self, _id: u64) -> Result<Option<Bytes>, String> {
        self.grab()
    }
    /// Input alla finestra `id` (None = la principale).
    fn inject_window(&mut self, _id: Option<u64>, m: &ViewerMsg) -> Result<(), String> {
        self.inject(m)
    }
    /// Avviso da mostrare alle postazioni (una volta).
    fn notice(&mut self) -> Option<String> {
        None
    }
    /// La cattura dà i pixel (BGRA): allora la codifica la fa [`Coder`],
    /// con zone e nitidezza da fermo. Altrimenti si usa `grab_window`.
    fn gives_pixels(&self) -> bool {
        false
    }
    /// Pixel della finestra `id` (None = non c'è ora).
    fn grab_pixels(&mut self, _id: u64) -> Result<Option<Pixels>, String> {
        Ok(None)
    }
}

// ------------------------------------------------------------ codifica a zone

/// Immagine grezza di una finestra: BGRA, riga dopo riga.
#[derive(Debug, Clone)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub bgra: Vec<u8>,
}

/// Lato dei riquadri confrontati con l'immagine precedente (multiplo di 16:
/// i blocchi JPEG combaciano e non si vedono giunture).
const TILE: u32 = 64;
/// Qualità mentre la finestra cambia, delle zone, e da ferma.
const Q_MOVING: u8 = 70;
const Q_PATCH: u8 = 80;
const Q_SHARP: u8 = 92;
/// Ferma da tanto: si manda una volta l'immagine nitida.
const SHARP_AFTER: Duration = Duration::from_millis(450);
/// Oltre questa parte cambiata (o troppe zone) conviene l'immagine intera.
const FULL_AREA: f64 = 0.5;
const MAX_PATCHES: usize = 24;
/// Anche da ferma, ogni tanto un'immagine intera: chi l'avesse persa si
/// rimette in pari.
const KEEPALIVE: Duration = Duration::from_secs(3);
/// Ferma e senza input da tanto: si cattura più di rado (meno CPU), finché
/// qualcosa non cambia.
const CALM_AFTER: Duration = Duration::from_secs(2);
const CALM_PERIOD: Duration = Duration::from_millis(250);

/// Codifica di una finestra: confronta con l'immagine precedente e manda
/// solo le zone cambiate (se i client le sanno ricomporre), oppure tutta;
/// quando la finestra si ferma manda una volta l'immagine a qualità alta,
/// così il testo torna nitido.
#[derive(Default)]
pub struct Coder {
    w: u32,
    h: u32,
    prev: Vec<u8>,
    changed_at: Option<Instant>,
    sharp: bool,
    sent_at: Option<Instant>,
}

/// Una zona da mandare: posizione e dimensioni in pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Coder {
    /// Nessun cambiamento da [`CALM_AFTER`].
    pub fn calm(&self, now: Instant) -> bool {
        self.changed_at.is_some_and(|t| now.duration_since(t) >= CALM_AFTER)
    }

    /// Immagini da mandare per `px` (anche nessuna, se nulla è cambiato).
    pub fn frame(&mut self, id: u64, px: Pixels, patches: bool, key: bool) -> Vec<Bytes> {
        let now = Instant::now();
        let fresh = self.prev.is_empty() || self.w != px.w || self.h != px.h;
        let rects = if fresh { None } else { Some(changed_rects(&self.prev, &px.bgra, px.w, px.h)) };
        let idle = self.changed_at.is_none_or(|t| now.duration_since(t) >= SHARP_AFTER);
        let mut out = Vec::new();
        match rects {
            // Niente di nuovo: se è ferma da un po', l'immagine nitida.
            Some(r) if r.is_empty() => {
                let stale = self.sent_at.is_none_or(|t| now.duration_since(t) >= KEEPALIVE);
                if key || stale || (!self.sharp && idle) {
                    out.extend(full(id, &px, Q_SHARP));
                    self.sharp = true;
                    self.sent_at = Some(now);
                }
                return out;
            }
            Some(r) if patches && !key && r.len() <= MAX_PATCHES && area(&r) < FULL_AREA * (px.w as f64 * px.h as f64) => {
                for z in r {
                    let crop = crop(&px, z);
                    if let Some(j) = jpeg(&crop, z.w, z.h, Q_PATCH) {
                        out.push(tag_patch(id, z.x as u16, z.y as u16, &j));
                    }
                }
            }
            _ => out.extend(full(id, &px, if key && idle { Q_SHARP } else { Q_MOVING })),
        }
        self.changed_at = Some(now);
        self.sent_at = Some(now);
        self.sharp = key && idle;
        self.w = px.w;
        self.h = px.h;
        self.prev = px.bgra;
        out
    }
}

fn full(id: u64, px: &Pixels, q: u8) -> Option<Bytes> {
    jpeg(&px.bgra, px.w, px.h, q).map(|j| tag_frame(id, &j))
}

fn area(r: &[Rect]) -> f64 {
    r.iter().map(|z| z.w as f64 * z.h as f64).sum()
}

fn crop(px: &Pixels, z: Rect) -> Vec<u8> {
    let stride = px.w as usize * 4;
    let mut v = Vec::with_capacity(z.w as usize * z.h as usize * 4);
    for row in z.y..z.y + z.h {
        let a = row as usize * stride + z.x as usize * 4;
        v.extend_from_slice(&px.bgra[a..a + z.w as usize * 4]);
    }
    v
}

/// JPEG da pixel BGRA.
pub fn jpeg(bgra: &[u8], w: u32, h: u32, q: u8) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || w > 65535 || h > 65535 || bgra.len() < (w * h * 4) as usize {
        return None;
    }
    let mut out = Vec::with_capacity(bgra.len() / 12);
    jpeg_encoder::Encoder::new(&mut out, q).encode(bgra, w as u16, h as u16, jpeg_encoder::ColorType::Bgra).ok()?;
    Some(out)
}

/// Riquadri cambiati tra due immagini uguali di misura, uniti in
/// rettangoli: prima in orizzontale lungo ogni fila, poi in verticale
/// quando le file vicine hanno lo stesso tratto.
pub fn changed_rects(a: &[u8], b: &[u8], w: u32, h: u32) -> Vec<Rect> {
    let stride = w as usize * 4;
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    let mut out: Vec<Rect> = Vec::new();
    // Rettangoli della fila precedente ancora aperti (per unirli in verticale).
    let mut open: Vec<usize> = Vec::new();
    for r in 0..rows {
        let y0 = r * TILE;
        let th = TILE.min(h - y0);
        let dirty: Vec<bool> = (0..cols)
            .map(|c| {
                let x0 = (c * TILE) as usize * 4;
                let tw = (TILE.min(w - c * TILE)) as usize * 4;
                (y0..y0 + th).any(|y| {
                    let o = y as usize * stride + x0;
                    a[o..o + tw] != b[o..o + tw]
                })
            })
            .collect();
        let mut runs = Vec::new();
        let mut c = 0;
        while c < cols {
            if dirty[c as usize] {
                let start = c;
                while c < cols && dirty[c as usize] {
                    c += 1;
                }
                let x = start * TILE;
                runs.push((x, (c * TILE).min(w) - x));
            } else {
                c += 1;
            }
        }
        let mut next_open = Vec::new();
        for (x, rw) in runs {
            if let Some(&i) = open.iter().find(|&&i| out[i].x == x && out[i].w == rw && out[i].y + out[i].h == y0) {
                out[i].h += th;
                next_open.push(i);
            } else {
                out.push(Rect { x, y: y0, w: rw, h: th });
                next_open.push(out.len() - 1);
            }
        }
        open = next_open;
    }
    out
}

/// Finestra finta per le prove e il principale finto.
pub struct MockSurface {
    name: String,
    n: u64,
    log: Arc<Mutex<Vec<ViewerMsg>>>,
    /// Pixel invece di JPEG: un quadratino si sposta a ogni immagine.
    pub pixels: bool,
}

impl MockSurface {
    pub fn new(name: &str, log: Arc<Mutex<Vec<ViewerMsg>>>) -> Self {
        Self { name: name.into(), n: 0, log, pixels: false }
    }
}

impl Surface for MockSurface {
    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        Ok(Some(WindowInfo { title: format!("{} (prova)", self.name), w: 640, h: 400 }))
    }
    fn grab(&mut self) -> Result<Option<Bytes>, String> {
        self.n += 1;
        Ok(Some(crate::video::test_jpeg(self.n)))
    }
    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        self.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(m.clone());
        Ok(())
    }
    fn gives_pixels(&self) -> bool {
        self.pixels
    }
    fn grab_pixels(&mut self, _id: u64) -> Result<Option<Pixels>, String> {
        self.n += 1;
        let (w, h) = (640u32, 400u32);
        let mut bgra = vec![0xF0u8; (w * h * 4) as usize];
        // Il quadratino si muove per 20 immagini, poi resta fermo.
        let step = self.n.min(20) as u32;
        for y in 100..120 {
            for x in step * 10..step * 10 + 20 {
                let o = ((y * w + x) * 4) as usize;
                bgra[o..o + 4].copy_from_slice(&[0x20, 0x40, 0xC0, 0xFF]);
            }
        }
        Ok(Some(Pixels { w, h, bgra }))
    }
}

/// Cattura vera della piattaforma per il programma `app` (aperto con `pid`).
pub fn surface_for(app: &RemoteAppConfig, pid: Option<u32>, fps: u32) -> Result<Box<dyn Surface>, String> {
    #[cfg(windows)]
    {
        let _ = fps;
        Ok(Box::new(win::WinSurface::new(app, pid)))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(x11::X11Surface::new(app, pid, fps)?))
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (app, pid, fps);
        Err(lanusb_core::tr!("la trasmissione delle finestre non è ancora disponibile su macOS", "window streaming is not available on macOS yet").into())
    }
}

/// Apre il programma come chiede la sua configurazione (Specchio:
/// sullo schermo del principale, o quello già aperto; Nascosto: dove chi è
/// al principale non lo vede) e ne prepara la cattura.
pub fn open_surface(app: &RemoteAppConfig, fps: u32) -> Result<Box<dyn Surface>, String> {
    use lanusb_core::autoshare::remoteapp::RemoteAppMode;
    #[cfg(target_os = "linux")]
    if app.mode == RemoteAppMode::Hidden {
        match x11::X11Surface::hidden(app, fps) {
            Ok(s) => return Ok(Box::new(s)),
            Err(e) if e.contains("apt install xvfb") => {
                // Si ripiega su Specchio, dicendolo.
                let inner = launch_mirror(app, fps)?;
                return Ok(Box::new(WithNotice { inner, notice: Some(lanusb_core::tr!(format!("{e}: il programma è aperto sullo schermo del server"), format!("{e}: the program is open on the server's screen"))) }));
            }
            Err(e) => return Err(e),
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = RemoteAppMode::Hidden;
    launch_mirror(app, fps)
}

fn launch_mirror(app: &RemoteAppConfig, fps: u32) -> Result<Box<dyn Surface>, String> {
    let o = lanusb_core::apphost::launch(app).map_err(|e| lanusb_core::tr!(format!("il programma non si apre sul server: {e}"), format!("the program does not open on the server: {e}")))?;
    surface_for(app, Some(o.pid()), fps)
}

/// Cattura con un avviso per le postazioni.
#[cfg(target_os = "linux")]
struct WithNotice {
    inner: Box<dyn Surface>,
    notice: Option<String>,
}

#[cfg(target_os = "linux")]
impl Surface for WithNotice {
    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        self.inner.locate()
    }
    fn grab(&mut self) -> Result<Option<Bytes>, String> {
        self.inner.grab()
    }
    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        self.inner.inject(m)
    }
    fn notice(&mut self) -> Option<String> {
        self.notice.take().or_else(|| self.inner.notice())
    }
}

/// Immagini al secondo della trasmissione.
pub const DEFAULT_FPS: u32 = 10;
/// Tempo per l'apertura del programma.
const FIRST_WINDOW_WAIT: Duration = Duration::from_secs(30);
/// Il programma è stato chiuso se la finestra manca da tanto.
const WINDOW_GONE: Duration = Duration::from_secs(8);

/// Ciclo di cattura: gira su un thread suo finché `input` resta aperto e
/// `out` accetta (false = nessuno vuole più le immagini).
pub fn run_host(mut s: Box<dyn Surface>, input: std::sync::mpsc::Receiver<Input>, out: &dyn Fn(HostOut) -> bool, fps: u32) {
    use std::sync::mpsc::RecvTimeoutError;
    let period = Duration::from_millis(1000 / fps.clamp(1, 30) as u64);
    let started = Instant::now();
    let mut next_frame = Instant::now();
    let mut next_locate = Instant::now();
    let mut win: Option<WindowInfo> = None;
    let mut windows: Vec<RemoteWindow> = Vec::new();
    let mut missing_since: Option<Instant> = None;
    let mut last_inject_error = String::new();
    let mut patches = false;
    let mut key = true;
    let mut coders: HashMap<u64, Coder> = HashMap::new();
    let mut last_input = Instant::now();
    if let Some(msg) = s.notice() {
        if !out(HostOut::Msg(HostMsg::Notice { msg })) {
            return;
        }
    }
    loop {
        let now = Instant::now();
        if now >= next_locate {
            // Con più finestre si controlla più spesso: un menu o una
            // finestra di dialogo devono comparire subito.
            next_locate = now + if windows.len() > 1 { Duration::from_millis(250) } else { Duration::from_millis(500) };
            match s.list() {
                Ok(list) if !list.is_empty() => {
                    missing_since = None;
                    let main = list.iter().find(|w| !w.overlay).unwrap_or(&list[0]);
                    let w = WindowInfo { title: main.title.clone(), w: main.w, h: main.h };
                    if win.as_ref() != Some(&w) {
                        if !out(HostOut::Msg(HostMsg::Window { title: w.title.clone(), w: w.w, h: w.h })) {
                            return;
                        }
                        win = Some(w);
                    }
                    if list != windows {
                        // Una sola finestra numero 0: è il modo di prima, niente elenco.
                        let multi = !(list.len() == 1 && list[0].id == 0);
                        if multi && !out(HostOut::Msg(HostMsg::Windows { list: list.clone() })) {
                            return;
                        }
                        // Le finestre nuove si mandano subito.
                        next_frame = Instant::now();
                        windows = list;
                    }
                }
                Ok(_) => {
                    let since = *missing_since.get_or_insert(now);
                    let gone = if win.is_some() { since.elapsed() >= WINDOW_GONE } else { started.elapsed() >= FIRST_WINDOW_WAIT };
                    if gone {
                        let msg = if win.is_some() { lanusb_core::tr!("il programma è stato chiuso sul server", "the program was closed on the server") } else { lanusb_core::tr!("il programma non ha aperto finestre sul server", "the program did not open any window on the server") };
                        out(HostOut::Msg(HostMsg::Error { msg: msg.into() }));
                        return;
                    }
                }
                Err(e) => {
                    out(HostOut::Msg(HostMsg::Error { msg: e }));
                    return;
                }
            }
        }
        if now >= next_frame {
            // Finestre ferme e nessuno che le usa: più di rado.
            let calm = pixels_calm(&coders, now) && now.duration_since(last_input) >= CALM_AFTER;
            next_frame = now + if calm { period.max(CALM_PERIOD) } else { period };
            coders.retain(|id, _| windows.iter().any(|w| w.id == *id));
            let pixels = s.gives_pixels();
            for w in windows.clone() {
                if pixels {
                    match s.grab_pixels(w.id) {
                        Ok(Some(px)) => {
                            for f in coders.entry(w.id).or_default().frame(w.id, px, patches, key) {
                                if !out(HostOut::Frame(f)) {
                                    return;
                                }
                            }
                        }
                        Ok(None) => {}
                        Err(e) => tracing::debug!("cattura: {e}"),
                    }
                    continue;
                }
                match s.grab_window(w.id) {
                    Ok(Some(f)) => {
                        if !out(HostOut::Frame(tag_frame(w.id, &f))) {
                            return;
                        }
                    }
                    Ok(None) => {}
                    Err(e) => tracing::debug!("cattura: {e}"),
                }
            }
            key = false;
        }
        let wait = next_frame.min(next_locate).saturating_duration_since(Instant::now());
        let first = match input.recv_timeout(wait) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        last_input = Instant::now();
        // Si prende tutto quello che è arrivato e si saltano i movimenti
        // superati da altri movimenti nella stessa finestra.
        let mut batch = vec![first];
        while let Ok(m) = input.try_recv() {
            batch.push(m);
        }
        // Messaggi per la codifica, non per il programma.
        batch.retain(|m| match m.msg {
            ViewerMsg::Refresh => {
                key = true;
                next_frame = Instant::now();
                false
            }
            ViewerMsg::Patches { on } => {
                patches = on;
                key = true;
                next_frame = Instant::now();
                false
            }
            _ => true,
        });
        let mut i = 0;
        while i < batch.len() {
            let skip = matches!(batch[i].msg, ViewerMsg::Move { .. }) && batch.get(i + 1).is_some_and(|n| matches!(n.msg, ViewerMsg::Move { .. }) && n.win == batch[i].win);
            if !skip {
                if let Err(e) = s.inject_window(batch[i].win, &batch[i].msg) {
                    if e != last_inject_error {
                        tracing::warn!("input al programma: {e}");
                        last_inject_error = e;
                    }
                }
                // Dopo un clic o un tasto può aprirsi un menu: si guarda presto.
                if matches!(batch[i].msg, ViewerMsg::Down { .. } | ViewerMsg::Up { .. } | ViewerMsg::Key { .. } | ViewerMsg::Close) {
                    next_locate = next_locate.min(Instant::now() + Duration::from_millis(80));
                    next_frame = next_frame.min(Instant::now() + Duration::from_millis(80));
                }
            }
            i += 1;
        }
    }
}

/// Tutte le finestre codificate a zone sono ferme da un po' (con le
/// superfici che danno già il JPEG non si sa: si resta alla frequenza piena).
fn pixels_calm(coders: &HashMap<u64, Coder>, now: Instant) -> bool {
    !coders.is_empty() && coders.values().all(|c| c.calm(now))
}

/// Avvia la cattura nello stesso processo del servizio (Debian, prove).
pub fn start_in_process(hub: Arc<RemoteHub>, mock: bool) {
    let gen = hub.host_starting();
    let Some(mut rx) = hub.attach_host(gen) else { return };
    let (stx, srx) = std::sync::mpsc::channel();
    tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if stx.send(m).is_err() {
                break;
            }
        }
    });
    tokio::task::spawn_blocking(move || {
        let surface: Result<Box<dyn Surface>, String> = if mock {
            Ok(Box::new(MockSurface::new(&hub.app.name, hub.mock_log.clone())))
        } else {
            open_surface(&hub.app, DEFAULT_FPS)
        };
        match surface {
            Ok(s) => {
                let h = hub.clone();
                run_host(s, srx, &|o| h.host_out(gen, o) && h.host_current(gen), DEFAULT_FPS);
                hub.host_ended(gen, None);
            }
            Err(e) => hub.host_ended(gen, Some(e)),
        }
    });
}

// ------------------------------------------------------------ agente

/// Lato agente: apre il programma, si aggancia al servizio con il
/// WebSocket `ws` e trasmette finché il servizio lo vuole.
pub async fn serve_host<S>(ws: tokio_tungstenite::WebSocketStream<S>, app: RemoteAppConfig)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    serve_host_with(ws, move || open_surface(&app, DEFAULT_FPS)).await
}

/// Come [`serve_host`], con la cattura data (prove: [`MockSurface`]).
pub async fn serve_host_with<S>(ws: tokio_tungstenite::WebSocketStream<S>, make: impl FnOnce() -> Result<Box<dyn Surface>, String> + Send + 'static)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message;
    let (mut sink, mut stream) = ws.split();
    let (out_tx, mut out_rx) = mpsc::channel::<HostOut>(4);
    let (stx, srx) = std::sync::mpsc::channel::<Input>();
    let host = tokio::task::spawn_blocking(move || match make() {
        Ok(s) => run_host(
            s,
            srx,
            &|o| match o {
                // Rete lenta: si salta l'immagine invece di accumulare.
                HostOut::Frame(_) => !matches!(out_tx.try_send(o), Err(mpsc::error::TrySendError::Closed(_))),
                HostOut::Msg(_) => out_tx.blocking_send(o).is_ok(),
            },
            DEFAULT_FPS,
        ),
        Err(e) => {
            let _ = out_tx.blocking_send(HostOut::Msg(HostMsg::Error { msg: e }));
        }
    });
    let writer = tokio::spawn(async move {
        while let Some(o) = out_rx.recv().await {
            let m = match o {
                HostOut::Frame(f) => Message::Binary(f),
                HostOut::Msg(m) => Message::text(serde_json::to_string(&m).unwrap_or_default()),
            };
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    while let Some(Ok(m)) = stream.next().await {
        match m {
            Message::Text(t) => {
                if let Ok(v) = serde_json::from_str::<Input>(&t) {
                    if stx.send(v).is_err() {
                        break;
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    drop(stx);
    let _ = host.await;
    let _ = writer.await;
}

// ------------------------------------------------------------ tasti

/// Codice tasto Windows (VK) del tasto fisico `code` (posizione USA, come
/// il browser), e se è un tasto "esteso".
pub fn windows_vk(code: &str) -> Option<(u16, bool)> {
    let one = |p: &str| code.strip_prefix(p).filter(|r| r.len() == 1).and_then(|r| r.chars().next());
    if let Some(c) = one("Key").filter(char::is_ascii_uppercase) {
        return Some((c as u16, false));
    }
    if let Some(c) = one("Digit").filter(char::is_ascii_digit) {
        return Some((c as u16, false));
    }
    if let Some(c) = one("Numpad").filter(char::is_ascii_digit) {
        return Some((0x60 + (c as u16 - '0' as u16), false));
    }
    if let Some(n) = code.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n)) {
        return Some((0x6F + n, false));
    }
    Some(match code {
        "Enter" => (0x0D, false),
        "NumpadEnter" => (0x0D, true),
        "Escape" => (0x1B, false),
        "Backspace" => (0x08, false),
        "Tab" => (0x09, false),
        "Space" => (0x20, false),
        "ArrowLeft" => (0x25, true),
        "ArrowUp" => (0x26, true),
        "ArrowRight" => (0x27, true),
        "ArrowDown" => (0x28, true),
        "Insert" => (0x2D, true),
        "Delete" => (0x2E, true),
        "Home" => (0x24, true),
        "End" => (0x23, true),
        "PageUp" => (0x21, true),
        "PageDown" => (0x22, true),
        "ShiftLeft" => (0xA0, false),
        "ShiftRight" => (0xA1, false),
        "ControlLeft" => (0xA2, false),
        "ControlRight" => (0xA3, true),
        "AltLeft" => (0xA4, false),
        "AltRight" => (0xA5, true),
        "MetaLeft" => (0x5B, true),
        "MetaRight" => (0x5C, true),
        "ContextMenu" => (0x5D, true),
        "CapsLock" => (0x14, false),
        "NumLock" => (0x90, true),
        "ScrollLock" => (0x91, false),
        "PrintScreen" => (0x2C, true),
        "Pause" => (0x13, false),
        "NumpadMultiply" => (0x6A, false),
        "NumpadAdd" => (0x6B, false),
        "NumpadSubtract" => (0x6D, false),
        "NumpadDecimal" => (0x6E, false),
        "NumpadDivide" => (0x6F, true),
        "Semicolon" => (0xBA, false),
        "Equal" => (0xBB, false),
        "Comma" => (0xBC, false),
        "Minus" => (0xBD, false),
        "Period" => (0xBE, false),
        "Slash" => (0xBF, false),
        "Backquote" => (0xC0, false),
        "BracketLeft" => (0xDB, false),
        "Backslash" => (0xDC, false),
        "BracketRight" => (0xDD, false),
        "Quote" => (0xDE, false),
        "IntlBackslash" => (0xE2, false),
        _ => return None,
    })
}

/// Nome X11 (keysym) del tasto fisico `code`, per xdotool.
pub fn x11_keysym(code: &str) -> Option<String> {
    let one = |p: &str| code.strip_prefix(p).filter(|r| r.len() == 1).and_then(|r| r.chars().next());
    if let Some(c) = one("Key").filter(char::is_ascii_uppercase) {
        return Some(c.to_ascii_lowercase().to_string());
    }
    if let Some(c) = one("Digit").filter(char::is_ascii_digit) {
        return Some(c.to_string());
    }
    if let Some(c) = one("Numpad").filter(char::is_ascii_digit) {
        return Some(format!("KP_{c}"));
    }
    if code.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).is_some_and(|n| (1..=24).contains(&n)) {
        return Some(code.to_string());
    }
    Some(
        match code {
            "Enter" => "Return",
            "NumpadEnter" => "KP_Enter",
            "Escape" => "Escape",
            "Backspace" => "BackSpace",
            "Tab" => "Tab",
            "Space" => "space",
            "ArrowLeft" => "Left",
            "ArrowUp" => "Up",
            "ArrowRight" => "Right",
            "ArrowDown" => "Down",
            "Insert" => "Insert",
            "Delete" => "Delete",
            "Home" => "Home",
            "End" => "End",
            "PageUp" => "Page_Up",
            "PageDown" => "Page_Down",
            "ShiftLeft" => "Shift_L",
            "ShiftRight" => "Shift_R",
            "ControlLeft" => "Control_L",
            "ControlRight" => "Control_R",
            "AltLeft" => "Alt_L",
            "AltRight" => "ISO_Level3_Shift",
            "MetaLeft" => "Super_L",
            "MetaRight" => "Super_R",
            "ContextMenu" => "Menu",
            "CapsLock" => "Caps_Lock",
            "NumpadMultiply" => "KP_Multiply",
            "NumpadAdd" => "KP_Add",
            "NumpadSubtract" => "KP_Subtract",
            "NumpadDecimal" => "KP_Decimal",
            "NumpadDivide" => "KP_Divide",
            "Semicolon" => "semicolon",
            "Equal" => "equal",
            "Comma" => "comma",
            "Minus" => "minus",
            "Period" => "period",
            "Slash" => "slash",
            "Backquote" => "grave",
            "BracketLeft" => "bracketleft",
            "Backslash" => "backslash",
            "BracketRight" => "bracketright",
            "Quote" => "apostrophe",
            "IntlBackslash" => "less",
            _ => return None,
        }
        .to_string(),
    )
}

/// Punto in pixel della finestra da coordinate normalizzate.
pub fn to_pixels(x: f64, y: f64, w: u32, h: u32) -> (i32, i32) {
    let px = (x.clamp(0.0, 1.0) * w.saturating_sub(1) as f64).round() as i32;
    let py = (y.clamp(0.0, 1.0) * h.saturating_sub(1) as f64).round() as i32;
    (px, py)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_carry_the_window() {
        let jpeg = [0xFF, 0xD8, 1, 2, 3];
        assert_eq!(&tag_frame(0, &jpeg)[..], &jpeg);
        let t = tag_frame(0x1234, &jpeg);
        assert_eq!(split_frame(&t), (0x1234, &jpeg[..]));
        assert_eq!(split_frame(&jpeg), (0, &jpeg[..]));
        // Ai client di prima: la principale senza numero, le altre no.
        assert_eq!(legacy_frame(&t, 0x1234).as_deref(), Some(&jpeg[..]));
        assert_eq!(legacy_frame(&t, 7), None);
        assert_eq!(legacy_frame(&Bytes::copy_from_slice(&jpeg), 7).as_deref(), Some(&jpeg[..]));
    }

    #[test]
    fn patches_carry_position() {
        let jpeg = [0xFF, 0xD8, 9, 9];
        let p = tag_patch(0x1234, 64, 128, &jpeg);
        assert!(is_patch(&p));
        assert!(!is_patch(&tag_frame(0x1234, &jpeg)));
        assert!(!is_patch(&jpeg));
        assert_eq!(split_frame(&p), (0x1234, &jpeg[..]));
        assert_eq!(&p[8..12], &[0, 64, 0, 128]);
        // I client di prima non ricevono mai zone.
        assert_eq!(legacy_frame(&p, 0x1234), None);
        let r: Input = serde_json::from_str(r#"{"t":"refresh"}"#).unwrap();
        assert_eq!(r.msg, ViewerMsg::Refresh);
    }

    fn canvas(w: u32, h: u32) -> Vec<u8> {
        vec![0xEE; (w * h * 4) as usize]
    }

    fn paint(px: &mut [u8], w: u32, x0: u32, y0: u32, sw: u32, sh: u32) {
        for y in y0..y0 + sh {
            for x in x0..x0 + sw {
                let o = ((y * w + x) * 4) as usize;
                px[o..o + 4].copy_from_slice(&[0x10, 0x80, 0x30, 0xFF]);
            }
        }
    }

    fn size_of(jpeg: &[u8]) -> (u16, u16) {
        let mut d = jpeg_decoder::Decoder::new(jpeg);
        d.read_info().unwrap();
        let i = d.info().unwrap();
        (i.width, i.height)
    }

    #[test]
    fn rects_follow_the_change() {
        let (w, h) = (300, 200);
        let a = canvas(w, h);
        let mut b = a.clone();
        assert!(changed_rects(&a, &b, w, h).is_empty());
        paint(&mut b, w, 70, 10, 10, 100);
        // Riquadri 64×64: x 64..128, righe 0..64 e 64..128 unite in verticale.
        assert_eq!(changed_rects(&a, &b, w, h), vec![Rect { x: 64, y: 0, w: 64, h: 128 }]);
        // Bordo destro e basso non multipli di 64.
        let mut c = a.clone();
        paint(&mut c, w, 295, 195, 5, 5);
        assert_eq!(changed_rects(&a, &c, w, h), vec![Rect { x: 256, y: 192, w: 44, h: 8 }]);
    }

    #[test]
    fn coder_sends_zones_then_sharp() {
        let (w, h) = (640, 400);
        let mut c = Coder::default();
        let a = canvas(w, h);
        // La prima volta: immagine intera.
        let f = c.frame(5, Pixels { w, h, bgra: a.clone() }, true, false);
        assert_eq!(f.len(), 1);
        assert!(!is_patch(&f[0]));
        assert_eq!(size_of(split_frame(&f[0]).1), (640, 400));
        // Un piccolo cambiamento: solo la zona, alla sua posizione.
        let mut b = a.clone();
        paint(&mut b, w, 130, 70, 20, 20);
        let f = c.frame(5, Pixels { w, h, bgra: b.clone() }, true, false);
        assert_eq!(f.len(), 1);
        assert!(is_patch(&f[0]));
        assert_eq!(&f[0][8..12], &[0, 128, 0, 64]);
        assert_eq!(size_of(split_frame(&f[0]).1), (64, 64));
        // Senza zone (un client vecchio guarda): immagine intera.
        let mut d = b.clone();
        paint(&mut d, w, 300, 300, 4, 4);
        let f = c.frame(5, Pixels { w, h, bgra: d.clone() }, false, false);
        assert!(!is_patch(&f[0]));
        // Nulla di nuovo e appena cambiata: niente da mandare.
        assert!(c.frame(5, Pixels { w, h, bgra: d.clone() }, true, false).is_empty());
        // Chiesta un'immagine intera: arriva anche se non cambia nulla.
        let f = c.frame(5, Pixels { w, h, bgra: d.clone() }, true, true);
        assert_eq!(f.len(), 1);
        assert!(!is_patch(&f[0]));
        // Ferma da un po': una volta l'immagine nitida, poi silenzio.
        let mut c = Coder::default();
        c.frame(5, Pixels { w, h, bgra: a.clone() }, true, false);
        c.frame(5, Pixels { w, h, bgra: b.clone() }, true, false);
        c.changed_at = Some(Instant::now() - SHARP_AFTER);
        let f = c.frame(5, Pixels { w, h, bgra: b.clone() }, true, false);
        assert_eq!(f.len(), 1);
        assert!(!is_patch(&f[0]));
        assert!(c.frame(5, Pixels { w, h, bgra: b.clone() }, true, false).is_empty());
        // Cambia quasi tutto: immagine intera invece di tante zone.
        let mut e = b.clone();
        paint(&mut e, w, 0, 0, 600, 380);
        let f = c.frame(5, Pixels { w, h, bgra: e }, true, false);
        assert_eq!(f.len(), 1);
        assert!(!is_patch(&f[0]));
    }

    #[tokio::test]
    async fn hub_asks_for_zones_only_if_all_can() {
        let hub = RemoteHub::new("z", RemoteAppConfig::default());
        let gen = hub.host_starting();
        let mut rx = hub.attach_host(gen).unwrap();
        let mut got = Vec::new();
        let mut drain = |rx: &mut mpsc::UnboundedReceiver<Input>| {
            got.clear();
            while let Ok(m) = rx.try_recv() {
                got.push(m.msg);
            }
            got.clone()
        };
        assert_eq!(drain(&mut rx), vec![ViewerMsg::Patches { on: false }]);
        let (a, _sa) = hub.join_with("a", true);
        assert_eq!(drain(&mut rx), vec![ViewerMsg::Patches { on: true }, ViewerMsg::Refresh]);
        let (b, _sb) = hub.join_with("b", false);
        assert_eq!(drain(&mut rx), vec![ViewerMsg::Patches { on: false }, ViewerMsg::Refresh]);
        hub.leave(b);
        assert_eq!(drain(&mut rx), vec![ViewerMsg::Patches { on: true }]);
        // Chi guarda può chiedere immagini intere anche senza il comando.
        let (c, _sc) = hub.join_with("c", true);
        drain(&mut rx);
        std::thread::sleep(Duration::from_millis(300));
        hub.input(c, ViewerMsg::Refresh);
        assert_eq!(drain(&mut rx), vec![ViewerMsg::Refresh]);
        hub.leave(a);
        hub.leave(c);
    }

    #[test]
    fn input_names_the_window() {
        let i: Input = serde_json::from_str(r#"{"t":"down","b":0,"x":0.5,"y":0.25,"win":42}"#).unwrap();
        assert_eq!(i, Input { msg: ViewerMsg::Down { b: 0, x: 0.5, y: 0.25 }, win: Some(42) });
        let old: Input = serde_json::from_str(r#"{"t":"take"}"#).unwrap();
        assert_eq!(old, ViewerMsg::Take.into());
        let c: Input = serde_json::from_str(r#"{"t":"close","win":9}"#).unwrap();
        assert_eq!(c.msg, ViewerMsg::Close);
    }

    #[test]
    fn keys() {
        assert_eq!(windows_vk("KeyC"), Some((0x43, false)));
        assert_eq!(windows_vk("Digit7"), Some((0x37, false)));
        assert_eq!(windows_vk("F5"), Some((0x74, false)));
        assert_eq!(windows_vk("ArrowLeft"), Some((0x25, true)));
        assert_eq!(windows_vk("Numpad3"), Some((0x63, false)));
        assert_eq!(windows_vk("Nonsense"), None);
        assert_eq!(x11_keysym("KeyC").as_deref(), Some("c"));
        assert_eq!(x11_keysym("Enter").as_deref(), Some("Return"));
        assert_eq!(x11_keysym("F12").as_deref(), Some("F12"));
        assert_eq!(x11_keysym("Numpad0").as_deref(), Some("KP_0"));
        assert_eq!(to_pixels(0.5, 1.0, 101, 50), (50, 49));
        assert_eq!(to_pixels(-1.0, 2.0, 10, 10), (0, 9));
    }

    #[test]
    fn protocol_shape() {
        let m: ViewerMsg = serde_json::from_str(r#"{"t":"down","b":0,"x":0.5,"y":0.25}"#).unwrap();
        assert_eq!(m, ViewerMsg::Down { b: 0, x: 0.5, y: 0.25 });
        let m: ViewerMsg = serde_json::from_str(r#"{"t":"take"}"#).unwrap();
        assert_eq!(m, ViewerMsg::Take);
        let s = serde_json::to_value(HostStatus::Failed { msg: "x".into() }).unwrap();
        assert_eq!(s["state"], "failed");
    }

    #[test]
    fn control_passes_between_viewers() {
        let hub = RemoteHub::new("a", RemoteAppConfig::default());
        let gen = hub.host_starting();
        let mut rx = hub.attach_host(gen).unwrap();
        let (a, _sa) = hub.join("Banco-1");
        let (b, _sb) = hub.join("Banco-2");
        // Comanda la prima; la seconda è ignorata e non può prendere subito.
        assert!(hub.input(a, ViewerMsg::Move { x: 0.1, y: 0.1 }));
        assert!(!hub.input(b, ViewerMsg::Move { x: 0.2, y: 0.2 }));
        hub.input(b, ViewerMsg::Take);
        assert!(matches!(hub.state_for(b), ServerMsg::State { you: false, .. }));
        // La prima lascia: passa alla seconda.
        hub.input(a, ViewerMsg::Release);
        assert!(matches!(hub.state_for(b), ServerMsg::State { you: true, .. }));
        assert!(hub.input(b, ViewerMsg::Text { text: "ciao".into() }));
        // Prima i messaggi per la codifica (modo zone, immagini intere).
        let mut got = Vec::new();
        while let Ok(m) = rx.try_recv() {
            if !matches!(m.msg, ViewerMsg::Patches { .. } | ViewerMsg::Refresh) {
                got.push(m.msg);
            }
        }
        assert_eq!(got, vec![ViewerMsg::Move { x: 0.1, y: 0.1 }, ViewerMsg::Text { text: "ciao".into() }]);
        // La seconda chiude: torna alla prima.
        hub.leave(b);
        assert!(matches!(hub.state_for(a), ServerMsg::State { you: true, .. }));
        // Una cattura vecchia non tocca quella nuova.
        let gen2 = hub.host_starting();
        assert!(!hub.host_out(gen, HostOut::Frame(Bytes::from_static(b"x"))));
        assert!(hub.host_out(gen2, HostOut::Msg(HostMsg::Window { title: "t".into(), w: 3, h: 2 })));
    }
}
