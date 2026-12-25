//! Proxy sulla rete locale: i client senza internet escono dalla connessione
//! del server (Wi‑Fi o altro). Parla HTTP (anche CONNECT per HTTPS) e
//! SOCKS5 sulla stessa porta; i nomi li risolve il server, così ai client
//! non serve nemmeno un DNS.
//!
//! Accetta solo le postazioni abbinate (indirizzi visti dall'API) e non
//! porta mai verso il server stesso (127.0.0.1: lì il servizio si fida di
//! chi chiama).

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// Collegamenti aperti al massimo insieme.
const MAX_CONNS: usize = 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const HEAD_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_HEAD: usize = 64 * 1024;

pub type Allowed = Arc<dyn Fn(IpAddr) -> bool + Send + Sync>;

/// Indirizzi verso cui il proxy non porta mai.
pub fn forbidden_target(ip: IpAddr) -> bool {
    let ip = match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    };
    ip.is_loopback() || ip.is_unspecified() || ip.is_multicast()
}

#[derive(Default)]
pub struct Stats {
    pub open: AtomicUsize,
    pub total: AtomicUsize,
}

/// Serve finché il listener vive (si ferma chiudendo il task).
pub async fn serve(listener: TcpListener, allowed: Allowed, stats: Arc<Stats>) {
    serve_with(listener, allowed, stats, true).await
}

/// `block_loopback` falso solo nelle prove (il «sito» è su 127.0.0.1).
async fn serve_with(listener: TcpListener, allowed: Allowed, stats: Arc<Stats>, block_loopback: bool) {
    loop {
        let (sock, peer) = match listener.accept().await {
            Ok(x) => x,
            Err(e) => {
                tracing::debug!("proxy: accept: {e}");
                tokio::time::sleep(Duration::from_millis(200)).await;
                continue;
            }
        };
        if crate::portal::hotspot::stranger(peer.ip()) || !allowed(peer.ip()) {
            tracing::debug!("proxy: rifiutato {peer} (non abbinato)");
            let mut s = sock;
            let _ = s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        if stats.open.load(Ordering::Relaxed) >= MAX_CONNS {
            continue;
        }
        stats.open.fetch_add(1, Ordering::Relaxed);
        stats.total.fetch_add(1, Ordering::Relaxed);
        let st = stats.clone();
        tokio::spawn(async move {
            let _ = sock.set_nodelay(true);
            if let Err(e) = handle(sock, block_loopback).await {
                tracing::debug!("proxy {peer}: {e}");
            }
            st.open.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

async fn handle(c: TcpStream, block: bool) -> std::io::Result<()> {
    let mut first = [0u8; 1];
    let n = tokio::time::timeout(HEAD_TIMEOUT, c.peek(&mut first)).await.map_err(|_| std::io::Error::other(lanusb_core::tr!("nessuna richiesta", "no request")))??;
    if n == 0 {
        return Ok(());
    }
    if first[0] == 0x05 {
        socks5(c, block).await
    } else {
        http(c, block).await
    }
}

/// Risolve e collega, scartando gli indirizzi vietati.
async fn connect(host: &str, port: u16, block: bool) -> std::io::Result<TcpStream> {
    let addrs: Vec<SocketAddr> = tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port))).await.map_err(|_| std::io::Error::other(lanusb_core::tr!("risoluzione del nome troppo lenta", "looking up the name took too long")))??.collect();
    let ok: Vec<SocketAddr> = addrs.into_iter().filter(|a| !block || !forbidden_target(a.ip())).collect();
    if ok.is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, lanusb_core::tr!("destinazione non permessa", "destination not allowed")));
    }
    let mut last = std::io::Error::other(lanusb_core::tr!("nessun indirizzo", "no address"));
    for a in ok {
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(a)).await {
            Ok(Ok(s)) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Ok(Err(e)) => last = e,
            Err(_) => last = std::io::Error::new(std::io::ErrorKind::TimedOut, "collegamento troppo lento"),
        }
    }
    Err(last)
}

async fn http(mut c: TcpStream, block: bool) -> std::io::Result<()> {
    // Intestazione della richiesta (fino alla riga vuota).
    let mut buf = Vec::with_capacity(4096);
    let head_end = loop {
        let mut tmp = [0u8; 4096];
        let n = tokio::time::timeout(HEAD_TIMEOUT, c.read(&mut tmp)).await.map_err(|_| std::io::Error::other("richiesta incompleta"))??;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() > MAX_HEAD {
            c.write_all(b"HTTP/1.1 431 Request Header Fields Too Large\r\nConnection: close\r\n\r\n").await?;
            return Ok(());
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let rest = buf[head_end..].to_vec();
    let mut lines = head.split("\r\n");
    let request = lines.next().unwrap_or("");
    let mut parts = request.split_whitespace();
    let (method, target, version) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or("HTTP/1.1"));

    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = split_host_port(target, 443) else {
            return reply(&mut c, "400 Bad Request").await;
        };
        let mut up = match connect(&host, port, block).await {
            Ok(u) => u,
            Err(e) => return reply(&mut c, status_for(&e)).await,
        };
        c.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n").await?;
        if !rest.is_empty() {
            up.write_all(&rest).await?;
        }
        let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
        return Ok(());
    }

    // Richiesta HTTP normale con l'indirizzo completo: http://host[:porta]/percorso
    let Some(after) = target.strip_prefix("http://").or_else(|| target.strip_prefix("HTTP://")) else {
        return reply(&mut c, "400 Bad Request").await;
    };
    let (authority, path) = match after.find('/') {
        Some(i) => (&after[..i], &after[i..]),
        None => (after, "/"),
    };
    let Some((host, port)) = split_host_port(authority, 80) else {
        return reply(&mut c, "400 Bad Request").await;
    };
    let mut up = match connect(&host, port, block).await {
        Ok(u) => u,
        Err(e) => return reply(&mut c, status_for(&e)).await,
    };
    // Un collegamento per richiesta: più semplice e sicuro.
    let mut out = format!("{method} {path} {version}\r\n");
    for l in lines.filter(|l| !l.is_empty()) {
        let name = l.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        if matches!(name.as_str(), "proxy-connection" | "proxy-authorization" | "connection" | "keep-alive") {
            continue;
        }
        out.push_str(l);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    up.write_all(out.as_bytes()).await?;
    if !rest.is_empty() {
        up.write_all(&rest).await?;
    }
    let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
    Ok(())
}

fn status_for(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "403 Forbidden",
        std::io::ErrorKind::TimedOut => "504 Gateway Timeout",
        _ => "502 Bad Gateway",
    }
}

async fn reply(c: &mut TcpStream, status: &str) -> std::io::Result<()> {
    c.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await
}

/// "host:porta", "[::1]:porta" o solo "host".
pub fn split_host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None => default,
        };
        return Some((h.to_string(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_string(), p.parse().ok()?)),
        _ if !s.is_empty() => Some((s.to_string(), default)),
        _ => None,
    }
}

async fn socks5(mut c: TcpStream, block: bool) -> std::io::Result<()> {
    let mut h = [0u8; 2];
    c.read_exact(&mut h).await?;
    let mut methods = vec![0u8; h[1] as usize];
    c.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        c.write_all(&[5, 0xFF]).await?;
        return Ok(());
    }
    c.write_all(&[5, 0]).await?;
    let mut req = [0u8; 4];
    c.read_exact(&mut req).await?;
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut l = [0u8; 1];
            c.read_exact(&mut l).await?;
            let mut n = vec![0u8; l[0] as usize];
            c.read_exact(&mut n).await?;
            String::from_utf8_lossy(&n).into_owned()
        }
        4 => {
            let mut a = [0u8; 16];
            c.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => {
            c.write_all(&[5, 8, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            return Ok(());
        }
    };
    let mut p = [0u8; 2];
    c.read_exact(&mut p).await?;
    let port = u16::from_be_bytes(p);
    if req[1] != 1 {
        // Solo CONNECT (niente BIND né UDP).
        c.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        return Ok(());
    }
    let mut up = match connect(&host, port, block).await {
        Ok(u) => u,
        Err(e) => {
            let code = match e.kind() {
                std::io::ErrorKind::PermissionDenied => 2,
                std::io::ErrorKind::ConnectionRefused => 5,
                std::io::ErrorKind::TimedOut => 6,
                _ => 4,
            };
            c.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            return Ok(());
        }
    };
    c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
    let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn origin() -> SocketAddr {
        // Un «sito» di prova: risponde con il percorso chiesto.
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a = l.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                tokio::spawn(async move {
                    let mut b = vec![0u8; 4096];
                    let n = s.read(&mut b).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&b[..n]).into_owned();
                    let line = req.lines().next().unwrap_or("").to_string();
                    let body = format!("ok {line}");
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        a
    }

    #[test]
    fn hosts_and_targets() {
        assert_eq!(split_host_port("example.com:8080", 80), Some(("example.com".into(), 8080)));
        assert_eq!(split_host_port("example.com", 443), Some(("example.com".into(), 443)));
        assert_eq!(split_host_port("[::1]:99", 80), Some(("::1".into(), 99)));
        assert!(forbidden_target("127.0.0.1".parse().unwrap()));
        assert!(forbidden_target("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!forbidden_target("192.168.1.10".parse().unwrap()));
    }

    #[tokio::test]
    async fn refuses_strangers_and_loopback() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pa = l.local_addr().unwrap();
        tokio::spawn(serve(l, Arc::new(|_| false), Arc::default()));
        let mut c = TcpStream::connect(pa).await.unwrap();
        let mut b = String::new();
        c.read_to_string(&mut b).await.unwrap();
        assert!(b.starts_with("HTTP/1.1 403"), "{b}");

        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pa = l.local_addr().unwrap();
        tokio::spawn(serve(l, Arc::new(|_| true), Arc::default()));
        let mut c = TcpStream::connect(pa).await.unwrap();
        c.write_all(b"GET http://127.0.0.1:7340/api/v1/devices HTTP/1.1\r\nHost: x\r\n\r\n").await.unwrap();
        let mut b = String::new();
        c.read_to_string(&mut b).await.unwrap();
        assert!(b.starts_with("HTTP/1.1 403"), "{b}");
    }

    #[tokio::test]
    async fn http_connect_and_socks_reach_allowed_targets() {
        let site = origin().await;
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let pa = l.local_addr().unwrap();
        tokio::spawn(serve_with(l, Arc::new(|_| true), Arc::default(), false));
        let port = site.port();
        // HTTP con indirizzo completo.
        let mut c = TcpStream::connect(pa).await.unwrap();
        c.write_all(format!("GET http://127.0.0.1:{port}/pagina HTTP/1.1\r\nHost: x\r\nProxy-Connection: keep-alive\r\n\r\n").as_bytes()).await.unwrap();
        let mut b = String::new();
        c.read_to_string(&mut b).await.unwrap();
        assert!(b.ends_with("ok GET /pagina HTTP/1.1"), "{b}");
        // CONNECT (come per HTTPS).
        let mut c = TcpStream::connect(pa).await.unwrap();
        c.write_all(format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\n").as_bytes()).await.unwrap();
        let mut head = [0u8; 39];
        c.read_exact(&mut head).await.unwrap();
        assert!(head.starts_with(b"HTTP/1.1 200"));
        c.write_all(b"GET /tunnel HTTP/1.1\r\n\r\n").await.unwrap();
        let mut b = String::new();
        c.read_to_string(&mut b).await.unwrap();
        assert!(b.ends_with("ok GET /tunnel HTTP/1.1"), "{b}");
        // SOCKS5 con nome.
        let mut c = TcpStream::connect(pa).await.unwrap();
        c.write_all(&[5, 1, 0]).await.unwrap();
        let mut r = [0u8; 2];
        c.read_exact(&mut r).await.unwrap();
        assert_eq!(r, [5, 0]);
        let name = b"localhost";
        let mut req = vec![5, 1, 0, 3, name.len() as u8];
        req.extend_from_slice(name);
        req.extend_from_slice(&port.to_be_bytes());
        c.write_all(&req).await.unwrap();
        let mut r = [0u8; 10];
        c.read_exact(&mut r).await.unwrap();
        assert_eq!(r[1], 0, "{r:?}");
        c.write_all(b"GET /socks HTTP/1.1\r\n\r\n").await.unwrap();
        let mut b = String::new();
        c.read_to_string(&mut b).await.unwrap();
        assert!(b.ends_with("ok GET /socks HTTP/1.1"), "{b}");
    }
}
