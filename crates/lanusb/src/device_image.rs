//! **Immagine vera del dispositivo** (dalla 0.3.12), come le stampanti e gli
//! scanner nelle impostazioni di Windows. In ordine:
//!
//! 1. la foto scelta nelle impostazioni del dispositivo (vale ovunque);
//! 2. Windows: l'icona fotografica del produttore che Windows scarica per
//!    «Dispositivi e stampanti» (cache dei metadati dei dispositivi,
//!    `DeviceMetadataCache`), cercata per VID e PID;
//! 3. Debian: l'icona della stampante salvata da CUPS per le code
//!    driverless (`/var/cache/cups/CODA.png`);
//! 4. Debian: l'icona che la stampante stessa dà in IPP (`printer-icons`)
//!    quando è collegata con IPP-over-USB (ipp-usb).
//!
//! Senza nessuna di queste la finestra mostra il disegno del tipo.

use bytes::Bytes;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// Misura massima di una foto caricata.
pub const MAX_UPLOAD: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub bytes: Bytes,
    pub content_type: &'static str,
    /// Da dove viene: «custom», «windows», «cups», «ipp».
    pub source: &'static str,
}

impl Image {
    /// Cambia quando cambia l'immagine (per la cache del browser).
    pub fn token(&self) -> String {
        let h = self.bytes.iter().fold(2166136261u32, |h, b| (h ^ u32::from(*b)).wrapping_mul(16777619));
        format!("{}-{h:08x}", self.source)
    }
}

/// Tipo dell'immagine dai primi byte (solo formati raster: niente SVG).
pub fn sniff(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(&[0, 0, 1, 0]) {
        Some("image/x-icon")
    } else {
        None
    }
}

/// Icona di Windows (.ico): l'immagine più grande, in PNG se c'è (le icone
/// da 256 px sono PNG dentro l'ICO); altrimenti l'ICO intero.
pub fn ico_best(b: &[u8]) -> (Bytes, &'static str) {
    let whole = (Bytes::copy_from_slice(b), "image/x-icon");
    if b.len() < 6 || !b.starts_with(&[0, 0, 1, 0]) {
        return whole;
    }
    let n = u16::from_le_bytes([b[4], b[5]]) as usize;
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..n {
        let e = 6 + i * 16;
        let Some(ent) = b.get(e..e + 16) else { break };
        let w = if ent[0] == 0 { 256 } else { u32::from(ent[0]) };
        let size = u32::from_le_bytes([ent[8], ent[9], ent[10], ent[11]]) as usize;
        let off = u32::from_le_bytes([ent[12], ent[13], ent[14], ent[15]]) as usize;
        if off.checked_add(size).is_some_and(|end| end <= b.len()) && best.is_none_or(|(bw, _, _)| w > bw) {
            best = Some((w, off, size));
        }
    }
    match best {
        Some((_, off, size)) if b[off..off + size].starts_with(b"\x89PNG") => (Bytes::copy_from_slice(&b[off..off + size]), "image/png"),
        _ => whole,
    }
}

/// Testi degli elementi `name` (con o senza prefisso dello spazio dei nomi).
fn tag_values(xml: &str, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(i) = rest.find('<') {
        rest = &rest[i + 1..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        if tag.starts_with('/') || tag.starts_with('?') || tag.starts_with('!') || tag.ends_with('/') {
            continue;
        }
        let tname = tag.split_whitespace().next().unwrap_or("");
        let local = tname.rsplit(':').next().unwrap_or(tname);
        if local == name {
            let body = &rest[(end + 1).min(rest.len())..];
            let text = body.split('<').next().unwrap_or("");
            out.push(text.trim().replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">"));
        }
    }
    out
}

/// «VID_046D&PID_0825» da un ID hardware («DOID:USB\VID_046D&PID_0825&REV_0010»).
fn vid_pid(hwid: &str) -> Option<String> {
    let u = hwid.to_uppercase();
    let i = u.find("VID_")?;
    let v = u.get(i + 4..i + 8)?;
    let j = u.find("PID_")?;
    let p = u.get(j + 4..j + 8)?;
    (v.chars().chain(p.chars()).all(|c| c.is_ascii_hexdigit())).then(|| format!("VID_{v}&PID_{p}"))
}

fn read_text(p: &Path) -> Option<String> {
    Some(lanusb_core::text::decode(&std::fs::read(p).ok()?).into_owned())
}

/// Windows: icone dei pacchetti di metadati scaricati, per VID e PID.
/// `root` è `%ProgramData%\Microsoft\Windows\DeviceMetadataCache`.
pub fn windows_index(root: &Path) -> HashMap<String, PathBuf> {
    let mut map = HashMap::new();
    let Ok(locales) = std::fs::read_dir(root.join("dmrccache")) else { return map };
    for loc in locales.flatten() {
        let Ok(pkgs) = std::fs::read_dir(loc.path()) else { continue };
        for pkg in pkgs.flatten() {
            let dir = pkg.path();
            let Some(info) = read_text(&dir.join("PackageInfo.xml")) else { continue };
            let ids: Vec<String> = tag_values(&info, "HardwareID").iter().filter_map(|h| vid_pid(h)).collect();
            if ids.is_empty() {
                continue;
            }
            let dev_xml = tag_values(&info, "Metadata").into_iter().find(|m| m.to_lowercase().contains("deviceinfo")).unwrap_or_else(|| r"DeviceInfo\DeviceInfo.xml".into());
            let dev_xml = dir.join(dev_xml.replace('\\', "/"));
            let Some(dev) = read_text(&dev_xml) else { continue };
            let Some(icon) = tag_values(&dev, "DeviceIconFile").into_iter().find(|s| !s.is_empty()) else { continue };
            let icon = dev_xml.parent().unwrap_or(&dir).join(icon.replace('\\', "/"));
            if icon.is_file() {
                for id in ids {
                    map.entry(id).or_insert_with(|| icon.clone());
                }
            }
        }
    }
    map
}

/// Cosa serve per cercare l'immagine di un dispositivo.
#[derive(Debug, Clone, Default)]
pub struct Lookup {
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    /// Coda di stampa del server (stampanti).
    pub queue: Option<String>,
    /// Cercare anche nel sistema (no nelle prove con il backend finto).
    pub system: bool,
}

/// Immagini dei dispositivi del server.
pub struct DeviceImages {
    dir: PathBuf,
    cache: Mutex<HashMap<String, Option<Arc<Image>>>>,
    pending: Mutex<HashSet<String>>,
    windows: OnceLock<HashMap<String, PathBuf>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Nome di file sicuro per la chiave del dispositivo.
fn file_name(key: &str) -> String {
    key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

impl DeviceImages {
    pub fn new(data_dir: &Path) -> Self {
        Self { dir: data_dir.join("immagini"), cache: Mutex::default(), pending: Mutex::default(), windows: OnceLock::new() }
    }

    /// Segno dell'immagine se già trovata; None se non c'è o non si sa ancora.
    pub fn token(&self, key: &str) -> Option<String> {
        lock(&self.cache).get(key).and_then(|i| i.as_ref().map(|i| i.token()))
    }

    pub fn get(&self, key: &str) -> Option<Arc<Image>> {
        lock(&self.cache).get(key).cloned().flatten()
    }

    /// Da cercare: non ancora cercata e non in corso (la segna in corso).
    pub fn start_lookup(&self, key: &str) -> bool {
        !lock(&self.cache).contains_key(key) && lock(&self.pending).insert(key.to_string())
    }

    /// Ricerca non partita: si riproverà alla prossima occasione.
    pub fn cancel_lookup(&self, key: &str) {
        lock(&self.pending).remove(key);
    }

    fn custom_path(&self, key: &str) -> PathBuf {
        self.dir.join(file_name(key))
    }

    /// Cerca l'immagine (file e rete locale: va chiamata fuori dal lucchetto
    /// del server) e la ricorda.
    pub async fn resolve(&self, key: &str, l: Lookup) -> Option<Arc<Image>> {
        let found = self.find(key, &l).await.map(Arc::new);
        if let Some(i) = &found {
            tracing::info!("immagine del dispositivo {key}: {} ({} byte)", i.source, i.bytes.len());
        }
        lock(&self.cache).insert(key.to_string(), found.clone());
        lock(&self.pending).remove(key);
        found
    }

    async fn find(&self, key: &str, l: &Lookup) -> Option<Image> {
        if let Ok(b) = tokio::fs::read(self.custom_path(key)).await {
            if let Some(ct) = sniff(&b) {
                return Some(Image { bytes: b.into(), content_type: ct, source: "custom" });
            }
        }
        if !l.system {
            return None;
        }
        if cfg!(windows) {
            if let (Some(v), Some(p)) = (l.vid, l.pid) {
                let id = format!("VID_{v:04X}&PID_{p:04X}");
                let index = self.windows.get_or_init(|| {
                    let root = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")).join(r"Microsoft\Windows\DeviceMetadataCache");
                    let m = windows_index(&root);
                    tracing::info!("immagini dei dispositivi di Windows: {} modelli", m.len());
                    m
                });
                if let Some(b) = index.get(&id).and_then(|p| std::fs::read(p).ok()) {
                    let (bytes, ct) = ico_best(&b);
                    return Some(Image { bytes, content_type: ct, source: "windows" });
                }
            }
            return None;
        }
        let q = l.queue.as_deref()?;
        let safe: String = q.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '@')).collect();
        if safe.is_empty() || safe != q {
            return None;
        }
        if let Ok(b) = tokio::fs::read(format!("/var/cache/cups/{safe}.png")).await {
            if sniff(&b) == Some("image/png") {
                return Some(Image { bytes: b.into(), content_type: "image/png", source: "cups" });
            }
        }
        ipp_usb_icon(&safe).await.map(|(bytes, ct)| Image { bytes, content_type: ct, source: "ipp" })
    }

    /// Foto scelta dall'utente (PNG, JPEG, GIF, WebP o ICO).
    pub fn set_custom(&self, key: &str, b: &[u8]) -> Result<Arc<Image>, String> {
        if b.len() > MAX_UPLOAD {
            return Err(lanusb_core::tr!("immagine troppo grande (al massimo 4 MB)", "image too large (4 MB at most)").into());
        }
        let ct = sniff(b).ok_or(lanusb_core::tr!("formato non riconosciuto: usa PNG, JPEG, WebP, GIF o ICO", "format not recognised: use PNG, JPEG, WebP, GIF or ICO"))?;
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        std::fs::write(self.custom_path(key), b).map_err(|e| e.to_string())?;
        let img = Arc::new(Image { bytes: Bytes::copy_from_slice(b), content_type: ct, source: "custom" });
        lock(&self.cache).insert(key.to_string(), Some(img.clone()));
        Ok(img)
    }

    /// Toglie la foto scelta: si torna a cercare quella del sistema.
    pub fn remove_custom(&self, key: &str) {
        let _ = std::fs::remove_file(self.custom_path(key));
        lock(&self.cache).remove(key);
    }
}

/// Debian: icona data dalla stampante in IPP-over-USB (ipp-usb la offre su
/// localhost:60000 e seguenti), trovata dall'indirizzo della coda CUPS.
async fn ipp_usb_icon(queue: &str) -> Option<(Bytes, &'static str)> {
    let out = tokio::process::Command::new("lpstat").args(["-v", queue]).output().await.ok()?;
    let line = String::from_utf8_lossy(&out.stdout).into_owned();
    let uri = line.split_whitespace().find(|w| w.starts_with("ipp://") || w.starts_with("ipps://"))?.to_string();
    let rest = uri.split_once("://")?.1;
    let (hostport, path) = rest.split_once('/').unwrap_or((rest, "ipp/print"));
    let (host, port) = hostport.rsplit_once(':')?;
    if !matches!(host, "localhost" | "127.0.0.1" | "[::1]") || port == "631" {
        return None;
    }
    let port: u16 = port.parse().ok()?;
    let http = reqwest::Client::builder().timeout(Duration::from_secs(4)).no_proxy().build().ok()?;
    let body = crate::supplies::ipp_request(&format!("ipp://localhost:{port}/{path}"), &["printer-icons"]);
    let r = http.post(format!("http://localhost:{port}/{path}")).header("content-type", "application/ipp").body(body).send().await.ok()?;
    let (status, attrs) = crate::supplies::parse(&r.bytes().await.ok()?)?;
    if status >= 0x0100 {
        return None;
    }
    // Di solito tre misure, dalla più piccola: si prende l'ultima.
    let icon = attrs.get("printer-icons")?.iter().rev().find_map(|v| match v {
        crate::supplies::Val::Text(t) if t.starts_with("http") => Some(t.clone()),
        _ => None,
    })?;
    // Solo dalla stampante stessa (stesso indirizzo locale).
    let icon_host = icon.split_once("://")?.1.split('/').next()?.to_string();
    if !(icon_host.starts_with("localhost") || icon_host.starts_with("127.0.0.1")) {
        return None;
    }
    let b = http.get(icon.replacen("https://", "http://", 1)).send().await.ok()?.bytes().await.ok()?;
    let ct = sniff(&b)?;
    (b.len() <= MAX_UPLOAD).then_some((b, ct))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ICO con una voce BMP da 32 px e una PNG da 256 px.
    fn ico() -> Vec<u8> {
        let png = b"\x89PNG\r\n\x1a\nfinto".to_vec();
        let bmp = vec![0u8; 40];
        let mut v = vec![0, 0, 1, 0, 2, 0];
        let off1 = 6 + 32;
        let off2 = off1 + bmp.len();
        for (w, size, off) in [(32u8, bmp.len(), off1), (0u8, png.len(), off2)] {
            v.extend_from_slice(&[w, w, 0, 0, 1, 0, 32, 0]);
            v.extend_from_slice(&(size as u32).to_le_bytes());
            v.extend_from_slice(&(off as u32).to_le_bytes());
        }
        v.extend_from_slice(&bmp);
        v.extend_from_slice(&png);
        v
    }

    #[test]
    fn picks_the_big_png_in_an_ico() {
        let (b, ct) = ico_best(&ico());
        assert_eq!(ct, "image/png");
        assert!(b.starts_with(b"\x89PNG"));
        assert_eq!(ico_best(b"\x00\x00\x01\x00\x00").1, "image/x-icon");
        assert_eq!(sniff(&ico()), Some("image/x-icon"));
        assert_eq!(sniff(b"<svg onload=x>"), None);
    }

    #[test]
    fn reads_windows_metadata_cache() {
        let t = tempfile::tempdir().unwrap();
        let pkg = t.path().join("dmrccache/it-IT/{6a2f1c3e-0000-4000-8000-000000000001}");
        std::fs::create_dir_all(pkg.join("DeviceInfo")).unwrap();
        std::fs::write(
            pkg.join("PackageInfo.xml"),
            r#"<?xml version="1.0" encoding="utf-8"?>
<PackageInfo xmlns="http://schemas.microsoft.com/windows/DeviceMetadata/PackageInfo/2007/11/">
  <MetadataKey><HardwareIDList><HardwareID>DOID:USB\VID_046D&amp;PID_0825&amp;REV_0012</HardwareID></HardwareIDList></MetadataKey>
  <PackageStructure><Metadata MetadataID="{x}" Version="1.0">DeviceInfo\DeviceInfo.xml</Metadata></PackageStructure>
</PackageInfo>"#,
        )
        .unwrap();
        std::fs::write(pkg.join("DeviceInfo/DeviceInfo.xml"), r#"<di:DeviceInfo xmlns:di="http://schemas.microsoft.com/windows/DeviceMetadata/DeviceInfo/2007/11/"><di:DeviceIconFile>C270.ico</di:DeviceIconFile><di:ModelName>C270</di:ModelName></di:DeviceInfo>"#).unwrap();
        std::fs::write(pkg.join("DeviceInfo/C270.ico"), ico()).unwrap();
        let m = windows_index(t.path());
        assert_eq!(m.get("VID_046D&PID_0825"), Some(&pkg.join("DeviceInfo/C270.ico")));
        assert!(windows_index(&t.path().join("non-esiste")).is_empty());
    }

    #[tokio::test]
    async fn custom_photo_wins_and_can_be_removed() {
        let t = tempfile::tempdir().unwrap();
        let imgs = DeviceImages::new(t.path());
        assert!(imgs.start_lookup("04b8:0001:X"));
        assert!(!imgs.start_lookup("04b8:0001:X"), "già in corso");
        assert!(imgs.resolve("04b8:0001:X", Lookup::default()).await.is_none());
        assert!(!imgs.start_lookup("04b8:0001:X"), "già cercata");
        assert!(imgs.set_custom("04b8:0001:X", b"<svg/>").is_err());
        let png = b"\x89PNG\r\n\x1a\nfoto".to_vec();
        let i = imgs.set_custom("04b8:0001:X", &png).unwrap();
        assert_eq!(imgs.token("04b8:0001:X"), Some(i.token()));
        // Dopo un riavvio si ritrova dal file.
        let again = DeviceImages::new(t.path());
        assert_eq!(again.resolve("04b8:0001:X", Lookup::default()).await.unwrap().source, "custom");
        imgs.remove_custom("04b8:0001:X");
        assert!(imgs.token("04b8:0001:X").is_none());
        assert!(imgs.start_lookup("04b8:0001:X"), "si cerca di nuovo");
    }
}
