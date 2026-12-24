//! **Scanner di rete senza driver** (eSCL, scansione di rete standard, dalla 0.3.9).
//!
//! Ogni scanner AutoShare (anche la parte scanner di una multifunzione) per
//! cui è attiva l'opzione si presenta in rete come uno scanner eSCL,
//! annunciato con mDNS (`_uscan._tcp`). Così si scansiona senza driver e
//! senza LanUSB da Windows 10/11 («Aggiungi scanner»), da macOS (Acquisizione
//! immagine), da Linux (sane-airscan) e da telefoni e tablet.
//!
//! Le scansioni entrano nella stessa coda AutoShare delle postazioni, a nome
//! «eSCL <indirizzo>»; sul piano l'originale si considera già messo (chi usa
//! eSCL ha appena premuto «Scansiona»). Il protocollo è quello pubblicato da
//! Mopria; nessun codice di altri progetti.
//!
//! Solo dalla rete locale (indirizzi privati, link-local, CGNAT/Tailscale):
//! chi scansiona non si autentica, come con uno scanner di rete vero.

use crate::server::Server;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::Router;
use lanusb_core::autoshare::jobs::{JobId, JobState};
use lanusb_core::autoshare::scan::{ColorMode, ScanArea, ScanCaps, ScanFormat, ScanSettings, ScanSource};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const NS: &str = r#"xmlns:scan="http://schemas.hp.com/imaging/escl/2011/05/03" xmlns:pwg="http://www.pwg.org/schemas/2010/12/sm""#;
/// Quanto aspetta NextDocument prima di dire «ancora occupato» (503).
const WAIT_DOC: Duration = Duration::from_secs(20);
/// Ad alta risoluzione una passata dura minuti e alcuni programmi si
/// arrendono dopo pochi «ancora occupato»: si risponde più di rado.
const WAIT_DOC_SLOW: Duration = Duration::from_secs(90);

/// Vetro in trecentesimi di pollice (l'unità di eSCL).
fn bed(c: &ScanCaps) -> (u32, u32) {
    let u = |mm: f64| (mm / 25.4 * 300.0).round() as u32;
    (u(c.width_mm), u(c.height_mm))
}

/// Nome breve e stabile di un dispositivo nell'indirizzo eSCL.
pub fn escl_id(key: &str) -> String {
    format!("{:08x}", crc32fast::hash(key.as_bytes()))
}

/// Lavoro eSCL: chi l'ha chiesto e se il documento è già stato preso.
struct EsclJob {
    device: String,
    client: String,
    served: usize,
    /// Alta risoluzione: la passata può durare minuti.
    slow: bool,
    at: Instant,
}

fn jobs() -> &'static Mutex<HashMap<JobId, EsclJob>> {
    static J: OnceLock<Mutex<HashMap<JobId, EsclJob>>> = OnceLock::new();
    J.get_or_init(Default::default)
}

pub fn routes() -> Router<Arc<Server>> {
    Router::new()
        .route("/eSCL/{dev}/ScannerCapabilities", get(capabilities))
        .route("/eSCL/{dev}/ScannerStatus", get(status))
        .route("/eSCL/{dev}/ScanJobs", post(create_job))
        .route("/eSCL/{dev}/ScanJobs/{job}/NextDocument", get(next_document))
        .route("/eSCL/{dev}/ScanJobs/{job}", delete(delete_job))
}

/// Solo dalla rete locale.
fn local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local() || (v.octets()[0] == 100 && (v.octets()[1] & 0xC0) == 64),
        IpAddr::V6(v) => v.is_loopback() || (v.segments()[0] & 0xfe00) == 0xfc00 || (v.segments()[0] & 0xffc0) == 0xfe80 || v.to_ipv4_mapped().is_some_and(|m| local(IpAddr::V4(m))),
    }
}

fn xml(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], body).into_response()
}

fn refuse(addr: &SocketAddr) -> Option<Response> {
    (!local(addr.ip())).then(|| StatusCode::FORBIDDEN.into_response())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Descrizione dello scanner: piano (e alimentatore, se c'è), colori,
/// formati e risoluzioni che la coda AutoShare sa fare.
pub fn capabilities_xml(name: &str, uuid: &str, feeder: bool, c: &ScanCaps) -> String {
    let (max_w, max_h) = bed(c);
    let max_dpi = c.max_dpi();
    // 16 bit per canale: solo se lo scanner li ha (arrivano in PNG o TIFF).
    let deep = if c.deep { "<scan:ColorMode>RGB48</scan:ColorMode><scan:ColorMode>Grayscale16</scan:ColorMode>" } else { "" };
    let tiff = if c.deep { ("<pwg:DocumentFormat>image/tiff</pwg:DocumentFormat>", "<scan:DocumentFormatExt>image/tiff</scan:DocumentFormatExt>") } else { ("", "") };
    let profile = {
        let res: String = c.resolutions.iter().map(|r| format!("<scan:DiscreteResolution><scan:XResolution>{r}</scan:XResolution><scan:YResolution>{r}</scan:YResolution></scan:DiscreteResolution>")).collect();
        format!(
            "<scan:SettingProfiles><scan:SettingProfile>\
<scan:ColorModes><scan:ColorMode>RGB24</scan:ColorMode><scan:ColorMode>Grayscale8</scan:ColorMode><scan:ColorMode>BlackAndWhite1</scan:ColorMode>{deep}</scan:ColorModes>\
<scan:ContentTypes><pwg:ContentType>Photo</pwg:ContentType><pwg:ContentType>Text</pwg:ContentType><pwg:ContentType>TextAndPhoto</pwg:ContentType></scan:ContentTypes>\
<scan:DocumentFormats>\
<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><pwg:DocumentFormat>application/pdf</pwg:DocumentFormat><pwg:DocumentFormat>image/png</pwg:DocumentFormat>{}\
<scan:DocumentFormatExt>image/jpeg</scan:DocumentFormatExt><scan:DocumentFormatExt>application/pdf</scan:DocumentFormatExt><scan:DocumentFormatExt>image/png</scan:DocumentFormatExt>{}\
</scan:DocumentFormats>\
<scan:SupportedResolutions><scan:DiscreteResolutions>{res}</scan:DiscreteResolutions></scan:SupportedResolutions>\
<scan:ColorSpaces><scan:ColorSpace>sRGB</scan:ColorSpace></scan:ColorSpaces>\
</scan:SettingProfile></scan:SettingProfiles>",
            tiff.0, tiff.1
        )
    };
    let caps = |tag: &str| {
        format!(
            "<scan:{tag}><scan:MinWidth>16</scan:MinWidth><scan:MaxWidth>{max_w}</scan:MaxWidth><scan:MinHeight>16</scan:MinHeight><scan:MaxHeight>{max_h}</scan:MaxHeight>\
<scan:MaxScanRegions>1</scan:MaxScanRegions>{profile}\
<scan:SupportedIntents><scan:Intent>Document</scan:Intent><scan:Intent>TextAndGraphic</scan:Intent><scan:Intent>Photo</scan:Intent><scan:Intent>Preview</scan:Intent></scan:SupportedIntents>\
<scan:MaxOpticalXResolution>{max_dpi}</scan:MaxOpticalXResolution><scan:MaxOpticalYResolution>{max_dpi}</scan:MaxOpticalYResolution></scan:{tag}>"
        )
    };
    let two = if c.duplex { caps("AdfDuplexInputCaps") } else { String::new() };
    let adf = if feeder { format!("<scan:Adf><scan:AdfSimplexInputCaps>{}</scan:AdfSimplexInputCaps></scan:Adf>", caps("AdfSimplexInputCaps").trim_start_matches("<scan:AdfSimplexInputCaps>").trim_end_matches("</scan:AdfSimplexInputCaps>")).replace("</scan:Adf>", &format!("{two}</scan:Adf>")) } else { String::new() };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><scan:ScannerCapabilities {NS}><pwg:Version>2.63</pwg:Version><pwg:MakeAndModel>{}</pwg:MakeAndModel><pwg:SerialNumber>{uuid}</pwg:SerialNumber><scan:UUID>{uuid}</scan:UUID><scan:Platen>{}</scan:Platen>{adf}</scan:ScannerCapabilities>"#,
        esc(name),
        caps("PlatenInputCaps"),
    )
}

/// Testo del primo elemento `name` (con o senza prefisso), es. `XResolution`.
fn tag<'a>(x: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = x[from..].find(name).map(|i| i + from) {
        let before = x[..i].chars().last();
        let open = x[..i].rfind('<');
        let after = x[i + name.len()..].chars().next();
        // `<name>` o `<pre:name>`, non `</...>` né un nome più lungo.
        let ok = matches!(before, Some('<') | Some(':')) && matches!(after, Some('>') | Some(' ')) && open.is_some_and(|o| !x[o..i].contains('/') && !x[o..i].contains('>'));
        if ok {
            let start = x[i..].find('>')? + i + 1;
            let end = x[start..].find('<')? + start;
            return Some(x[start..end].trim());
        }
        from = i + name.len();
    }
    None
}

/// Richiesta eSCL → impostazioni della coda AutoShare.
pub fn settings_from(x: &str, c: &ScanCaps) -> ScanSettings {
    let (max_w, max_h) = bed(c);
    let num = |n: &str| tag(x, n).and_then(|v| v.parse::<u32>().ok());
    let dpi = num("XResolution").unwrap_or(300);
    let dpi = c.nearest_dpi(dpi);
    let color = match tag(x, "ColorMode") {
        Some("Grayscale8") | Some("Grayscale16") => ColorMode::Gray,
        Some("BlackAndWhite1") => ColorMode::BlackWhite,
        _ => ColorMode::Color,
    };
    let fmt = tag(x, "DocumentFormatExt").or_else(|| tag(x, "DocumentFormat")).unwrap_or("image/jpeg");
    let mut format = match fmt {
        "application/pdf" => ScanFormat::Pdf,
        "image/png" => ScanFormat::Png,
        "image/tiff" => ScanFormat::Tiff,
        _ => ScanFormat::Jpeg,
    };
    if color == ColorMode::BlackWhite && format == ScanFormat::Jpeg {
        format = ScanFormat::Png;
    }
    let source = match tag(x, "InputSource") {
        Some("Feeder") | Some("Adf") => ScanSource::Feeder,
        _ => ScanSource::Flatbed,
    };
    // Trecentesimi di pollice → millimetri. Tutta l'area = nessun ritaglio.
    let mm = |v: u32| v as f64 * 25.4 / 300.0;
    let area = match (num("Width"), num("Height")) {
        (Some(w), Some(h)) if w > 0 && h > 0 && (w < max_w || h < max_h || num("XOffset").unwrap_or(0) > 0 || num("YOffset").unwrap_or(0) > 0) => {
            Some(ScanArea { x_mm: mm(num("XOffset").unwrap_or(0)), y_mm: mm(num("YOffset").unwrap_or(0)), w_mm: mm(w), h_mm: mm(h) })
        }
        _ => None,
    };
    let preview = tag(x, "Intent") == Some("Preview");
    // 16 bit solo se chiesti, se lo scanner li ha e se il formato li tiene.
    let deep = c.deep && matches!(tag(x, "ColorMode"), Some("RGB48" | "Grayscale16")) && matches!(format, ScanFormat::Png | ScanFormat::Tiff);
    let bit_depth = match color {
        ColorMode::BlackWhite => 1,
        _ if deep => 16,
        _ => 8,
    };
    ScanSettings { source, dpi, color, bit_depth, area, format, preview, split: false, duplex: tag(x, "Duplex") == Some("true") && source == ScanSource::Feeder, skip_blank: false }
}

async fn capabilities(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(dev): Path<String>) -> Response {
    if let Some(r) = refuse(&addr) {
        return r;
    }
    match s.escl_device(&dev) {
        Some(d) => {
            let c = caps_of(&s, &d.key).await;
            let feeder = if c.sources.is_empty() { d.feeder } else { c.sources.contains(&ScanSource::Feeder) };
            xml(capabilities_xml(&d.name, &uuid_for(&d.key), feeder, &c))
        }
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Capacità dello scanner senza far aspettare troppo chi le chiede: se il
/// driver è lento si risponde con valori prudenti e quelli veri arrivano alla
/// domanda successiva.
async fn caps_of(s: &Arc<Server>, key: &str) -> ScanCaps {
    let (s, key) = (s.clone(), key.to_string());
    let ask = tokio::task::spawn_blocking(move || s.escl_caps(&key));
    match tokio::time::timeout(Duration::from_secs(8), ask).await {
        Ok(Ok(c)) => c,
        _ => ScanCaps::default(),
    }
}

/// UUID stabile dal nome del dispositivo.
pub fn uuid_for(key: &str) -> String {
    let a = crc32fast::hash(key.as_bytes());
    let b = crc32fast::hash(format!("lanusb-{key}").as_bytes());
    let c = crc32fast::hash(format!("escl-{key}").as_bytes());
    let d = crc32fast::hash(format!("{key}-scan").as_bytes());
    format!("{a:08x}-{:04x}-4{:03x}-a{:03x}-{:04x}{d:08x}", b >> 16, b & 0xfff, c >> 20, c & 0xffff)
}

async fn status(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(dev): Path<String>) -> Response {
    if let Some(r) = refuse(&addr) {
        return r;
    }
    let Some(d) = s.escl_device(&dev) else { return StatusCode::NOT_FOUND.into_response() };
    let mut busy = false;
    let mut list = String::new();
    {
        let mut j = jobs().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // I lavori si ricordano per 5 minuti (come chiede la PWG).
        j.retain(|_, e| e.at.elapsed() < Duration::from_secs(300));
        for (id, e) in j.iter().filter(|(_, e)| e.device == d.key) {
            let st = s.escl_job(*id).map(|v| v.state).unwrap_or(JobState::Cancelled);
            let (state, reason) = match st {
                JobState::Done => ("Completed", "JobCompletedSuccessfully"),
                JobState::Failed { .. } => ("Aborted", "JobCanceledBySystem"),
                JobState::Cancelled => ("Canceled", "JobCanceledByUser"),
                _ => {
                    busy = true;
                    ("Processing", "JobScanning")
                }
            };
            let done = u8::from(st == JobState::Done && e.served == 0);
            list.push_str(&format!(
                "<scan:JobInfo><pwg:JobUri>/eSCL/{dev}/ScanJobs/{}</pwg:JobUri><pwg:JobUuid>{}</pwg:JobUuid><scan:Age>{}</scan:Age><pwg:ImagesCompleted>{}</pwg:ImagesCompleted><pwg:ImagesToTransfer>{done}</pwg:ImagesToTransfer><pwg:JobState>{state}</pwg:JobState><pwg:JobStateReasons><pwg:JobStateReason>{reason}</pwg:JobStateReason></pwg:JobStateReasons></scan:JobInfo>",
                id.0,
                id.0,
                e.at.elapsed().as_secs(),
                u8::from(st == JobState::Done)
            ));
        }
    }
    let state = if busy { "Processing" } else { "Idle" };
    xml(format!(r#"<?xml version="1.0" encoding="UTF-8"?><scan:ScannerStatus {NS}><pwg:Version>2.63</pwg:Version><pwg:State>{state}</pwg:State><scan:AdfState>ScannerAdfLoaded</scan:AdfState><scan:Jobs>{list}</scan:Jobs></scan:ScannerStatus>"#))
}

async fn create_job(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path(dev): Path<String>, body: String) -> Response {
    if let Some(r) = refuse(&addr) {
        return r;
    }
    let Some(d) = s.escl_device(&dev) else { return StatusCode::NOT_FOUND.into_response() };
    let settings = settings_from(&body, &caps_of(&s, &d.key).await);
    let slow = settings.dpi > 600;
    let client = format!("eSCL {}", addr.ip().to_canonical());
    let job = match s.escl_submit(&d.key, &client, settings) {
        Ok(j) => j,
        Err(e) => {
            tracing::info!("eSCL: scansione rifiutata su {}: {e}", d.name);
            return (StatusCode::SERVICE_UNAVAILABLE, e).into_response();
        }
    };
    tracing::info!("eSCL: {client} scansiona su {}", d.name);
    jobs().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(job, EsclJob { device: d.key.clone(), client: client.clone(), served: 0, slow, at: Instant::now() });
    // Sul piano l'originale c'è già: si conferma da soli quando tocca a noi.
    let s2 = s.clone();
    tokio::spawn(async move {
        let end = Instant::now() + Duration::from_secs(1800);
        while Instant::now() < end {
            match s2.escl_job(job).map(|v| v.state) {
                Some(JobState::WaitingConfirm) => {
                    let _ = s2.escl_confirm(job, &client);
                }
                Some(JobState::Queued | JobState::Running) => {}
                _ => break,
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    });
    let mut h = HeaderMap::new();
    if let Ok(v) = format!("/eSCL/{dev}/ScanJobs/{}", job.0).parse() {
        h.insert(header::LOCATION, v);
    }
    (StatusCode::CREATED, h).into_response()
}

fn job_id(job: &str) -> Option<JobId> {
    uuid::Uuid::parse_str(job).ok().map(JobId)
}

async fn next_document(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path((_dev, job)): Path<(String, String)>, headers: HeaderMap) -> Response {
    if let Some(r) = refuse(&addr) {
        return r;
    }
    let Some(id) = job_id(&job) else { return StatusCode::NOT_FOUND.into_response() };
    let Some((client, served, slow)) = jobs().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&id).map(|e| (e.client.clone(), e.served, e.slow)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let end = Instant::now() + if slow { WAIT_DOC_SLOW } else { WAIT_DOC };
    loop {
        match s.escl_job(id).map(|v| v.state) {
            Some(JobState::Done) => break,
            Some(JobState::Queued | JobState::Running | JobState::WaitingConfirm) if Instant::now() < end => tokio::time::sleep(Duration::from_millis(250)).await,
            Some(JobState::Queued | JobState::Running | JobState::WaitingConfirm) => return ([(header::RETRY_AFTER, "2")], StatusCode::SERVICE_UNAVAILABLE).into_response(),
            _ => return StatusCode::NOT_FOUND.into_response(),
        }
    }
    // Dall'alimentatore una pagina per richiesta; finite le pagine, 404.
    let Some((path, mime)) = s.escl_result(id, &client, served) else { return StatusCode::NOT_FOUND.into_response() };
    if let Some(e) = jobs().lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_mut(&id) {
        e.served += 1;
    }
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    crate::transfer::serve_file(&path, &name, Some(mime), &headers, false).await
}

async fn delete_job(State(s): State<Arc<Server>>, ConnectInfo(addr): ConnectInfo<SocketAddr>, Path((_dev, job)): Path<(String, String)>) -> Response {
    if let Some(r) = refuse(&addr) {
        return r;
    }
    let Some(id) = job_id(&job) else { return StatusCode::NOT_FOUND.into_response() };
    let Some(e) = jobs().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id) else { return StatusCode::NOT_FOUND.into_response() };
    // Ancora in corso: si annulla; già fatto: si dimentica soltanto.
    if e.served == 0 {
        s.escl_cancel(id, &e.client);
    }
    StatusCode::OK.into_response()
}

// ------------------------------------------------------------ annuncio in rete

/// Uno scanner da annunciare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announce {
    pub id: String,
    pub name: String,
    pub key: String,
    pub feeder: bool,
}

/// Annuncia con mDNS gli scanner eSCL attivi e toglie quelli spenti. Il
/// servizio mDNS parte solo quando c'è almeno uno scanner da annunciare.
pub async fn announce(s: Arc<Server>, port: u16, stop: Arc<std::sync::atomic::AtomicBool>) {
    let mut daemon: Option<mdns_sd::ServiceDaemon> = None;
    let mut live: HashMap<String, String> = HashMap::new();
    let host = format!("{}.local.", crate::escl::host_label(&s.name()));
    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
        let want = s.escl_announce();
        if !want.is_empty() && daemon.is_none() {
            match mdns_sd::ServiceDaemon::new() {
                Ok(d) => daemon = Some(d),
                Err(e) => tracing::warn!("eSCL: annuncio in rete non disponibile: {e}"),
            }
        }
        if let Some(d) = &daemon {
            live.retain(|id, full| {
                let keep = want.iter().any(|a| &a.id == id);
                if !keep {
                    let _ = d.unregister(full);
                }
                keep
            });
            let new: Vec<&Announce> = want.iter().filter(|a| !live.contains_key(&a.id)).collect();
            for a in new {
                // Le capacità si leggono subito, così sono pronte quando un
                // programma le chiede.
                let (s2, k) = (s.clone(), a.key.clone());
                tokio::task::spawn_blocking(move || s2.escl_caps(&k));
                let props: Vec<(&str, String)> = vec![
                    ("txtvers", "1".into()),
                    ("ty", a.name.clone()),
                    ("rs", format!("eSCL/{}", a.id)),
                    ("vers", "2.63".into()),
                    ("pdl", "application/pdf,image/jpeg,image/png".into()),
                    ("cs", "color,grayscale,binary".into()),
                    ("is", if a.feeder { "platen,adf".into() } else { "platen".into() }),
                    ("duplex", "F".into()),
                    ("UUID", uuid_for(&a.key)),
                    ("note", "LanUSB".into()),
                ];
                let props: Vec<(&str, &str)> = props.iter().map(|(k, v)| (*k, v.as_str())).collect();
                let name = format!("{} (LanUSB)", a.name);
                match mdns_sd::ServiceInfo::new("_uscan._tcp.local.", &name, &host, "", port, &props[..]) {
                    Ok(info) => {
                        let info = info.enable_addr_auto();
                        let full = info.get_fullname().to_string();
                        if d.register(info).is_ok() {
                            tracing::info!("eSCL: «{}» annunciato in rete come scanner", a.name);
                            live.insert(a.id.clone(), full);
                        }
                    }
                    Err(e) => tracing::warn!("eSCL: annuncio di «{}» non riuscito: {e}", a.name),
                }
            }
            if want.is_empty() {
                // Prima gli addii in rete, poi si spegne il servizio mDNS.
                tokio::time::sleep(Duration::from_secs(1)).await;
                if let Some(d) = daemon.take() {
                    let _ = d.shutdown();
                }
                live.clear();
            }
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
    if let Some(d) = daemon {
        for full in live.values() {
            let _ = d.unregister(full);
        }
        let _ = d.shutdown();
    }
}

/// Nome dell'host per mDNS: solo lettere, cifre e trattini.
pub fn host_label(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "lanusb".into()
    } else {
        format!("{s}-lanusb")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scan_settings() {
        let x = r#"<?xml version="1.0"?><scan:ScanSettings xmlns:scan="x" xmlns:pwg="y"><pwg:Version>2.0</pwg:Version>
<pwg:ScanRegions><pwg:ScanRegion><pwg:Height>1500</pwg:Height><pwg:Width>1200</pwg:Width><pwg:XOffset>300</pwg:XOffset><pwg:YOffset>0</pwg:YOffset></pwg:ScanRegion></pwg:ScanRegions>
<pwg:InputSource>Platen</pwg:InputSource><scan:ColorMode>Grayscale8</scan:ColorMode><scan:XResolution>290</scan:XResolution><scan:YResolution>300</scan:YResolution>
<pwg:DocumentFormat>image/jpeg</pwg:DocumentFormat><scan:DocumentFormatExt>application/pdf</scan:DocumentFormatExt></scan:ScanSettings>"#;
        let s = settings_from(x, &ScanCaps::default());
        assert_eq!(s.dpi, 300);
        assert_eq!(s.color, ColorMode::Gray);
        assert_eq!(s.format, ScanFormat::Pdf);
        assert_eq!(s.source, ScanSource::Flatbed);
        let a = s.area.unwrap();
        assert!((a.x_mm - 25.4).abs() < 0.01 && (a.w_mm - 101.6).abs() < 0.01 && (a.h_mm - 127.0).abs() < 0.01);
        // Alimentatore, bianco e nero (niente JPEG a 1 bit), tutta l'area.
        let s = settings_from("<ScanSettings><InputSource>Feeder</InputSource><ColorMode>BlackAndWhite1</ColorMode><Width>2550</Width><Height>3508</Height><DocumentFormat>image/jpeg</DocumentFormat></ScanSettings>", &ScanCaps::default());
        assert_eq!((s.source, s.color, s.format, s.area, s.bit_depth), (ScanSource::Feeder, ColorMode::BlackWhite, ScanFormat::Png, None, 1));
        s.validate().unwrap();
    }

    #[test]
    fn tag_skips_longer_names_and_closing_tags() {
        assert_eq!(tag("<a:Width2>1</a:Width2><a:Width>5</a:Width>", "Width"), Some("5"));
        assert_eq!(tag("<x>no</x>", "Width"), None);
    }

    #[test]
    fn capabilities_are_well_formed() {
        let x = capabilities_xml("EPSON ET-2850 & co", &uuid_for("k"), true, &ScanCaps::default());
        assert!(x.contains("<pwg:MakeAndModel>EPSON ET-2850 &amp; co</pwg:MakeAndModel>"));
        assert!(x.contains("<scan:Adf><scan:AdfSimplexInputCaps><scan:MinWidth>"));
        assert_eq!(x.matches("<scan:SettingProfiles>").count(), 2);
        assert_eq!(x.matches('<').count(), x.matches('>').count());
        assert!(!capabilities_xml("V700", "u", false, &ScanCaps::default()).contains("Adf"));
        assert_eq!(uuid_for("k").len(), 36);
        assert_eq!(escl_id("k").len(), 8);
    }

    /// Scanner fotografico: risoluzioni, vetro e 16 bit veri, non quelli di
    /// una multifunzione qualsiasi.
    #[test]
    fn declares_and_uses_the_real_scanner() {
        let c = ScanCaps { known: true, resolutions: vec![300, 1200, 6400], deep: true, width_mm: 215.9, height_mm: 297.18, sources: vec![ScanSource::Flatbed], duplex: false };
        let x = capabilities_xml("V700", "u", false, &c);
        assert!(x.contains("<scan:XResolution>6400</scan:XResolution>") && x.contains("<scan:MaxOpticalXResolution>6400<"));
        assert!(x.contains("RGB48") && x.contains("<scan:MaxHeight>3510</scan:MaxHeight>"));
        let ask = |mode: &str, fmt: &str| settings_from(&format!("<s><ColorMode>{mode}</ColorMode><XResolution>1200</XResolution><Width>600</Width><Height>300</Height><DocumentFormat>{fmt}</DocumentFormat></s>"), &c);
        let s = ask("RGB48", "image/png");
        assert_eq!((s.dpi, s.bit_depth), (1200, 16));
        s.validate().unwrap();
        assert_eq!(ask("RGB48", "image/jpeg").bit_depth, 8);
        assert_eq!(ask("RGB24", "image/png").bit_depth, 8);
        assert!(!capabilities_xml("ET", "u", false, &ScanCaps::default()).contains("RGB48"));
    }

    #[test]
    fn only_local_network() {
        for ip in ["192.168.1.5", "10.0.0.2", "172.16.4.4", "127.0.0.1", "169.254.1.1", "100.100.1.1", "fe80::1", "fd00::5", "::ffff:192.168.0.9"] {
            assert!(local(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.200.1.1", "2001:db8::1", "::ffff:1.1.1.1"] {
            assert!(!local(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn host_names() {
        assert_eq!(host_label("PC Ufficio"), "PC-Ufficio-lanusb");
        assert_eq!(host_label("··"), "lanusb");
    }
}
