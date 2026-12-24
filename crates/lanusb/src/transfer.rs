//! **Trasferimenti di file**: tipi, compressione, ripresa e archivi ZIP.
//!
//! * Le risposte di testo (JSON, pagine, registri, TIFF e PNM delle
//!   scansioni…) viaggiano compresse con zstd o gzip; immagini, video e
//!   archivi no, perché sono già compressi e si perderebbe solo tempo.
//! * I download dei file rispondono alle richieste `Range`: un download
//!   interrotto riparte da dove si era fermato e i video si possono
//!   scorrere nel browser.
//! * I caricamenti si mandano a blocchi (vedi `server::storage_put`): ogni
//!   blocco può essere compresso con zstd se conviene ([`squeeze`]).
//! * Più file o una cartella si scaricano come un unico ZIP generato al
//!   volo ([`zip_body`]): i file già compressi entrano così come sono, gli
//!   altri compressi con deflate.

use axum::body::Body;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ tipi di file

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// Tipo MIME dal nome del file (application/octet-stream se non noto).
pub fn mime_for(name: &str) -> &'static str {
    match ext(name).as_str() {
        "txt" | "log" | "ini" | "cfg" | "conf" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv",
        "htm" | "html" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "gcode" | "nc" | "g" => "text/x-gcode",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "pnm" | "ppm" | "pgm" | "pbm" => "image/x-portable-anymap",
        "pdf" => "application/pdf",
        "ps" | "eps" => "application/postscript",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "zip" => "application/zip",
        "vcf" => "text/x-vcard",
        _ => "application/octet-stream",
    }
}

/// Tipi che si comprimono bene in rete.
pub fn compressible_type(ct: &str) -> bool {
    let ct = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    ct.starts_with("text/")
        || matches!(
            ct.as_str(),
            "application/json" | "application/xml" | "application/javascript" | "application/postscript" | "image/svg+xml" | "image/tiff" | "image/bmp" | "image/x-portable-anymap" | "application/x-ndjson"
        )
}

/// File il cui contenuto è già compresso: comprimerlo ancora non serve.
pub fn already_compressed(name: &str) -> bool {
    matches!(
        ext(name).as_str(),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" | "avif" | "jxl"
            | "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "wmv" | "flv" | "3gp" | "ts" | "m2ts"
            | "mp3" | "aac" | "m4a" | "ogg" | "opus" | "flac" | "wma"
            | "zip" | "7z" | "rar" | "gz" | "tgz" | "bz2" | "xz" | "zst" | "lz4" | "lzma" | "cab" | "jar" | "apk" | "ipa"
            | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub" | "3mf"
            | "msi" | "deb" | "rpm" | "dmg" | "pkg" | "appimage" | "snap" | "iso" | "img" | "vhdx"
            | "pdf"
    )
}

// ------------------------------------------------------------ compressione HTTP

/// Quali risposte comprimere: solo tipi che ne guadagnano, mai le parti di
/// un file (`Range`) né quelle piccole.
#[derive(Clone, Copy, Default)]
pub struct Compressible;

impl tower_http::compression::Predicate for Compressible {
    fn should_compress<B>(&self, r: &Response<B>) -> bool
    where
        B: axum::body::HttpBody,
    {
        if r.status() == StatusCode::PARTIAL_CONTENT || r.headers().contains_key(header::CONTENT_RANGE) || r.headers().contains_key(header::CONTENT_ENCODING) {
            return false;
        }
        if r.body().size_hint().exact().is_some_and(|n| n < 600) {
            return false;
        }
        r.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(compressible_type)
    }
}

/// Livello: il più veloce. In rete locale conta non rallentare; il
/// guadagno sui testi resta grande.
pub fn compression_layer() -> tower_http::compression::CompressionLayer<Compressible> {
    tower_http::compression::CompressionLayer::new().quality(tower_http::CompressionLevel::Fastest).compress_when(Compressible)
}

/// Quanto si guarda dell'inizio di un caricamento per decidere se comprimerlo.
pub const PROBE: usize = 256 * 1024;

/// L'inizio dei dati si comprime almeno del 10%? (Foto, video e archivi no.)
pub fn compressible(head: &[u8]) -> bool {
    if head.len() < 16 * 1024 {
        return false;
    }
    let sample = &head[..head.len().min(PROBE)];
    zstd::bulk::compress(sample, 1).map(|z| z.len() * 10 <= sample.len() * 9).unwrap_or(false)
}

/// Compressione di un blocco caricato: Some solo se fa risparmiare almeno
/// il 10%. Si prova prima su un pezzo, così i dati che non si comprimono
/// costano pochissimo.
pub fn squeeze(data: &[u8]) -> Option<Vec<u8>> {
    const SAMPLE: usize = PROBE;
    if data.len() < 16 * 1024 {
        return None;
    }
    if data.len() > SAMPLE * 2 {
        let probe = zstd::bulk::compress(&data[..SAMPLE], 1).ok()?;
        if probe.len() * 10 > SAMPLE * 9 {
            return None;
        }
    }
    let out = zstd::bulk::compress(data, 1).ok()?;
    (out.len() * 10 <= data.len() * 9).then_some(out)
}

// ------------------------------------------------------------ download con ripresa

/// Intervallo chiesto con `Range` (inizio e fine compresi). Err: fuori dal
/// file (416). None: si manda tutto (anche con più intervalli insieme).
pub fn parse_range(v: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let spec = v.trim().strip_prefix("bytes=")?;
    if spec.contains(',') {
        return None;
    }
    let (a, b) = spec.split_once('-')?;
    let (a, b) = (a.trim(), b.trim());
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        if n == 0 || len == 0 {
            return Some(Err(()));
        }
        return Some(Ok((len.saturating_sub(n), len - 1)));
    }
    let start: u64 = a.parse().ok()?;
    let end: u64 = if b.is_empty() { len.saturating_sub(1) } else { b.parse::<u64>().ok()?.min(len.saturating_sub(1)) };
    if start >= len || end < start {
        return Some(Err(()));
    }
    Some(Ok((start, end)))
}

/// `Content-Disposition` con il nome in ASCII e in UTF-8.
pub fn disposition(name: &str, inline: bool) -> String {
    let ascii: String = name.chars().map(|c| if c.is_ascii_graphic() && c != '"' && c != '\\' || c == ' ' { c } else { '_' }).collect();
    let pct: String = name
        .bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect();
    format!("{}; filename=\"{ascii}\"; filename*=UTF-8''{pct}", if inline { "inline" } else { "attachment" })
}

/// Un SVG o una pagina mandati da altri si guardano, ma non possono eseguire
/// niente con i permessi di chi li apre.
pub const LOCKED: &str = "sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'";

/// Tipo che un browser potrebbe eseguire (tutto tranne foto, video, audio, PDF).
pub fn may_run(mime: &str) -> bool {
    !["image/", "video/", "audio/", "application/pdf"].iter().any(|t| mime.starts_with(t)) || mime.contains("svg")
}

/// Manda un file con supporto a `Range` e `If-Range` (ripresa dei download,
/// video da scorrere). `inline`: da aprire nel browser invece di scaricare.
pub async fn serve_file(path: &Path, name: &str, mime: Option<&str>, req: &HeaderMap, inline: bool) -> axum::response::Response {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let not_found = || (StatusCode::NOT_FOUND, axum::Json(serde_json::json!({ "error": lanusb_core::tr!("file non trovato", "file not found") }))).into_response();
    let Ok(mut f) = tokio::fs::File::open(path).await else { return not_found() };
    let Ok(meta) = f.metadata().await else { return not_found() };
    if !meta.is_file() {
        return not_found();
    }
    let len = meta.len();
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let etag = format!("\"{len:x}-{mtime:x}\"");
    let mut range = req.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(|v| parse_range(v, len));
    // File cambiato dal primo pezzo: si riparte da capo.
    if req.get(header::IF_RANGE).is_some_and(|v| v.as_bytes() != etag.as_bytes()) {
        range = None;
    }
    let mime = mime.unwrap_or_else(|| mime_for(name));
    let mut h = HeaderMap::new();
    let mut put = |k: header::HeaderName, v: String| {
        if let Ok(v) = HeaderValue::from_str(&v) {
            h.insert(k, v);
        }
    };
    put(header::CONTENT_TYPE, mime.to_string());
    put(header::ACCEPT_RANGES, "bytes".into());
    put(header::ETAG, etag.clone());
    put(header::CONTENT_DISPOSITION, disposition(name, inline));
    put(header::X_CONTENT_TYPE_OPTIONS, "nosniff".into());
    if may_run(mime) {
        put(header::CONTENT_SECURITY_POLICY, LOCKED.into());
    }
    match range {
        Some(Err(())) => {
            put(header::CONTENT_RANGE, format!("bytes */{len}"));
            (StatusCode::RANGE_NOT_SATISFIABLE, h).into_response()
        }
        Some(Ok((a, b))) => {
            if f.seek(std::io::SeekFrom::Start(a)).await.is_err() {
                return not_found();
            }
            let n = b - a + 1;
            put(header::CONTENT_RANGE, format!("bytes {a}-{b}/{len}"));
            put(header::CONTENT_LENGTH, n.to_string());
            let body = Body::from_stream(tokio_util::io::ReaderStream::with_capacity(f.take(n), 256 * 1024));
            (StatusCode::PARTIAL_CONTENT, h, body).into_response()
        }
        None => {
            put(header::CONTENT_LENGTH, len.to_string());
            (StatusCode::OK, h, Body::from_stream(tokio_util::io::ReaderStream::with_capacity(f, 256 * 1024))).into_response()
        }
    }
}

// ------------------------------------------------------------ ZIP al volo

/// Un file (o una cartella, con `name` che finisce per '/') dell'archivio.
#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub path: PathBuf,
    /// Percorso dentro l'archivio, con '/'.
    pub name: String,
}

/// Elenca `rel` (file o cartella, ricorsivamente) sotto `root` per lo ZIP.
/// Si salta ciò che esce dalla cartella (collegamenti) e i file a metà.
pub fn collect(root: &Path, base: &Path, out: &mut Vec<ZipEntry>, limit: usize) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(base)?;
    let name = base.strip_prefix(root).unwrap_or(base).to_string_lossy().replace('\\', "/");
    if out.len() >= limit {
        return Err(io::Error::other(lanusb_core::tr!(format!("troppi file (più di {limit})"), format!("too many files (more than {limit})"))));
    }
    if meta.is_dir() {
        if !name.is_empty() {
            out.push(ZipEntry { path: base.to_path_buf(), name: format!("{name}/") });
        }
        let mut kids: Vec<_> = std::fs::read_dir(base)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
        kids.sort();
        for k in kids {
            collect(root, &k, out, limit)?;
        }
    } else if meta.is_file() && !name.ends_with(".lanusb-part") {
        out.push(ZipEntry { path: base.to_path_buf(), name });
    }
    Ok(())
}

/// Risposta con lo ZIP, generato mentre si scarica (niente file temporanei).
pub fn zip_response(entries: Vec<ZipEntry>, name: &str) -> axum::response::Response {
    let (rd, wr) = tokio::io::duplex(512 * 1024);
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || {
        let mut w = tokio_util::io::SyncIoBridge::new_with_handle(wr, handle);
        if let Err(e) = write_zip(&mut w, &entries) {
            tracing::warn!("ZIP interrotto: {e}");
        }
        let _ = w.shutdown();
    });
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/zip"));
    if let Ok(v) = HeaderValue::from_str(&disposition(name, false)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    (StatusCode::OK, h, Body::from_stream(tokio_util::io::ReaderStream::with_capacity(rd, 256 * 1024))).into_response()
}

/// Scrive uno ZIP in sequenza (descrittore dopo i dati, ZIP64 quando
/// servono numeri grandi): lo leggono Esplora risorse, Finder, 7-Zip, unzip.
pub fn write_zip<W: Write>(w: &mut W, entries: &[ZipEntry]) -> io::Result<()> {
    struct Central {
        name: Vec<u8>,
        method: u16,
        time: u16,
        date: u16,
        crc: u32,
        csize: u64,
        usize: u64,
        offset: u64,
        dir: bool,
    }
    let mut out = Counting { w, n: 0 };
    let mut central: Vec<Central> = Vec::with_capacity(entries.len());
    for e in entries {
        let dir = e.name.ends_with('/');
        let meta = std::fs::metadata(&e.path);
        let (time, date) = meta.as_ref().ok().and_then(|m| m.modified().ok()).map(dos_time).unwrap_or((0, 0x21));
        let size_hint = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let method: u16 = if dir || already_compressed(&e.name) || size_hint < 64 { 0 } else { 8 };
        let big = size_hint >= 0xF000_0000;
        let name = e.name.as_bytes().to_vec();
        let offset = out.n;
        // Intestazione locale: dimensioni e CRC arrivano dopo i dati.
        let mut lh = Vec::with_capacity(30 + name.len() + 20);
        lh.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        lh.extend_from_slice(&(if big { 45u16 } else { 20 }).to_le_bytes());
        lh.extend_from_slice(&(0x0808u16).to_le_bytes()); // descrittore dopo i dati + nomi UTF-8
        lh.extend_from_slice(&method.to_le_bytes());
        lh.extend_from_slice(&time.to_le_bytes());
        lh.extend_from_slice(&date.to_le_bytes());
        lh.extend_from_slice(&0u32.to_le_bytes());
        let (s32, extra): (u32, Vec<u8>) = if big {
            let mut x = vec![0x01, 0x00, 16, 0];
            x.extend_from_slice(&[0u8; 16]);
            (0xFFFF_FFFF, x)
        } else {
            (0, Vec::new())
        };
        lh.extend_from_slice(&s32.to_le_bytes());
        lh.extend_from_slice(&s32.to_le_bytes());
        lh.extend_from_slice(&(name.len() as u16).to_le_bytes());
        lh.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        lh.extend_from_slice(&name);
        lh.extend_from_slice(&extra);
        out.write_all(&lh)?;
        let mut crc = crc32fast::Hasher::new();
        let mut usize = 0u64;
        let start = out.n;
        if !dir {
            let mut f = std::fs::File::open(&e.path)?;
            let mut buf = vec![0u8; 256 * 1024];
            if method == 8 {
                let mut enc = flate2::write::DeflateEncoder::new(&mut out, flate2::Compression::fast());
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    crc.update(&buf[..n]);
                    usize += n as u64;
                    enc.write_all(&buf[..n])?;
                }
                enc.finish()?;
            } else {
                loop {
                    let n = f.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    crc.update(&buf[..n]);
                    usize += n as u64;
                    out.write_all(&buf[..n])?;
                }
            }
        }
        let csize = out.n - start;
        let crc = crc.finalize();
        // Descrittore: con ZIP64 nell'intestazione le dimensioni sono a 8 byte.
        let mut dd = Vec::with_capacity(24);
        dd.extend_from_slice(&0x0807_4b50u32.to_le_bytes());
        dd.extend_from_slice(&crc.to_le_bytes());
        if big {
            dd.extend_from_slice(&csize.to_le_bytes());
            dd.extend_from_slice(&usize.to_le_bytes());
        } else {
            if csize > 0xFFFF_FFFE || usize > 0xFFFF_FFFE {
                return Err(io::Error::other(lanusb_core::tr!("file cresciuto durante la creazione dello ZIP", "file grew while creating the ZIP")));
            }
            dd.extend_from_slice(&(csize as u32).to_le_bytes());
            dd.extend_from_slice(&(usize as u32).to_le_bytes());
        }
        out.write_all(&dd)?;
        central.push(Central { name, method, time, date, crc, csize, usize, offset, dir });
    }
    // Indice centrale.
    let cd_start = out.n;
    for c in &central {
        let need64 = c.csize >= 0xFFFF_FFFF || c.usize >= 0xFFFF_FFFF || c.offset >= 0xFFFF_FFFF;
        let mut extra = Vec::new();
        if need64 {
            let mut data = Vec::new();
            if c.usize >= 0xFFFF_FFFF {
                data.extend_from_slice(&c.usize.to_le_bytes());
            }
            if c.csize >= 0xFFFF_FFFF {
                data.extend_from_slice(&c.csize.to_le_bytes());
            }
            if c.offset >= 0xFFFF_FFFF {
                data.extend_from_slice(&c.offset.to_le_bytes());
            }
            extra.extend_from_slice(&1u16.to_le_bytes());
            extra.extend_from_slice(&(data.len() as u16).to_le_bytes());
            extra.extend_from_slice(&data);
        }
        let cap = |v: u64| if v >= 0xFFFF_FFFF { 0xFFFF_FFFFu32 } else { v as u32 };
        let mut h = Vec::with_capacity(46 + c.name.len() + extra.len());
        h.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        h.extend_from_slice(&(0x0300u16 | 45).to_le_bytes()); // creato da: Unix, versione 4.5
        h.extend_from_slice(&(if need64 { 45u16 } else { 20 }).to_le_bytes());
        h.extend_from_slice(&0x0808u16.to_le_bytes());
        h.extend_from_slice(&c.method.to_le_bytes());
        h.extend_from_slice(&c.time.to_le_bytes());
        h.extend_from_slice(&c.date.to_le_bytes());
        h.extend_from_slice(&c.crc.to_le_bytes());
        h.extend_from_slice(&cap(c.csize).to_le_bytes());
        h.extend_from_slice(&cap(c.usize).to_le_bytes());
        h.extend_from_slice(&(c.name.len() as u16).to_le_bytes());
        h.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        h.extend_from_slice(&0u16.to_le_bytes()); // commento
        h.extend_from_slice(&0u16.to_le_bytes()); // disco
        h.extend_from_slice(&0u16.to_le_bytes()); // attributi interni
        let attr: u32 = if c.dir { (0o040755 << 16) | 0x10 } else { 0o100644 << 16 };
        h.extend_from_slice(&attr.to_le_bytes());
        h.extend_from_slice(&cap(c.offset).to_le_bytes());
        h.extend_from_slice(&c.name);
        h.extend_from_slice(&extra);
        out.write_all(&h)?;
    }
    let cd_size = out.n - cd_start;
    let count = central.len() as u64;
    let need64 = count >= 0xFFFF || cd_size >= 0xFFFF_FFFF || cd_start >= 0xFFFF_FFFF;
    if need64 {
        let z64 = out.n;
        let mut r = Vec::with_capacity(56 + 20);
        r.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
        r.extend_from_slice(&44u64.to_le_bytes());
        r.extend_from_slice(&(0x0300u16 | 45).to_le_bytes());
        r.extend_from_slice(&45u16.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&count.to_le_bytes());
        r.extend_from_slice(&count.to_le_bytes());
        r.extend_from_slice(&cd_size.to_le_bytes());
        r.extend_from_slice(&cd_start.to_le_bytes());
        r.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
        r.extend_from_slice(&0u32.to_le_bytes());
        r.extend_from_slice(&z64.to_le_bytes());
        r.extend_from_slice(&1u32.to_le_bytes());
        out.write_all(&r)?;
    }
    let c16 = |v: u64| if v >= 0xFFFF { 0xFFFFu16 } else { v as u16 };
    let c32 = |v: u64| if v >= 0xFFFF_FFFF { 0xFFFF_FFFFu32 } else { v as u32 };
    let mut end = Vec::with_capacity(22);
    end.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    end.extend_from_slice(&c16(count).to_le_bytes());
    end.extend_from_slice(&c16(count).to_le_bytes());
    end.extend_from_slice(&c32(cd_size).to_le_bytes());
    end.extend_from_slice(&c32(cd_start).to_le_bytes());
    end.extend_from_slice(&0u16.to_le_bytes());
    out.write_all(&end)?;
    out.flush()
}

struct Counting<'a, W: Write> {
    w: &'a mut W,
    n: u64,
}

impl<W: Write> Write for Counting<'_, W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.w.write(b)?;
        self.n += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.w.flush()
    }
}

/// Data e ora nel formato MS-DOS dello ZIP (ora locale non nota: UTC).
fn dos_time(t: std::time::SystemTime) -> (u16, u16) {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Da giorni a data civile (algoritmo di H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    if y < 1980 {
        return (0, 0x21);
    }
    let time = (((rem / 3600) << 11) | (((rem % 3600) / 60) << 5) | ((rem % 60) / 2)) as u16;
    let date = (((y - 1980) << 9) | (m << 5) | d) as u16;
    (time, date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=0-99", 1000), Some(Ok((0, 99))));
        assert_eq!(parse_range("bytes=500-", 1000), Some(Ok((500, 999))));
        assert_eq!(parse_range("bytes=-100", 1000), Some(Ok((900, 999))));
        assert_eq!(parse_range("bytes=900-5000", 1000), Some(Ok((900, 999))));
        assert_eq!(parse_range("bytes=1000-", 1000), Some(Err(())));
        assert_eq!(parse_range("bytes=0-1,5-9", 1000), None);
        assert_eq!(parse_range("items=0-1", 1000), None);
    }

    #[test]
    fn types() {
        assert!(compressible_type(mime_for("a.json")));
        assert!(compressible_type(mime_for("scan.tiff")));
        assert!(!compressible_type(mime_for("foto.JPG")));
        assert!(!compressible_type(mime_for("film.mp4")));
        assert!(already_compressed("x.docx") && !already_compressed("x.txt"));
        assert!(disposition("città \"x\".txt", false).starts_with("attachment; filename=\"citt_ _x_.txt\"; filename*=UTF-8''citt%C3%A0%20%22x%22.txt"));
    }

    #[test]
    fn squeeze_only_when_useful() {
        let text = "riga di testo che si ripete\n".repeat(20_000);
        let z = squeeze(text.as_bytes()).expect("compresso");
        assert!(z.len() * 20 < text.len());
        assert_eq!(zstd::bulk::decompress(&z, text.len()).unwrap(), text.as_bytes());
        // Dati casuali: non conviene.
        let mut x = 0x2545_F491_4F6C_DD1Du64;
        let noise: Vec<u8> = (0..600_000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x as u8
            })
            .collect();
        assert!(squeeze(&noise).is_none());
    }

    #[tokio::test]
    async fn files_from_others_cannot_run_scripts() {
        let d = tempfile::tempdir().unwrap();
        for (n, locked) in [("a.svg", true), ("a.html", true), ("a.txt", true), ("a.xyz", true), ("a.jpg", false), ("a.pdf", false), ("a.mp4", false)] {
            let p = d.path().join(n);
            std::fs::write(&p, b"<svg/>").unwrap();
            let r = serve_file(&p, n, None, &HeaderMap::new(), true).await;
            assert_eq!(r.headers().get(header::CONTENT_SECURITY_POLICY).is_some_and(|v| v.to_str().unwrap().starts_with("sandbox")), locked, "{n}");
            assert_eq!(r.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        }
    }

    #[test]
    fn zip_opens_with_unzip() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("cartella");
        std::fs::create_dir_all(root.join("sotto")).unwrap();
        std::fs::write(root.join("testo.txt"), "ciao ".repeat(5000)).unwrap();
        std::fs::write(root.join("sotto/foto.jpg"), [0xFFu8, 0xD8, 1, 2, 3, 4]).unwrap();
        std::fs::write(root.join("sotto/vuoto.bin"), b"").unwrap();
        let mut list = Vec::new();
        collect(d.path(), &root, &mut list, 100).unwrap();
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["cartella/", "cartella/sotto/", "cartella/sotto/foto.jpg", "cartella/sotto/vuoto.bin", "cartella/testo.txt"]);
        let mut buf = Vec::new();
        write_zip(&mut buf, &list).unwrap();
        let z = d.path().join("a.zip");
        std::fs::write(&z, &buf).unwrap();
        // unzip (se c'è) verifica CRC e struttura.
        if let Ok(o) = std::process::Command::new("unzip").arg("-t").arg(&z).output() {
            let s = String::from_utf8_lossy(&o.stdout);
            assert!(o.status.success(), "{s}");
            assert!(s.contains("No errors"), "{s}");
        }
        // Lettura minima: la fine dell'indice c'è e conta 5 voci.
        let eocd = buf.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]).unwrap();
        assert_eq!(u16::from_le_bytes([buf[eocd + 10], buf[eocd + 11]]), 5);
    }

    #[test]
    fn dos_dates() {
        // 2024-02-29 12:34:56 UTC
        let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_709_210_096);
        let (time, date) = dos_time(t);
        assert_eq!(date >> 9, 44);
        assert_eq!((date >> 5) & 15, 2);
        assert_eq!(date & 31, 29);
        assert_eq!(time >> 11, 12);
        assert_eq!((time >> 5) & 63, 34);
    }
}
