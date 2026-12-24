//! **Webcam per OBS e programmi di registrazione** sulla postazione
//! (`lanusb webcam DISPOSITIVO --serve`): un piccolo server solo su
//! 127.0.0.1 che porta il video della webcam del server.
//!
//! * `http://127.0.0.1:PORTA/` — pagina per la **Sorgente browser** di OBS:
//!   trasmissione adattiva, decodifica H.264/H.265/AV1 nel chip video del
//!   PC, sempre l'immagine più recente (nessun ritardo che si accumula).
//!   Funziona anche dove la webcam virtuale non c'è (macOS).
//! * `http://127.0.0.1:PORTA/video.mjpeg` — **Sorgente multimediale** di
//!   OBS, VLC, ffmpeg (MJPEG, si adatta alla rete).
//! * `http://127.0.0.1:PORTA/snapshot.jpg` — un'immagine.
//! * `http://127.0.0.1:PORTA/audio.wav` — l'audio (microfoni, schede audio,
//!   schede di acquisizione) per la **Sorgente multimediale** di OBS o VLC.
//!
//! In alternativa OBS vede «LanUSB Webcam» come dispositivo di acquisizione
//! video (`lanusb webcam … --to virtual`, Windows e Linux).

use crate::client::ApiClient;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::collections::HashMap;
use std::sync::Arc;

struct Obs {
    api: ApiClient,
    key: String,
    client: String,
    port: u16,
    name: String,
    video: bool,
    audio: bool,
}

/// Cosa offre il dispositivo.
#[derive(Debug, Clone, Copy)]
pub struct Offer {
    pub video: bool,
    pub audio: bool,
}

/// Porta fissa per ogni dispositivo (OBS la ricorda tra un avvio e l'altro).
pub fn default_port(key: &str) -> u16 {
    let h = key.bytes().fold(2166136261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16777619));
    47800 + (h % 200) as u16
}

const PAGE: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><title>LanUSB · NAME</title>
<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}canvas{width:100vw;height:100vh;object-fit:contain;display:block}
#i{position:fixed;left:8px;bottom:6px;font:12px sans-serif;color:#fff;text-shadow:0 0 3px #000}</style></head>
<body><canvas id="v"></canvas><div id="i"></div>
<script src="/player.js"></script><script src="/start.js"></script></body></html>"#;

/// Avvio del lettore: con `#info` nell'indirizzo mostra le statistiche.
const START: &str = r#"'use strict';
const info = document.getElementById('i');
const start = () => videoPlayer(document.getElementById('v'), {
  stream: (accept, sid) => `/stream?sid=${sid}${accept.length ? '&accept=' + accept.join(',') : ''}`,
  feedback: '/feedback',
}, {
  onInfo: (t) => { info.textContent = location.hash === '#info' ? t : ''; },
  // Il server si è fermato o la rete è caduta: si riprova da soli.
  onError: (m) => { info.textContent = m; setTimeout(() => location.reload(), 3000); },
  onLive: () => {},
});
start();
"#;

/// Avvia il server per OBS e resta acceso finché `stop` non finisce.
pub async fn serve(api: ApiClient, key: &str, client: &str, name: &str, offer: Offer, port: u16, stop: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    let port = if port == 0 { default_port(key) } else { port };
    let listener = match tokio::net::TcpListener::bind(("127.0.0.1", port)).await {
        Ok(l) => l,
        // Porta occupata (un altro programma): una qualsiasi.
        Err(_) => tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?,
    };
    let port = listener.local_addr()?.port();
    let st = Arc::new(Obs { api, key: key.to_string(), client: client.to_string(), port, name: name.to_string(), video: offer.video, audio: offer.audio });
    let app = Router::new()
        .route("/", get(page))
        .route("/player.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], crate::gui::PLAYER_JS) }))
        .route("/start.js", get(|| async { ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], START) }))
        .route("/stream", get(stream))
        .route("/video.mjpeg", get(mjpeg))
        .route("/feedback", post(feedback))
        .route("/snapshot.jpg", get(snapshot))
        .route("/audio.wav", get(audio))
        .layer(axum::middleware::from_fn_with_state(st.clone(), only_local))
        .with_state(st);
    if offer.video {
        lanusb_core::tr!(
            println!("Per OBS: «Sorgente browser» http://127.0.0.1:{port}/ · «Sorgente multimediale» http://127.0.0.1:{port}/video.mjpeg (CTRL+C per fermare)"),
            println!("For OBS: \"Browser source\" http://127.0.0.1:{port}/ · \"Media source\" http://127.0.0.1:{port}/video.mjpeg (CTRL+C to stop)")
        );
    }
    if offer.audio {
        lanusb_core::tr!(
            println!("Audio per OBS e VLC: «Sorgente multimediale» http://127.0.0.1:{port}/audio.wav"),
            println!("Audio for OBS and VLC: \"Media source\" http://127.0.0.1:{port}/audio.wav")
        );
    }
    axum::serve(crate::net::quick(listener), app).with_graceful_shutdown(stop).await?;
    Ok(())
}

/// Solo con l'indirizzo locale: una pagina web che punta a 127.0.0.1 con un
/// altro nome (DNS rebinding) non arriva al video.
async fn only_local(State(s): State<Arc<Obs>>, req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    if host != format!("127.0.0.1:{}", s.port) && host != format!("localhost:{}", s.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(req).await
}

async fn page(State(s): State<Arc<Obs>>) -> Response {
    let name: String = s.name.chars().filter(|c| !"<>&\"'".contains(*c)).collect();
    if !s.video {
        // Solo audio (microfoni, schede audio): la Sorgente browser di OBS
        // cattura l'audio della pagina.
        let page = format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>LanUSB · {name}</title></head><body style=\"background:#000;color:#fff;font:14px sans-serif\"><p>{name}</p><audio src=\"/audio.wav\" autoplay controls></audio></body></html>");
        return ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], page).into_response();
    }
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], PAGE.replace("NAME", &name)).into_response()
}

/// Il flusso del server così com'è (la pagina lo decodifica).
async fn relay(s: &Obs, mut q: Vec<(&'static str, String)>) -> Response {
    q.push(("client", s.client.clone()));
    match s.api.video_request(&s.key, &q).await {
        Ok(r) => {
            let ct = r.headers().get(header::CONTENT_TYPE).cloned();
            let mut h = HeaderMap::new();
            if let Some(ct) = ct {
                h.insert(header::CONTENT_TYPE, ct);
            }
            h.insert(header::CACHE_CONTROL, "no-store".parse().expect("valore valido"));
            (h, Body::from_stream(r.bytes_stream())).into_response()
        }
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn stream(State(s): State<Arc<Obs>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut p = Vec::new();
    for k in ["sid", "accept", "max_h", "fps"] {
        if let Some(v) = q.get(k) {
            p.push((k, v.clone()));
        }
    }
    relay(&s, p).await
}

/// MJPEG (adattivo): lo leggono OBS, VLC e ffmpeg senza altro.
async fn mjpeg(State(s): State<Arc<Obs>>, Query(q): Query<HashMap<String, String>>) -> Response {
    let mut p = Vec::new();
    for k in ["max_h", "fps"] {
        if let Some(v) = q.get(k) {
            p.push((k, v.clone()));
        }
    }
    relay(&s, p).await
}

async fn feedback(State(s): State<Arc<Obs>>, Json(body): Json<serde_json::Value>) -> StatusCode {
    s.api.video_feedback(&s.key, &s.client, &body).await;
    StatusCode::NO_CONTENT
}

/// L'audio del server come WAV senza fine (ritardo basso: OBS lo legge con
/// ffmpeg; in «Sorgente multimediale» togliere «Locale» e mettere l'indirizzo).
async fn audio(State(s): State<Arc<Obs>>, Query(q): Query<HashMap<String, String>>) -> Response {
    if !s.audio {
        return (StatusCode::NOT_FOUND, lanusb_core::tr!("questo dispositivo non ha audio", "this device has no audio")).into_response();
    }
    let f = lanusb_core::audio::AudioFormat::from_query(q.get("rate").and_then(|v| v.parse().ok()), q.get("channels").and_then(|v| v.parse().ok()), q.get("bits").and_then(|v| v.parse().ok()));
    match s.api.audio_request(&s.key, &s.client, &f, false).await {
        Ok(r) => ([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "no-store")], Body::from_stream(r.bytes_stream())).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": e.to_string() }))).into_response(),
    }
}

async fn snapshot(State(s): State<Arc<Obs>>) -> Response {
    match s.api.snapshot(&s.key, &s.client).await {
        Ok(j) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "no-store")], j).into_response(),
        Err(e) => (StatusCode::SERVICE_UNAVAILABLE, e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn ports_are_stable_and_in_range() {
        let a = super::default_port("1-4");
        assert_eq!(a, super::default_port("1-4"));
        assert!((47800..48000).contains(&a));
    }
}
