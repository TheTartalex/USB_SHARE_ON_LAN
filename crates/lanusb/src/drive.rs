//! Disco in AutoShare collegato come unità di rete sulla postazione.
//!
//! Il principale offre il disco in WebDAV (`/devices/K/dav/V`), ma solo
//! con l'accesso della postazione abbinata. Qui LanUSB apre un piccolo
//! inoltro su 127.0.0.1 che aggiunge l'accesso, e il sistema collega
//! quell'indirizzo come unità: lettera di unità su Windows, volume nel
//! Finder su macOS, posizione di rete (GVfs) su Linux.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};

use crate::client::ApiClient;

struct Fwd {
    api: ApiClient,
    key: String,
    client: String,
    vol: usize,
}

/// Intestazioni che valgono solo per un tratto della connessione.
const HOP: &[&str] = &["host", "authorization", "connection", "keep-alive", "transfer-encoding", "te", "trailer", "upgrade", "proxy-authorization", "proxy-authenticate"];

fn copy_headers(from: &HeaderMap) -> HeaderMap {
    let mut h = HeaderMap::new();
    for (k, v) in from {
        if !HOP.contains(&k.as_str()) {
            h.append(k.clone(), v.clone());
        }
    }
    h
}

async fn forward(axum::extract::State(f): axum::extract::State<Arc<Fwd>>, req: axum::extract::Request) -> Response {
    use futures_util::TryStreamExt;
    let (parts, body) = req.into_parts();
    let Ok(method) = reqwest::Method::from_bytes(parts.method.as_str().as_bytes()) else {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    };
    let path = parts.uri.path().to_string();
    let body = reqwest::Body::wrap_stream(body.into_data_stream().map_err(std::io::Error::other));
    match f.api.dav(&f.key, &f.client, f.vol, method, &path, copy_headers(&parts.headers), body).await {
        Ok(r) => {
            // Un 401 farebbe chiedere nome e password a Windows: l'accesso
            // si rinnova da solo (vedi `run`), qui basta «riprova».
            let status = if r.status() == reqwest::StatusCode::UNAUTHORIZED { StatusCode::SERVICE_UNAVAILABLE } else { StatusCode::from_u16(r.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY) };
            let headers = copy_headers(r.headers());
            let mut resp = Response::new(axum::body::Body::from_stream(r.bytes_stream()));
            *resp.status_mut() = status;
            *resp.headers_mut() = headers;
            resp
        }
        Err(e) => {
            tracing::warn!("unità di rete: {e}");
            (StatusCode::BAD_GATEWAY, e.to_string()).into_response()
        }
    }
}

/// Collega il disco e resta attivo finché `stop` finisce; poi scollega.
pub async fn run(api: ApiClient, key: String, client: String, vol: usize, label: String, letter: Option<char>, stop: impl std::future::Future<Output = ()>) -> anyhow::Result<()> {
    // Prima di collegare: il disco deve rispondere (permessi, volume).
    let info = api.storage(&key, &client).await?;
    if info.volumes.get(vol).is_none() {
        anyhow::bail!(lanusb_core::tr!(format!("il disco non ha il volume {}", vol + 1), format!("the disk has no volume {}", vol + 1)));
    }
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], 0))).await?;
    let port = listener.local_addr()?.port();
    let fwd = Arc::new(Fwd { api: api.clone(), key: key.clone(), client: client.clone(), vol });
    let app = axum::Router::new().fallback(forward).with_state(fwd);
    let server = tokio::spawn(async move { axum::serve(crate::net::quick(listener), app).await });
    // L'accesso al principale scade se non si usa: si tiene vivo (e si
    // rinnova se il principale è stato riavviato).
    let keep = {
        let (api, key, client) = (api.clone(), key.clone(), client.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(60)).await;
                if let Err(e) = api.storage(&key, &client).await {
                    tracing::warn!("unità di rete: il server non risponde ({e})");
                }
            }
        })
    };
    let mounted = os::mount(port, &label, letter).await;
    let result = match mounted {
        Ok(m) => {
            lanusb_core::tr!(
                println!("✓ {label} collegato come {}. Resta collegato finché questo comando è attivo (Ctrl+C per scollegare).", m.shown),
                println!("✓ {label} connected as {}. It stays connected while this command runs (Ctrl+C to disconnect).", m.shown)
            );
            os::open(&m);
            stop.await;
            os::unmount(&m).await;
            lanusb_core::tr!(println!("Scollegato {}.", m.shown), println!("Disconnected {}.", m.shown));
            Ok(())
        }
        Err(e) => Err(e),
    };
    keep.abort();
    server.abort();
    result
}

/// Unità collegata.
pub struct Mounted {
    /// Come si mostra all'utente (`Z:`, `/Volumes/…`, indirizzo).
    pub shown: String,
    #[allow(dead_code)]
    target: String,
    #[allow(dead_code)]
    port: u16,
    /// Non collegata dal sistema: l'indirizzo va aperto a mano.
    #[allow(dead_code)]
    manual: bool,
}

#[cfg(windows)]
mod os {
    use super::Mounted;

    fn quiet_command(cmd: &str) -> tokio::process::Command {
        let mut c = tokio::process::Command::new(cmd);
        c.stdin(std::process::Stdio::null()).creation_flags(0x0800_0000);
        c
    }

    fn unc(port: u16) -> String {
        format!(r"\\127.0.0.1@{port}\DavWWWRoot")
    }

    fn label_key(port: u16) -> String {
        format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\MountPoints2\##127.0.0.1@{port}#DavWWWRoot")
    }

    pub async fn mount(port: u16, label: &str, letter: Option<char>) -> anyhow::Result<Mounted> {
        // Il servizio WebClient fa da «redirector» WebDAV: di solito parte da
        // solo al primo uso; se è stato disattivato serve la Diagnostica.
        let _ = quiet_command("sc").args(["start", "WebClient"]).output().await;
        let letter = match letter {
            Some(l) => l.to_ascii_uppercase(),
            None => ('D'..='Z').rev().find(|l| !std::path::Path::new(&format!("{l}:\\")).exists()).ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("nessuna lettera di unità libera", "no free drive letter")))?,
        };
        let target = format!("{letter}:");
        let out = quiet_command("net").args(["use", &target, &unc(port), "/persistent:no"]).output().await?;
        if !out.status.success() {
            let msg = format!("{}{}", lanusb_core::text::decode(&out.stdout), lanusb_core::text::decode(&out.stderr));
            anyhow::bail!(lanusb_core::tr!(
                format!("Windows non ha collegato l'unità {target}: {}. Controlla «Unità di rete (WebDAV)» in Diagnostica.", msg.trim()),
                format!("Windows did not connect drive {target}: {}. Check «Network drives (WebDAV)» in Diagnostics.", msg.trim())
            ));
        }
        // Nome mostrato in «Questo PC» al posto di «DavWWWRoot».
        let _ = quiet_command("reg").args(["add", &label_key(port), "/v", "_LabelFromReg", "/t", "REG_SZ", "/d", label, "/f"]).output().await;
        Ok(Mounted { shown: target.clone(), target, port, manual: false })
    }

    pub fn open(m: &Mounted) {
        let _ = std::process::Command::new("explorer").arg(format!("{}\\", m.target)).spawn();
    }

    pub async fn unmount(m: &Mounted) {
        let _ = quiet_command("net").args(["use", &m.target, "/delete", "/y"]).output().await;
        let _ = quiet_command("reg").args(["delete", &label_key(m.port), "/f"]).output().await;
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::Mounted;

    pub async fn mount(port: u16, _label: &str, _letter: Option<char>) -> anyhow::Result<Mounted> {
        let url = format!("http://127.0.0.1:{port}/");
        // Come «Vai › Connessione al server» del Finder: volume in /Volumes.
        let out = tokio::process::Command::new("osascript").args(["-e", &format!("mount volume \"{url}\"")]).output().await?;
        if !out.status.success() {
            anyhow::bail!("{}", lanusb_core::text::decode(&out.stderr).trim());
        }
        let mounts = tokio::process::Command::new("mount").output().await?;
        let point = lanusb_core::text::decode(&mounts.stdout)
            .lines()
            .find(|l| l.contains(&format!("127.0.0.1:{port}")))
            .and_then(|l| l.split(" on ").nth(1))
            .and_then(|r| r.split(" (").next())
            .map(str::to_string)
            .unwrap_or(url);
        Ok(Mounted { shown: point.clone(), target: point, port, manual: false })
    }

    pub fn open(m: &Mounted) {
        let _ = std::process::Command::new("open").arg(&m.target).spawn();
    }

    pub async fn unmount(m: &Mounted) {
        let _ = tokio::process::Command::new("diskutil").args(["unmount", &m.target]).output().await;
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod os {
    use super::Mounted;

    pub async fn mount(port: u16, _label: &str, _letter: Option<char>) -> anyhow::Result<Mounted> {
        let url = format!("dav://127.0.0.1:{port}/");
        // GVfs: compare tra le posizioni di rete del file manager. Senza
        // (server, sessione senza desktop) l'indirizzo si collega a mano,
        // per esempio con davfs2: l'inoltro resta attivo lo stesso.
        let ok = matches!(tokio::process::Command::new("gio").args(["mount", &url]).output().await, Ok(o) if o.status.success());
        if ok {
            return Ok(Mounted { shown: url.clone(), target: url, port, manual: false });
        }
        let http = format!("http://127.0.0.1:{port}/");
        lanusb_core::tr!(
            eprintln!("Il file manager non ha collegato l'unità (GVfs): collegala a mano con l'indirizzo {http}"),
            eprintln!("The file manager did not connect the drive (GVfs): connect it by hand with the address {http}")
        );
        Ok(Mounted { shown: http.clone(), target: http, port, manual: true })
    }

    pub fn open(m: &Mounted) {
        if m.manual {
            return;
        }
        let _ = std::process::Command::new("gio").args(["open", &m.target]).spawn();
    }

    pub async fn unmount(m: &Mounted) {
        if m.manual {
            return;
        }
        let _ = tokio::process::Command::new("gio").args(["mount", "-u", &m.target]).output().await;
    }
}
