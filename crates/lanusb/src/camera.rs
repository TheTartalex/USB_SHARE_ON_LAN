//! Fotocamere (Nikon, Canon, Sony, Fujifilm e le altre PTP) condivise in
//! AutoShare: elenco e scarico delle foto, scatto e anteprima dal server.
//!
//! Il lavoro lo fa `gphoto2`, avviato come programma esterno se è installato
//! sul server (`apt install gphoto2`, `brew install gphoto2`): LanUSB non
//! include né collega la sua libreria.

use std::process::Stdio;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Una foto (o un video) sulla scheda della fotocamera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CameraFile {
    /// Percorso completo sulla fotocamera, come lo riporta gphoto2.
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mime: String,
    /// Secondi dal 1970 (ora della fotocamera).
    pub mtime: i64,
}

/// Le foto della scheda che in `dir` mancano ancora: stesso nome (reso
/// sicuro) e stessa dimensione vuol dire già scaricata; se la fotocamera non
/// dice la dimensione basta il nome.
pub fn missing_in<'a>(files: &'a [CameraFile], dir: &std::path::Path) -> Vec<&'a CameraFile> {
    files
        .iter()
        .filter(|f| !std::fs::metadata(dir.join(crate::format::safe_file_name(&f.name))).is_ok_and(|m| f.size == 0 || m.len() == f.size))
        .collect()
}

/// Stato della fotocamera vista dal server.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CameraInfo {
    /// gphoto2 è installato sul server.
    pub available: bool,
    pub model: Option<String>,
    pub files: Vec<CameraFile>,
    pub error: Option<String>,
}

/// Dove trovare la fotocamera: porta di gphoto2 (`usb:001,005`).
#[derive(Debug, Clone)]
pub struct Target {
    pub port: String,
    /// Modello da passare a gphoto2; serve solo per porte non USB.
    pub camera: Option<String>,
}

/// gphoto2 non regge due comandi insieme sulla stessa fotocamera.
static LOCK: LazyLock<Arc<tokio::sync::Mutex<()>>> = LazyLock::new(Default::default);
/// Comandi in attesa o in corso: lo scatto in studio lascia loro il posto.
static WANTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

struct Want;

impl Want {
    fn new() -> Self {
        WANTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Self
    }
}

impl Drop for Want {
    fn drop(&mut self) {
        WANTED.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Il turno di un comando: finché esiste la fotocamera è sua.
struct Turn {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    _want: Want,
}

async fn turn() -> Turn {
    let want = Want::new();
    Turn { _guard: LOCK.clone().lock_owned().await, _want: want }
}

/// Qualcuno ha un comando da dare alla fotocamera?
pub(crate) fn wanted() -> bool {
    WANTED.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// Il turno dello scatto in studio, che cede il posto agli altri.
pub(crate) async fn background_turn() -> tokio::sync::OwnedMutexGuard<()> {
    LOCK.clone().lock_owned().await
}

/// gphoto2 che scarica in `dir` ogni foto scattata, finché lo si ferma.
pub(crate) fn tethered(t: &Target, dir: &std::path::Path) -> std::io::Result<tokio::process::Child> {
    let mut c = command(t);
    c.current_dir(dir).args(["--capture-tethered", "--keep", "--force-overwrite", "--filename", "%f.%C"]).stdout(Stdio::null());
    c.spawn()
}

/// Come Ctrl+C: gphoto2 chiude la sessione con la fotocamera. Se non basta,
/// lo si termina.
pub(crate) async fn stop_gently(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id().and_then(|p| i32::try_from(p).ok()) {
        // SAFETY: segnale a un processo figlio ancora non raccolto.
        unsafe { libc::kill(pid, libc::SIGINT) };
        if tokio::time::timeout(Duration::from_secs(4), child.wait()).await.is_ok() {
            return;
        }
    }
    let _ = child.kill().await;
}

/// La porta della fotocamera dal suo indirizzo USB. Su Linux si legge da
/// sysfs; altrove «usb:» lascia scegliere a gphoto2 (va bene con una sola).
/// `LANUSB_CAMERA_PORT` e `LANUSB_CAMERA_MODEL` la impongono (prove,
/// fotocamere su porte particolari).
pub fn target(busid: &str) -> Target {
    if let Ok(port) = std::env::var("LANUSB_CAMERA_PORT") {
        return Target { port, camera: std::env::var("LANUSB_CAMERA_MODEL").ok() };
    }
    Target { port: usb_port(busid).unwrap_or_else(|| "usb:".into()), camera: None }
}

fn usb_port(busid: &str) -> Option<String> {
    if !cfg!(target_os = "linux") || busid.contains('/') || busid.contains("..") {
        return None;
    }
    let base = std::path::Path::new("/sys/bus/usb/devices").join(busid);
    let read = |f: &str| std::fs::read_to_string(base.join(f)).ok()?.trim().parse::<u32>().ok();
    Some(format!("usb:{:03},{:03}", read("busnum")?, read("devnum")?))
}

fn command(t: &Target) -> Command {
    let mut c = Command::new("gphoto2");
    c.arg("--port").arg(&t.port);
    if let Some(m) = &t.camera {
        c.arg("--camera").arg(m);
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    c
}

/// gphoto2 è installato?
pub async fn installed() -> bool {
    let mut c = Command::new("gphoto2");
    c.arg("--version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
    matches!(tokio::time::timeout(Duration::from_secs(10), c.status()).await, Ok(Ok(s)) if s.success())
}

/// Esegue gphoto2 e restituisce l'output, o l'errore spiegato.
async fn run(t: &Target, args: &[&str], limit: Duration) -> Result<Vec<u8>, String> {
    let mut c = command(t);
    c.args(args);
    let out = match tokio::time::timeout(limit, c.output()).await {
        Err(_) => return Err(lanusb_core::tr!("la fotocamera non risponde", "the camera does not respond").into()),
        Ok(Err(e)) => return Err(not_installed(e)),
        Ok(Ok(o)) => o,
    };
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(explain(&String::from_utf8_lossy(&out.stderr)))
    }
}

fn not_installed(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        lanusb_core::tr!("sul server manca gphoto2 (Debian/Ubuntu: «sudo apt install gphoto2»)", "gphoto2 is missing on the server (Debian/Ubuntu: “sudo apt install gphoto2”)").into()
    } else {
        format!("gphoto2: {e}")
    }
}

/// Un messaggio comprensibile dagli errori di gphoto2.
pub(crate) fn explain(stderr: &str) -> String {
    let s = stderr.to_lowercase();
    if s.contains("could not claim") || s.contains("device or resource busy") {
        return lanusb_core::tr!(
            "la fotocamera è occupata da un altro programma del server (sul desktop Linux di solito gvfs: chiudi il file manager o esegui «pkill -f gvfs-gphoto2»)",
            "the camera is held by another program on the server (on Linux desktops usually gvfs: close the file manager or run “pkill -f gvfs-gphoto2”)"
        )
        .into();
    }
    if s.contains("no camera found") || s.contains("could not detect any camera") || s.contains("unknown port") {
        return lanusb_core::tr!("fotocamera non trovata: accesa e in modalità PTP/foto?", "camera not found: is it on and in PTP/photo mode?").into();
    }
    if s.contains("does not provide any configuration") {
        return no_settings();
    }
    if s.contains("can not capture previews") || s.contains("not supported") || s.contains("unsupported operation") {
        return lanusb_core::tr!("questa fotocamera non lo permette via USB", "this camera does not allow it over USB").into();
    }
    let line = stderr.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with("***")).unwrap_or(lanusb_core::tr!("errore sconosciuto", "unknown error"));
    format!("gphoto2: {line}")
}

/// Righe di `gphoto2 --list-files --parsable`.
fn parse_files(out: &str) -> Vec<CameraFile> {
    out.lines()
        .filter_map(|l| {
            let rest = l.strip_prefix("FILENAME='")?;
            let (path, rest) = rest.split_once("' ")?;
            let field = |k: &str| rest.split(k).nth(1).map(|v| v.split_whitespace().next().unwrap_or("").to_string());
            Some(CameraFile {
                name: path.rsplit('/').next().unwrap_or(path).to_string(),
                path: path.to_string(),
                size: field("FILESIZE=").and_then(|v| v.parse().ok()).unwrap_or(0),
                mime: field("FILETYPE=").unwrap_or_default(),
                mtime: field("FILEMTIME=").and_then(|v| v.parse().ok()).unwrap_or(0),
            })
        })
        .collect()
}

/// Il modello dalla tabella di `gphoto2 --auto-detect`.
fn parse_model(out: &str, port: &str) -> Option<String> {
    out.lines().skip_while(|l| !l.starts_with("---")).skip(1).find_map(|l| {
        let (model, p) = l.trim_end().rsplit_once(char::is_whitespace)?;
        let ok = if port == "usb:" { p.starts_with("usb:") } else { p == port };
        ok.then(|| model.trim().to_string()).filter(|m| !m.is_empty())
    })
}

/// Modello e foto sulla scheda.
pub async fn info(t: &Target) -> CameraInfo {
    if !installed().await {
        return CameraInfo { error: Some(not_installed(std::io::ErrorKind::NotFound.into())), ..Default::default() };
    }
    let _g = turn().await;
    let mut info = CameraInfo { available: true, model: t.camera.clone(), ..Default::default() };
    if t.camera.is_none() {
        if let Ok(o) = run(t, &["--auto-detect"], Duration::from_secs(20)).await {
            info.model = parse_model(&String::from_utf8_lossy(&o), &t.port);
        }
    }
    match run(t, &["--list-files", "--parsable"], Duration::from_secs(60)).await {
        Ok(o) => {
            info.files = parse_files(&String::from_utf8_lossy(&o));
            // Le più recenti prima.
            info.files.sort_by(|a, b| b.mtime.cmp(&a.mtime).then_with(|| b.path.cmp(&a.path)));
        }
        Err(e) => info.error = Some(e),
    }
    info
}

/// Percorso sicuro sulla fotocamera: assoluto, senza «..» né caratteri strani.
fn split_path(path: &str) -> Option<(&str, &str)> {
    if !path.starts_with('/') || path.split('/').any(|p| p == "..") || path.chars().any(char::is_control) {
        return None;
    }
    let (folder, name) = path.rsplit_once('/')?;
    (!name.is_empty()).then_some((if folder.is_empty() { "/" } else { folder }, name))
}

pub fn mime_for(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "heif" | "heic" | "hif" => "image/heif",
        "mov" => "video/quicktime",
        "mp4" => "video/mp4",
        "avi" => "video/x-msvideo",
        _ => "application/octet-stream",
    }
}

/// Un file della fotocamera, trasmesso mentre gphoto2 lo legge (non resta in
/// memoria sul server).
pub async fn file(t: &Target, path: &str) -> Result<(axum::body::Body, String), String> {
    let (folder, name) = split_path(path).ok_or_else(|| lanusb_core::tr!("percorso non valido", "invalid path").to_string())?;
    let guard = turn().await;
    // gphoto2 prende i file per numero: lo si cerca nella cartella.
    let list = run(t, &["--folder", folder, "--no-recurse", "--list-files", "--parsable"], Duration::from_secs(60)).await?;
    let index = parse_files(&String::from_utf8_lossy(&list))
        .iter()
        .position(|f| f.name == name)
        .ok_or_else(|| lanusb_core::tr!("la foto non è più sulla fotocamera", "the photo is no longer on the camera").to_string())?
        + 1;
    let mut c = command(t);
    c.args(["--folder", folder, "--no-recurse", "--get-file", &index.to_string(), "--stdout"]);
    let mut child = c.spawn().map_err(not_installed)?;
    let stdout = child.stdout.take().ok_or(lanusb_core::tr!("gphoto2: nessun output", "gphoto2: no output"))?;
    let mut stderr = child.stderr.take();
    let mut stream = tokio_util::io::ReaderStream::with_capacity(stdout, 256 * 1024);
    let first = match tokio::time::timeout(Duration::from_secs(60), stream.next()).await {
        Ok(Some(Ok(b))) => b,
        Ok(_) => {
            let mut err = String::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.read_to_string(&mut err).await;
            }
            return Err(explain(&err));
        }
        Err(_) => return Err(lanusb_core::tr!("la fotocamera non risponde", "the camera does not respond").into()),
    };
    // Il processo e il turno restano vivi finché il file non è passato tutto.
    let keep = (child, guard, stderr);
    let rest = stream.map(move |r| {
        let _ = &keep;
        r
    });
    let body = futures_util::stream::once(async move { Ok::<_, std::io::Error>(first) }).chain(rest);
    Ok((axum::body::Body::from_stream(body), name.to_string()))
}

/// Scatta e restituisce la foto (il JPEG se la fotocamera salva RAW+JPEG).
/// La foto resta anche sulla scheda, se la fotocamera salva lì.
pub async fn capture(t: &Target) -> Result<(Vec<u8>, String), String> {
    let _g = turn().await;
    let dir = std::env::temp_dir().join(format!("lanusb-scatto-{}", uuid::Uuid::new_v4().simple()));
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let pattern = dir.join("%f.%C");
    let res = run(t, &["--capture-image-and-download", "--keep", "--force-overwrite", "--filename", &pattern.to_string_lossy()], Duration::from_secs(90)).await;
    let out = async {
        res?;
        let mut names = Vec::new();
        let mut rd = tokio::fs::read_dir(&dir).await.map_err(|e| e.to_string())?;
        while let Ok(Some(e)) = rd.next_entry().await {
            names.push(e.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        let pick = names.iter().find(|n| mime_for(n) == "image/jpeg").or(names.first()).cloned();
        let name = pick.ok_or_else(|| lanusb_core::tr!("la fotocamera non ha restituito la foto", "the camera returned no photo").to_string())?;
        let bytes = tokio::fs::read(dir.join(&name)).await.map_err(|e| e.to_string())?;
        Ok((bytes, name))
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    out
}

/// Anteprima dal vivo: un fotogramma JPEG (sulle reflex alza lo specchio).
pub async fn preview(t: &Target) -> Result<Vec<u8>, String> {
    let _g = turn().await;
    let out = run(t, &["--capture-preview", "--stdout"], Duration::from_secs(20)).await?;
    if out.starts_with(&[0xFF, 0xD8]) {
        Ok(out)
    } else {
        Err(lanusb_core::tr!("la fotocamera non ha dato l'anteprima", "the camera gave no preview").into())
    }
}

/// Un'impostazione di scatto della fotocamera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    /// Nome per gphoto2 (`iso`, `shutterspeed`, `f-number`...).
    pub name: String,
    /// Nome mostrato, nella lingua di gphoto2.
    pub label: String,
    pub value: String,
    /// Valori possibili (vuoto per i testi).
    pub choices: Vec<String>,
    pub readonly: bool,
}

/// Le impostazioni che si mostrano e si cambiano da LanUSB, in quest'ordine.
/// Le altre (decine, diverse per marca) restano alla fotocamera.
pub const SETTINGS: &[&str] = &["expprogram", "iso", "shutterspeed", "f-number", "aperture", "exposurecompensation", "whitebalance", "focusmode", "imagequality", "imageformat", "capturetarget", "batterylevel"];

/// Legge `--list-all-config` e tiene le impostazioni di [`SETTINGS`].
fn parse_config(out: &str) -> Vec<Setting> {
    let mut found: Vec<Setting> = Vec::new();
    let mut cur: Option<(Setting, bool)> = None;
    for line in out.lines() {
        let line = line.trim_end();
        if line.starts_with('/') {
            let leaf = line.rsplit('/').next().unwrap_or("");
            cur = SETTINGS.contains(&leaf).then(|| (Setting { name: leaf.into(), label: leaf.into(), value: String::new(), choices: Vec::new(), readonly: false }, true));
            continue;
        }
        let Some((st, usable)) = cur.as_mut() else { continue };
        if let Some(v) = line.strip_prefix("Label: ") {
            st.label = v.trim().into();
        } else if let Some(v) = line.strip_prefix("Readonly: ") {
            st.readonly = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("Type: ") {
            // Intervalli e interruttori: poco usati sulle fotocamere, si lasciano stare.
            *usable = matches!(v.trim(), "RADIO" | "MENU" | "TEXT");
        } else if let Some(v) = line.strip_prefix("Current: ") {
            st.value = v.trim().into();
        } else if let Some(v) = line.strip_prefix("Choice: ") {
            // «Choice: 3 1/250»: l'indice, poi il valore.
            if let Some((_, c)) = v.split_once(' ') {
                st.choices.push(c.trim().into());
            }
        } else if line == "END" {
            if let Some((st, true)) = cur.take() {
                if !found.iter().any(|f| f.name == st.name) {
                    found.push(st);
                }
            }
        }
    }
    found.sort_by_key(|s| SETTINGS.iter().position(|n| *n == s.name));
    found
}

fn no_settings() -> String {
    lanusb_core::tr!("questa fotocamera non permette di cambiare le impostazioni dal computer", "this camera does not allow changing settings from the computer").into()
}

/// Impostazioni di scatto attuali (vuoto se la fotocamera non ne offre).
pub async fn settings(t: &Target) -> Result<Vec<Setting>, String> {
    let _g = turn().await;
    match run(t, &["--list-all-config"], Duration::from_secs(40)).await {
        Ok(out) => Ok(parse_config(&String::from_utf8_lossy(&out))),
        Err(e) if e == no_settings() => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

/// Cambia le impostazioni indicate e restituisce quelle nuove. Si accettano
/// solo i nomi di [`SETTINGS`] e, dove la fotocamera dà un elenco, solo i
/// suoi valori.
pub async fn set_settings(t: &Target, changes: &std::collections::BTreeMap<String, String>) -> Result<Vec<Setting>, String> {
    let _g = turn().await;
    let now = parse_config(&String::from_utf8_lossy(&run(t, &["--list-all-config"], Duration::from_secs(40)).await?));
    let mut args: Vec<String> = Vec::new();
    for (name, value) in changes {
        let Some(st) = now.iter().find(|s| &s.name == name) else {
            return Err(format!("{}: {name}", lanusb_core::tr!("impostazione non disponibile su questa fotocamera", "setting not available on this camera")));
        };
        if st.readonly {
            return Err(format!("{}: {}", lanusb_core::tr!("impostazione di sola lettura", "read-only setting"), st.label));
        }
        let ok = if st.choices.is_empty() { value.len() <= 64 && !value.chars().any(char::is_control) } else { st.choices.contains(value) };
        if !ok {
            return Err(format!("{} {}: {value}", lanusb_core::tr!("valore non accettato per", "value not accepted for"), st.label));
        }
        if &st.value != value {
            args.push("--set-config".into());
            args.push(format!("{name}={value}"));
        }
    }
    if args.is_empty() {
        return Ok(now);
    }
    args.push("--list-all-config".into());
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run(t, &refs, Duration::from_secs(60)).await?;
    Ok(parse_config(&String::from_utf8_lossy(&out)))
}

/// Il messaggio per gphoto2 mancante.
pub fn missing() -> String {
    not_installed(std::io::ErrorKind::NotFound.into())
}

/// Visione dal vivo: gphoto2 manda le immagini (MJPEG) finché lo si ferma.
/// Va nel flusso video condiviso, come una webcam.
pub fn live_source(t: &Target) -> crate::video::Source {
    let mut args = vec!["--port".to_string(), t.port.clone()];
    if let Some(m) = &t.camera {
        args.extend(["--camera".to_string(), m.clone()]);
    }
    args.extend(["--capture-movie".to_string(), "--stdout".to_string()]);
    crate::video::Source::Ffmpeg { exe: "gphoto2".into(), args }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_new_photos() {
        let dir = tempfile::tempdir().unwrap();
        let f = |name: &str, size| super::CameraFile { path: format!("/store/DCIM/{name}"), name: name.into(), size, mime: String::new(), mtime: 0 };
        let files = [f("A.JPG", 3), f("B.JPG", 3), f("C.NEF", 0), f("D.JPG", 5)];
        std::fs::write(dir.path().join("A.JPG"), b"abc").unwrap();
        std::fs::write(dir.path().join("B.JPG"), b"a").unwrap(); // a metà
        std::fs::write(dir.path().join("C.NEF"), b"xyz").unwrap();
        let names: Vec<_> = super::missing_in(&files, dir.path()).iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["B.JPG", "D.JPG"]);
    }

    use super::*;

    #[test]
    fn parses_list_and_model() {
        let out = "FILENAME='/store_00010001/DCIM/100NIKON/DSC_0001.JPG' PERMS=rd FILESIZE=  677 FILETYPE=image/jpeg FILEMTIME=1796868378\nFILENAME='/store_00010001/DCIM/100NIKON/DSC 0002.NEF' PERMS=rd FILESIZE=25000000 FILETYPE=image/x-raw FILEMTIME=1796868379\n";
        let f = parse_files(out);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].name.as_str(), f[0].size, f[0].mime.as_str()), ("DSC_0001.JPG", 677, "image/jpeg"));
        assert_eq!((f[1].name.as_str(), f[1].size, f[1].mtime), ("DSC 0002.NEF", 25_000_000, 1796868379));
        let det = "Model                          Port\n----------------------------------------------------------\nNikon DSC D750                 usb:001,005\nCanon EOS 5D Mark IV           usb:002,003\n";
        assert_eq!(parse_model(det, "usb:002,003").as_deref(), Some("Canon EOS 5D Mark IV"));
        assert_eq!(parse_model(det, "usb:").as_deref(), Some("Nikon DSC D750"));
        assert_eq!(parse_model(det, "usb:009,009"), None);
    }

    #[test]
    fn reads_settings() {
        let out = "/main/actions/autofocusdrive\nLabel: Drive Nikon DSLR Autofocus\nReadonly: 0\nType: TOGGLE\nCurrent: 0\nEND\n/main/imgsettings/iso\nLabel: ISO Speed\nReadonly: 0\nType: RADIO\nCurrent: 400\nChoice: 0 100\nChoice: 1 200\nChoice: 2 400\nEND\n/main/capturesettings/shutterspeed\nLabel: Shutter Speed\nReadonly: 0\nType: RADIO\nCurrent: 1/250\nChoice: 0 1/4000\nChoice: 1 1/250\nChoice: 2 30\nEND\n/main/status/batterylevel\nLabel: Battery Level\nReadonly: 1\nType: TEXT\nCurrent: 81%\nEND\n/main/other/exposurecompensation\nLabel: Exposure Compensation\nReadonly: 0\nType: RANGE\nCurrent: 0\nBottom: -5\nTop: 5\nStep: 1\nEND\n";
        let s = parse_config(out);
        let names: Vec<&str> = s.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["iso", "shutterspeed", "batterylevel"]);
        assert_eq!((s[0].label.as_str(), s[0].value.as_str(), s[0].choices.len()), ("ISO Speed", "400", 3));
        assert_eq!(s[1].choices, ["1/4000", "1/250", "30"]);
        assert!(s[2].readonly && s[2].choices.is_empty());
    }

    #[test]
    fn paths_and_errors() {
        assert_eq!(split_path("/DCIM/100NIKON/DSC_0001.JPG"), Some(("/DCIM/100NIKON", "DSC_0001.JPG")));
        assert_eq!(split_path("/a.jpg"), Some(("/", "a.jpg")));
        assert_eq!(split_path("DCIM/a.jpg"), None);
        assert_eq!(split_path("/DCIM/../etc/x"), None);
        assert_eq!(split_path("/DCIM/"), None);
        assert!(explain("*** Error ***\nCould not claim the USB device").contains("gvfs"));
        assert!(explain("*** Error ***\nThis camera can not capture previews.").contains("USB"));
        assert_eq!(mime_for("x.NEF"), "application/octet-stream");
        assert_eq!(mime_for("x.JPG"), "image/jpeg");
    }
}
