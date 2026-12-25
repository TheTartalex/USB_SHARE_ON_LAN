//! Protezione delle richieste HTTP: un errore interno (panic) in una
//! richiesta diventa una risposta 500 e una riga nel log, senza fermare il
//! server né le altre postazioni. Ogni richiesta che cambia qualcosa, fallisce
//! o è lenta finisce nel log.

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::time::{Duration, Instant};

const SLOW: Duration = Duration::from_secs(3);

/// Richieste riuscite che ogni PC ripete di continuo: le attese lunghe
/// (rispondono dopo 25 s se non succede niente) e il rinnovo dell'accesso.
/// Riempivano quasi tutto il registro del server, spingendo fuori il resto.
fn routine(method: &axum::http::Method, path: &str, st: StatusCode) -> bool {
    st.is_success()
        && (*method == axum::http::Method::GET && ["/api/v1/events", "/api/v1/post", "/api/v1/agent/launches", "/api/v1/agent/streams"].contains(&path)
            || *method == axum::http::Method::POST && (path == "/api/v1/auth" || path.starts_with("/api/v1/sessions/") && path.ends_with("/heartbeat")))
}

pub async fn layer(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip().to_string())
        .unwrap_or_default();
    let start = Instant::now();
    let res = match AssertUnwindSafe(next.run(req)).catch_unwind().await {
        Ok(r) => r,
        Err(p) => {
            let msg = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            tracing::error!("errore interno in {method} {path} da {peer}: {msg} (richiesta interrotta, il servizio continua)");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                axum::Json(serde_json::json!({ "error": lanusb_core::tr!(format!("errore interno: {msg}"), format!("internal error: {msg}")) })),
            )
                .into_response();
        }
    };
    // Interfaccia di un client: le sue operazioni le scrive già
    // `gui::log_operations`, con il motivo degli errori.
    if path.starts_with("/api/") && !path.starts_with("/api/v1/") && peer.is_empty() {
        return res;
    }
    let took = start.elapsed();
    let st = res.status();
    let ms = took.as_millis();
    if st.is_server_error() {
        tracing::warn!("{method} {path} da {peer} → {} ({ms} ms)", st.as_u16());
    } else if !routine(&method, &path, st) && (method != axum::http::Method::GET || st.is_client_error() || took >= SLOW) {
        tracing::info!("{method} {path} da {peer} → {} ({ms} ms)", st.as_u16());
    } else {
        tracing::debug!("{method} {path} da {peer} → {} ({ms} ms)", st.as_u16());
    }
    res
}

#[cfg(test)]
mod tests {
    use axum::routing::get;

    #[test]
    fn routine_requests_stay_out_of_the_log() {
        use axum::http::{Method, StatusCode};
        let r = |m: Method, p: &str, s: u16| super::routine(&m, p, StatusCode::from_u16(s).unwrap());
        assert!(r(Method::GET, "/api/v1/events", 200) && r(Method::GET, "/api/v1/agent/streams", 204));
        assert!(r(Method::POST, "/api/v1/auth", 200) && r(Method::POST, "/api/v1/sessions/x/heartbeat", 200));
        assert!(!r(Method::POST, "/api/v1/auth", 403), "gli accessi rifiutati si vedono");
        assert!(!r(Method::POST, "/api/v1/sessions/x/release", 204));
        assert!(!r(Method::GET, "/api/v1/devices", 200));
    }

    async fn boom() -> &'static str {
        panic!("prova")
    }

    #[tokio::test]
    async fn panic_becomes_500_and_server_keeps_going() {
        let app = axum::Router::new()
            .route("/boom", get(boom))
            .route("/ok", get(|| async { "ok" }))
            .layer(axum::middleware::from_fn(super::layer));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let c = reqwest::Client::new();
        let r = c.get(format!("http://{addr}/boom")).send().await.unwrap();
        assert_eq!(r.status(), 500);
        assert!(r.text().await.unwrap().contains("prova"));
        let r = c.get(format!("http://{addr}/ok")).send().await.unwrap();
        assert_eq!(r.text().await.unwrap(), "ok");
    }
}
