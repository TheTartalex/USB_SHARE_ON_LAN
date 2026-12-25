//! **Wi‑Fi per i clienti**: il server accende una sua rete ([`crate::apradio`])
//! e chi ci entra trova solo la pagina dei clienti.
//!
//! * Ogni nome di sito porta al server (DNS) e ogni pagina alla pagina del
//!   cartello scelto: il telefono se ne accorge e la apre da solo.
//! * Da quella rete il server non risponde ad altro: né dispositivi, né
//!   comandi, né abbinamento.
//! * Quando il cliente passa al suo browser, le prove
//!   di connessione del telefono ricevono la risposta che si aspettano: così
//!   non chiude la rete e non passa ai dati.

use super::{fail, guests, ApiErr};
use crate::apradio::{Network, Radio};
use crate::server::{AuthClient, Server};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Json;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Settings {
    pub on: bool,
    #[serde(flatten)]
    pub net: Network,
    /// Il cartello che si apre da solo.
    pub link: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
struct Now {
    /// `off`, `starting`, `waiting` (acceso, senza indirizzo), `on`, `error`.
    phase: &'static str,
    error: String,
    ip: Option<Ipv4Addr>,
    /// Perché la pagina non si apre da sola, se non può.
    manual: String,
    web: bool,
}

pub struct Hotspot {
    file: PathBuf,
    set: Mutex<Settings>,
    now: Mutex<Now>,
    /// Telefoni visti, e se per loro la connessione è «a posto».
    phones: Mutex<HashMap<IpAddr, (Instant, bool)>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// L'indirizzo del server sulla rete dei clienti, per chi non ha il server a portata.
static NET: Mutex<Option<Ipv4Addr>> = Mutex::new(None);

fn same_net(ip: Ipv4Addr, a: IpAddr) -> bool {
    matches!(a.to_canonical(), IpAddr::V4(a) if ip != a && !ip.is_loopback() && ip.octets()[..3] == a.octets()[..3])
}

/// Chi arriva dalla rete dei clienti: gli altri servizi non gli rispondono.
pub fn stranger(a: IpAddr) -> bool {
    let ip = *lock(&NET);
    ip.is_some_and(|ip| same_net(ip, a))
}

/// Un telefono che torna dopo tanto ricomincia da capo.
const REMEMBER: Duration = Duration::from_secs(20 * 60);

impl Hotspot {
    pub fn new(data_dir: &Path) -> Self {
        let file = data_dir.join("wifi-clienti.json");
        let set = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file, set: Mutex::new(set), now: Mutex::new(Now { phase: "off", ..Now::default() }), phones: Mutex::default() }
    }

    fn settings(&self) -> Settings {
        lock(&self.set).clone()
    }

    fn put(&self, s: Settings) -> std::io::Result<()> {
        lanusb_core::fsutil::write_atomic(&self.file, &serde_json::to_vec_pretty(&s)?)?;
        *lock(&self.set) = s;
        Ok(())
    }

    fn become_(&self, n: Now) {
        *lock(&NET) = n.ip;
        *lock(&self.now) = n;
    }

    /// Chi chiede arriva dalla rete dei clienti?
    pub fn inside(&self, a: IpAddr) -> bool {
        let ip = lock(&self.now).ip;
        ip.is_some_and(|ip| same_net(ip, a))
    }

    /// Le prove di connessione di questo telefono sono a posto?
    fn free(&self, a: IpAddr, set: Option<bool>) -> bool {
        let mut g = lock(&self.phones);
        g.retain(|_, (t, _)| t.elapsed() < REMEMBER);
        if g.len() > 5000 {
            g.clear();
        }
        let e = g.entry(a).or_insert((Instant::now(), false));
        e.0 = Instant::now();
        e.1 = set.unwrap_or(e.1);
        e.1
    }

    /// È un indirizzo di questa rete: sui cartelli normali non serve.
    pub fn is_mine(&self, url: &str) -> bool {
        lock(&self.now).ip.is_some_and(|ip| url.strip_prefix("http://").is_some_and(|u| u.split(':').next() == Some(&ip.to_string())))
    }

    /// L'indirizzo della pagina su questa rete, senza barra finale.
    fn base(&self, control: u16) -> Option<String> {
        let g = lock(&self.now);
        g.ip.map(|ip| if g.web { format!("http://{ip}") } else { format!("http://{ip}:{control}") })
    }

    pub fn view(&self, control: u16) -> serde_json::Value {
        let (s, n) = (self.settings(), lock(&self.now).clone());
        let phones = lock(&self.phones).values().filter(|(t, _)| t.elapsed() < REMEMBER).count();
        serde_json::json!({
            "supported": crate::apradio::supported(), "need_password": crate::apradio::NEEDS_PASSWORD, "can_pick": crate::apradio::CAN_PICK,
            "on": s.on, "ssid": s.net.ssid, "password": s.net.password, "iface": s.net.iface, "link": s.link,
            "phase": n.phase, "error": n.error, "manual": n.manual, "base": self.base(control), "phones": phones,
        })
    }
}

/// Dice al telefono che la rete va bene.
pub const FREE: &str = "/api/v1/c-free";

/// Percorsi che la rete dei clienti può aprire sul server.
fn customer_path(p: &str) -> bool {
    guests::public_path(p) || p.starts_with("/c/") || p == FREE || matches!(p, "/m/portal.css" | "/m/icon.svg" | "/m/guest.js" | "/m/guest.css")
}

/// Davanti a tutte le pagine del server: dalla rete dei clienti si apre solo
/// quella dei clienti.
pub async fn fence(State(s): State<Arc<Server>>, req: Request, next: axum::middleware::Next) -> Response {
    let from = req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
    match from {
        Some(a) if s.hotspot().inside(a) && !customer_path(req.uri().path()) => {
            if req.method() == Method::GET {
                landing(&s)
            } else {
                StatusCode::FORBIDDEN.into_response()
            }
        }
        _ => next.run(req).await,
    }
}

/// Il cartello scelto o, se non c'è più, il primo che riceve foto.
fn sign(s: &Server) -> Option<String> {
    let want = s.hotspot().settings().link;
    s.guests().landing(&want)
}

fn landing(s: &Server) -> Response {
    let no_store = [(header::CACHE_CONTROL, "no-store")];
    match (s.hotspot().base(s.portal_http_port()), sign(s)) {
        (Some(b), Some(id)) => (no_store, Redirect::temporary(&format!("{b}/c/{id}?wifi"))).into_response(),
        _ => (StatusCode::SERVICE_UNAVAILABLE, no_store, "LanUSB").into_response(),
    }
}

/// Quello che i telefoni e i PC si aspettano quando internet c'è.
fn probe(path: &str, host: &str) -> Option<Response> {
    let text = |t: &'static str, b: &'static str| Some(([(header::CONTENT_TYPE, t), (header::CACHE_CONTROL, "no-store")], b).into_response());
    match path {
        "/generate_204" | "/gen_204" => Some(StatusCode::NO_CONTENT.into_response()),
        "/hotspot-detect.html" | "/library/test/success.html" => text("text/html", "<HTML><HEAD><TITLE>Success</TITLE></HEAD><BODY>Success</BODY></HTML>"),
        "/connecttest.txt" => text("text/plain", "Microsoft Connect Test"),
        "/ncsi.txt" => text("text/plain", "Microsoft NCSI"),
        "/success.txt" | "/canonical.html" => text("text/plain", "success\n"),
        "/" if host.eq_ignore_ascii_case("captive.apple.com") => text("text/html", "<HTML><HEAD><TITLE>Success</TITLE></HEAD><BODY>Success</BODY></HTML>"),
        _ => None,
    }
}

async fn anything(State(s): State<Arc<Server>>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap, req: Request) -> Response {
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default().split(':').next().unwrap_or_default();
    if let Some(r) = s.hotspot().free(a.ip(), None).then(|| probe(req.uri().path(), host)).flatten() {
        return r;
    }
    landing(&s)
}

/// Il cliente passa al suo browser: per il telefono la rete va bene.
pub(super) async fn free(State(s): State<Arc<Server>>, ConnectInfo(a): ConnectInfo<SocketAddr>, h: HeaderMap) -> Result<StatusCode, ApiErr> {
    guests::own_page(&h)?;
    s.hotspot().free(a.ip(), Some(true));
    Ok(StatusCode::NO_CONTENT)
}

fn door(s: Arc<Server>) -> axum::Router {
    guests::guest_routes()
        .merge(super::guest_pages())
        .fallback(anything)
        .layer(axum::middleware::from_fn(crate::guard::layer))
        .with_state(s)
}

/// Risposta DNS: qualunque nome è `ip` (niente IPv6).
fn dns_answer(q: &[u8], ip: Ipv4Addr) -> Option<Vec<u8>> {
    // Una domanda sola, non una risposta.
    if q.len() < 17 || q[2] & 0xf8 != 0 || q[4..6] != [0, 1] {
        return None;
    }
    let mut i = 12;
    loop {
        let n = *q.get(i)? as usize;
        i += 1;
        if n == 0 {
            break;
        }
        if n > 63 {
            return None;
        }
        i += n;
    }
    let kind = u16::from_be_bytes([*q.get(i)?, *q.get(i + 1)?]);
    q.get(i + 3)?;
    let hit = matches!(kind, 1 | 255);
    let mut a = Vec::with_capacity(i + 20);
    a.extend_from_slice(&q[..2]);
    a.extend_from_slice(&[0x84 | (q[2] & 1), 0x80, 0, 1, 0, u8::from(hit), 0, 0, 0, 0]);
    a.extend_from_slice(&q[12..i + 4]);
    if hit {
        a.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 20, 0, 4]);
        a.extend_from_slice(&ip.octets());
    }
    Some(a)
}

async fn names(sock: tokio::net::UdpSocket, ip: Ipv4Addr) {
    let mut b = [0u8; 1500];
    loop {
        match sock.recv_from(&mut b).await {
            Ok((n, who)) => {
                if let Some(a) = dns_answer(&b[..n], ip) {
                    let _ = sock.send_to(&a, who).await;
                }
            }
            // Windows: il telefono di prima se n'è andato.
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// Tiene accesa la rete finché le impostazioni lo dicono.
pub fn spawn(s: Arc<Server>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _ = tokio::task::spawn_blocking(crate::apradio::cleanup).await;
        let h = s.hotspot();
        let wanted = || Some(h.settings()).filter(|w| w.on && s.portal_enabled());
        loop {
            let Some(w) = wanted() else {
                if lock(&h.now).phase != "off" {
                    h.become_(Now { phase: "off", ..Now::default() });
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            };
            h.become_(Now { phase: "starting", ..Now::default() });
            let net = w.net.clone();
            let got = tokio::task::spawn_blocking(move || Radio::start(&net)).await.unwrap_or_else(|e| Err(e.to_string()));
            let same = || wanted().is_some_and(|x| x.net == w.net);
            let error = match got {
                Ok(radio) => {
                    tracing::info!("rete Wi‑Fi dei clienti accesa");
                    keep(&s, radio, &same).await
                }
                Err(e) => Some(e),
            };
            let Some(error) = error else {
                tracing::info!("rete Wi‑Fi dei clienti spenta");
                continue;
            };
            tracing::warn!("rete Wi‑Fi dei clienti: {error}");
            h.become_(Now { phase: "error", error, ..Now::default() });
            for _ in 0..60 {
                if !same() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    })
}

/// `None` quando la si spegne, altrimenti perché è caduta.
async fn keep(s: &Arc<Server>, radio: Radio, same: &(impl Fn() -> bool + Sync)) -> Option<String> {
    let h = s.hotspot();
    h.become_(Now { phase: "waiting", ..Now::default() });
    let radio = Arc::new(Mutex::new(radio));
    let look = |r: Arc<Mutex<Radio>>| async move {
        let ask = move || {
            let mut r = lock(&r);
            (r.broken(), r.ip())
        };
        tokio::task::spawn_blocking(ask).await.unwrap_or_default()
    };
    let out = loop {
        if !same() {
            break None;
        }
        let (broken, ip) = look(radio.clone()).await;
        if broken.is_some() {
            break broken;
        }
        let Some(ip) = ip else {
            tokio::time::sleep(Duration::from_secs(1)).await;
            continue;
        };
        let web = bind(|| tokio::net::TcpListener::bind((ip, 80))).await;
        // Su Linux ai nomi pensa già NetworkManager.
        let dns = bind(|| tokio::net::UdpSocket::bind((ip, 53))).await;
        let manual = match (&web, &dns) {
            (Err(e), _) => tr!(format!("la porta 80 di questo PC è occupata ({e})"), format!("port 80 on this PC is in use ({e})")),
            (_, Err(e)) if !cfg!(target_os = "linux") => tr!(format!("la porta 53 di questo PC è occupata ({e})"), format!("port 53 on this PC is in use ({e})")),
            _ => String::new(),
        };
        if !manual.is_empty() {
            tracing::warn!("rete dei clienti: la pagina non si apre da sola: {manual}");
        }
        h.become_(Now { phase: "on", ip: Some(ip), web: web.is_ok(), manual, error: String::new() });
        let page = async {
            match web {
                Ok(l) => drop(axum::serve(l, door(s.clone()).into_make_service_with_connect_info::<SocketAddr>()).await),
                Err(_) => std::future::pending().await,
            }
        };
        let dns = async {
            match dns {
                Ok(u) => names(u, ip).await,
                Err(_) => std::future::pending().await,
            }
        };
        let watch = async {
            loop {
                tokio::time::sleep(Duration::from_secs(1)).await;
                if !same() {
                    return Some(None);
                }
                let (broken, now) = look(radio.clone()).await;
                if broken.is_some() {
                    return Some(broken);
                }
                if now != Some(ip) {
                    return None;
                }
            }
        };
        let end = tokio::select! {
            () = page => Some(Some("porta 80".to_string())),
            () = dns => None,
            w = watch => w,
        };
        if let Some(e) = end {
            break e;
        }
        h.become_(Now { phase: "waiting", ..Now::default() });
    };
    h.become_(Now { phase: if out.is_some() { "error" } else { "off" }, error: out.clone().unwrap_or_default(), ..Now::default() });
    lock(&h.phones).clear();
    let _ = tokio::task::spawn_blocking(move || drop(radio)).await;
    out
}

/// L'indirizzo appena nato può non essere ancora pronto.
async fn bind<T, F: std::future::Future<Output = std::io::Result<T>>>(f: impl Fn() -> F) -> std::io::Result<T> {
    let mut left = 10;
    loop {
        match f().await {
            Err(e) if left > 0 && e.kind() == std::io::ErrorKind::AddrNotAvailable => {
                left -= 1;
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
            r => return r,
        }
    }
}

/// Schede Wi‑Fi da scegliere, per la finestra delle impostazioni.
pub async fn cards(who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>) -> Result<Json<serde_json::Value>, ApiErr> {
    super::admin(&who, a)?;
    let v = tokio::task::spawn_blocking(crate::apradio::cards).await.unwrap_or_default();
    Ok(Json(serde_json::json!(v.into_iter().map(|(id, name, busy)| serde_json::json!({ "id": id, "name": name, "busy": busy })).collect::<Vec<_>>())))
}

/// Solo dalla finestra del server.
pub async fn set(State(s): State<Arc<Server>>, who: Option<axum::Extension<AuthClient>>, ConnectInfo(a): ConnectInfo<SocketAddr>, Json(mut b): Json<Settings>) -> Result<Json<serde_json::Value>, ApiErr> {
    super::admin(&who, a)?;
    b.net.ssid = b.net.ssid.trim().to_string();
    if b.on {
        if !crate::apradio::supported() {
            return Err(fail(StatusCode::BAD_REQUEST, tr!("su Mac non è disponibile", "not available on Mac")));
        }
        crate::apradio::check(&b.net).map_err(|e| fail(StatusCode::BAD_REQUEST, e))?;
        if s.guests().landing(&b.link).is_none() {
            return Err(fail(StatusCode::BAD_REQUEST, tr!("crea prima un cartello con «Ricevi foto»: è la pagina che si apre ai clienti", "first create a sign with “Receive photos”: it is the page customers will see")));
        }
    }
    let on = b.on;
    s.hotspot().put(b).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    // Si aspetta l'esito, senza tenere ferma la finestra troppo a lungo.
    for i in 0..100 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let p = lock(&s.hotspot().now).phase;
        if (on && i > 4 && matches!(p, "on" | "error")) || (!on && p == "off") || (p == "waiting" && i > 40) {
            break;
        }
    }
    Ok(Json(s.hotspot().view(s.portal_http_port())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_is_the_server() {
        let ip = Ipv4Addr::new(10, 77, 0, 1);
        let q = |t: u8| [&[7, 9, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0][..], b"\x07captive\x05apple\x03com\x00", &[0, t, 0, 1]].concat();
        let a = dns_answer(&q(1), ip).unwrap();
        assert_eq!((&a[..2], a[7], &a[a.len() - 4..]), (&[7u8, 9][..], 1, &ip.octets()[..]));
        // IPv6: il nome c'è ma senza indirizzo, così si usa IPv4 subito.
        let six = dns_answer(&q(28), ip).unwrap();
        assert_eq!((six[3] & 0x0f, six[7], six.len()), (0, 0, q(28).len()));
        assert!(dns_answer(&a, ip).is_none(), "una risposta non è una domanda");
        assert!(dns_answer(&[0; 12], ip).is_none() && dns_answer(&q(1)[..20], ip).is_none());
        let mut long = q(1);
        long[12] = 200;
        assert!(dns_answer(&long, ip).is_none());
    }

    #[test]
    fn customers_only_see_their_page() {
        for p in ["/c/abc", "/api/v1/c/abc/zip", "/m/guest.js"] {
            assert!(customer_path(p), "{p}");
        }
        for p in ["/", "/m/", "/api/v1/devices", "/api/v1/pair", "/api/v1/guests", "/api/v1/m/pair", "/eSCL/ScannerStatus"] {
            assert!(!customer_path(p), "{p}");
        }
    }

    #[test]
    fn who_is_on_the_customer_network() {
        let d = tempfile::tempdir().unwrap();
        let h = Hotspot::new(d.path());
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(!h.inside(ip("10.77.0.9")));
        h.become_(Now { phase: "on", ip: Some(Ipv4Addr::new(10, 77, 0, 1)), ..Now::default() });
        assert!(h.inside(ip("10.77.0.9")) && h.inside(ip("::ffff:10.77.0.9")));
        assert!(!h.inside(ip("10.77.0.1")) && !h.inside(ip("192.168.1.5")) && !h.inside(ip("127.0.0.1")));
        assert!(!h.free(ip("10.77.0.9"), None) && h.free(ip("10.77.0.9"), Some(true)) && h.free(ip("10.77.0.9"), None));
        let s = Settings { on: true, net: Network { ssid: "Foto".into(), password: "fotofoto".into(), iface: String::new() }, link: "a".into() };
        h.put(s.clone()).unwrap();
        assert_eq!(Hotspot::new(d.path()).settings(), s);
    }
}
