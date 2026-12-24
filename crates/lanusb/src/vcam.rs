//! **Webcam virtuale** sulla postazione: il video della webcam del
//! principale (MJPEG dalla rete) appare ai programmi della postazione come
//! una webcam collegata lì («LanUSB Webcam»).
//!
//! * **Windows 10/11**: filtro DirectShow *Unity Capture* (licenza MIT,
//!   registrato dall'installer come «LanUSB Webcam» e «LanUSB Webcam #2»).
//!   LanUSB gli passa le immagini in memoria condivisa; lo vedono i
//!   programmi DirectShow (Futudent, Zoom, Teams classico, OBS, browser…),
//!   non quelli solo Media Foundation (es. Fotocamera di Windows).
//! * **Linux**: modulo `v4l2loopback` (`/dev/videoN`), scritto da ffmpeg.
//! * **macOS**: serve una Camera Extension firmata da Apple: non ancora.

use anyhow::{bail, Context};
use lanusb_core::abr::VideoCodec;
use lanusb_core::tr;
use std::path::{Path, PathBuf};

/// Il filtro di Windows arriva a 4K: oltre si riduce già sul server.
pub const MAX_WIDTH: u32 = 3840;
pub const MAX_HEIGHT: u32 = 2160;

/// Codec che la webcam virtuale sa ricevere oltre al MJPEG: tutti, se c'è
/// ffmpeg su questo PC (decodifica nel chip video).
pub fn accepts() -> Vec<VideoCodec> {
    if crate::video::find_ffmpeg().is_some() {
        vec![VideoCodec::Av1, VideoCodec::Hevc, VideoCodec::H264]
    } else {
        Vec::new()
    }
}

/// Nome con cui la webcam virtuale appare ai programmi.
pub const NAME: &str = "LanUSB Webcam";

/// Destinazione delle immagini.
pub trait Sink: Send {
    /// Un'immagine dalla rete (JPEG o fotogramma compresso).
    fn frame(&mut self, p: &crate::video::Part) -> anyhow::Result<()>;
    /// Cambia inquadratura mentre il video va (vedi [`crate::look`]).
    fn look(&mut self, l: crate::look::Look);
    /// Come la vedono i programmi ("LanUSB Webcam", "/dev/video10").
    fn label(&self) -> String;
}

/// `target`: `virtual` / `virtuale` (con un numero: seconda webcam,
/// es. `virtual2`) oppure, su Linux, il percorso del dispositivo.
pub fn open(target: &Path) -> anyhow::Result<Box<dyn Sink>> {
    let t = target.to_string_lossy().to_ascii_lowercase();
    let slot = t.strip_prefix("virtual").or_else(|| t.strip_prefix("virtuale")).map(|n| n.trim_start_matches(['-', ':', '#']).parse::<u32>().unwrap_or(1).max(1));
    #[cfg(windows)]
    {
        if slot.is_none() {
            bail!(tr!("su Windows la webcam virtuale si indica con --to virtual (o virtual2)", "on Windows the virtual webcam is chosen with --to virtual (or virtual2)"));
        }
        return Ok(Box::new(win::UnityCapture::new(slot.unwrap_or(1) - 1)));
    }
    #[cfg(target_os = "linux")]
    {
        let dev = match slot {
            Some(n) => loopback_devices(Path::new("/sys/class/video4linux")).into_iter().nth(n as usize - 1).with_context(|| {
                tr!(
                    "nessuna webcam virtuale: serve il modulo v4l2loopback (Diagnostica → Webcam virtuale → Ripara)",
                    "no virtual webcam: the v4l2loopback module is needed (Diagnostics → Virtual webcam → Repair)"
                )
            })?,
            None => target.to_path_buf(),
        };
        return Ok(Box::new(V4l2::start(&dev)?));
    }
    #[allow(unreachable_code)]
    {
        let _ = slot;
        bail!(tr!(
            "webcam virtuale non disponibile su questo sistema: si può guardare la webcam nella finestra di LanUSB o registrarla con --record",
            "virtual webcam not available on this system: you can watch the webcam in the LanUSB window or record it with --record"
        ))
    }
}

/// Dispositivi v4l2loopback (`/dev/videoN`), prima quelli di LanUSB.
pub fn loopback_devices(sys_class: &Path) -> Vec<PathBuf> {
    let mut v: Vec<(bool, u32, PathBuf)> = std::fs::read_dir(sys_class)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let file = e.file_name().to_string_lossy().into_owned();
            let n: u32 = file.strip_prefix("video")?.parse().ok()?;
            let name = std::fs::read_to_string(e.path().join("name")).unwrap_or_default();
            // I dispositivi v4l2loopback non hanno un dispositivo fisico dietro.
            let loopback = name.contains("LanUSB") || name.to_lowercase().contains("dummy") || name.to_lowercase().contains("loopback") || !e.path().join("device").join("driver").exists();
            loopback.then(|| (!name.contains("LanUSB"), n, PathBuf::from(format!("/dev/{file}"))))
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, _, p)| p).collect()
}

/// Opzioni consigliate del modulo (nome visibile ai programmi, due webcam).
/// (Le virgolette racchiudono tutto il valore: il kernel divide alle virgole.)
pub const V4L2LOOPBACK_OPTIONS: &str = "devices=2 video_nr=40,41 card_label=\"LanUSB Webcam,LanUSB Webcam #2\" exclusive_caps=1,1";

/// Filtro DirectShow (64 bit) registrato: chiave del CLSID di Unity Capture.
#[cfg(windows)]
const FILTER_CLSID: &str = r"HKLM\SOFTWARE\Classes\CLSID\{5C2CD55C-92AD-4999-8666-912BD3E70010}";

/// File del filtro accanto al programma (cartella `vcam`, 64 e 32 bit).
#[cfg(windows)]
fn filter_files() -> Option<(PathBuf, PathBuf)> {
    let dir = std::env::current_exe().ok()?.parent()?.join("vcam");
    let f = (dir.join("UnityCaptureFilter64.dll"), dir.join("UnityCaptureFilter32.dll"));
    f.0.is_file().then_some(f)
}

#[cfg(any(windows, target_os = "linux"))]
fn quiet(cmd: &str, args: &[&str]) -> std::process::Command {
    let mut c = std::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
}

/// La webcam virtuale c'è? `Ok(descrizione)` oppure `Err(cosa manca)`.
pub fn status() -> Result<String, String> {
    #[cfg(windows)]
    {
        let ok = quiet("reg", &["query", FILTER_CLSID]).output().is_ok_and(|o| o.status.success());
        return if ok {
            Ok(tr!(format!("«{NAME}» disponibile per i programmi di questo PC"), format!("«{NAME}» available to the programs on this PC")))
        } else {
            Err(tr!("filtro della webcam virtuale non registrato", "virtual webcam filter not registered").into())
        };
    }
    #[cfg(target_os = "linux")]
    {
        let devs = loopback_devices(Path::new("/sys/class/video4linux"));
        return if devs.is_empty() {
            Err(tr!("modulo v4l2loopback non caricato", "v4l2loopback module not loaded").into())
        } else {
            Ok(devs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(", "))
        };
    }
    #[allow(unreachable_code)]
    Err(tr!("non disponibile su macOS (serve un'estensione fotocamera firmata da Apple)", "not available on macOS (it needs a Camera Extension signed by Apple)").into())
}

/// Si può installare da qui (riparazione della Diagnostica)?
pub fn can_install() -> bool {
    #[cfg(windows)]
    let ok = filter_files().is_some();
    #[cfg(not(windows))]
    let ok = cfg!(target_os = "linux");
    ok
}

/// Installa la webcam virtuale (come amministratore).
pub fn install() -> Result<String, String> {
    #[cfg(windows)]
    {
        let (dll64, dll32) = filter_files().ok_or_else(|| tr!("file del filtro mancanti (reinstallare LanUSB)", "filter files missing (reinstall LanUSB)").to_string())?;
        let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into());
        let name = format!("/i:UnityCaptureName={NAME}");
        for (regsvr, dll) in [(format!(r"{windir}\System32\regsvr32.exe"), &dll64), (format!(r"{windir}\SysWOW64\regsvr32.exe"), &dll32)] {
            if !dll.is_file() || !Path::new(&regsvr).is_file() {
                continue;
            }
            let st = quiet(&regsvr, &["/s", &dll.to_string_lossy(), &name, "/i:UnityCaptureDevices=2"]).status().map_err(|e| e.to_string())?;
            if !st.success() && dll == &dll64 {
                return Err(format!("regsvr32: {st}"));
            }
        }
        // Gli aggiornamenti la registrano di nuovo.
        let _ = quiet("reg", &["add", r"HKLM\Software\LanUSB", "/v", "VirtualWebcam", "/t", "REG_SZ", "/d", "1", "/f"]).status();
        return status();
    }
    #[cfg(target_os = "linux")]
    {
        let run = |cmd: &str, args: &[&str]| -> Result<String, String> {
            let o = quiet(cmd, args).env("DEBIAN_FRONTEND", "noninteractive").output().map_err(|e| format!("{cmd}: {e}"))?;
            let text = format!("{}{}", lanusb_core::text::decode(&o.stdout), lanusb_core::text::decode(&o.stderr));
            if o.status.success() {
                Ok(text)
            } else {
                Err(format!("{cmd} {}: {}", args.join(" "), text.trim().lines().last().unwrap_or_default()))
            }
        };
        if run("modinfo", &["v4l2loopback"]).is_err() {
            let _ = run("apt-get", &["update"]);
            // Il modulo si compila per il kernel in uso (DKMS).
            let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
            let _ = run("apt-get", &["install", "-y", &format!("linux-headers-{}", release.trim())]);
            run("apt-get", &["install", "-y", "v4l2loopback-dkms"])?;
        }
        // Nome «LanUSB Webcam», due webcam, anche ai prossimi avvii.
        std::fs::write("/etc/modprobe.d/lanusb-webcam.conf", format!("# LanUSB: webcam virtuali\noptions v4l2loopback {V4L2LOOPBACK_OPTIONS}\n")).map_err(|e| e.to_string())?;
        let conf = Path::new("/etc/modules-load.d/lanusb.conf");
        let mut mods: Vec<String> = std::fs::read_to_string(conf).unwrap_or_default().lines().map(str::to_string).collect();
        if !mods.iter().any(|l| l.trim() == "v4l2loopback") {
            mods.push("v4l2loopback".into());
            let _ = std::fs::write(conf, mods.join("\n") + "\n");
        }
        run("modprobe", &["v4l2loopback"])?;
        // udev crea /dev/videoN subito dopo.
        for _ in 0..20 {
            if let Ok(s) = status() {
                return Ok(s);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        return status();
    }
    #[allow(unreachable_code)]
    status()
}

/// JPEG → RGBA con le righe dal basso verso l'alto (formato del filtro
/// DirectShow). Restituisce larghezza, altezza e pixel.
pub fn jpeg_to_rgba_bottom_up(jpeg: &[u8]) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    jpeg_to_rgba_fit(jpeg, usize::MAX)
}

/// Come [`jpeg_to_rgba_bottom_up`], decodificando già ridotta (1/2, 1/4,
/// 1/8: costa meno) se i pixel RGBA supererebbero `max_bytes`.
pub fn jpeg_to_rgba_fit(jpeg: &[u8], max_bytes: usize) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    let mut d = jpeg_decoder::Decoder::new(jpeg);
    d.read_info().context("JPEG")?;
    let info = d.info().context("JPEG")?;
    let (w, h) = (usize::from(info.width), usize::from(info.height));
    if w * h * 4 > max_bytes {
        if let Some(k) = [2usize, 4, 8].into_iter().find(|k| (w / k) * (h / k) * 4 <= max_bytes) {
            d.scale((w / k) as u16, (h / k) as u16).context("JPEG")?;
        }
    }
    let px = d.decode().context("JPEG")?;
    let info = d.info().context("JPEG")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let bpp = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => 3,
        jpeg_decoder::PixelFormat::L8 => 1,
        f => bail!("JPEG: {f:?}"),
    };
    if px.len() < w * h * bpp {
        bail!("JPEG: {}", tr!("immagine incompleta", "incomplete image"));
    }
    let mut out = vec![255u8; w * h * 4];
    for y in 0..h {
        let src = &px[y * w * bpp..(y + 1) * w * bpp];
        let dst = &mut out[(h - 1 - y) * w * 4..(h - y) * w * 4];
        for x in 0..w {
            let (r, g, b) = if bpp == 3 { (src[x * 3], src[x * 3 + 1], src[x * 3 + 2]) } else { (src[x], src[x], src[x]) };
            dst[x * 4] = r;
            dst[x * 4 + 1] = g;
            dst[x * 4 + 2] = b;
        }
    }
    Ok((w as u32, h as u32, out))
}

#[cfg(target_os = "linux")]
struct V4l2 {
    dev: PathBuf,
    /// ffmpeg che decodifica e scrive nel dispositivo (si avvia alla prima
    /// immagine, quando si sanno codec e misura).
    child: Option<(std::process::Child, VideoCodec)>,
    size: Option<(u32, u32)>,
    look: crate::look::Look,
}

#[cfg(target_os = "linux")]
impl V4l2 {
    fn start(dev: &Path) -> anyhow::Result<Self> {
        crate::video::find_ffmpeg().context(tr!("serve ffmpeg (apt install ffmpeg)", "ffmpeg is needed (apt install ffmpeg)"))?;
        Ok(Self { dev: dev.to_path_buf(), child: None, size: None, look: Default::default() })
    }

    fn stop(&mut self) {
        if let Some((mut c, _)) = self.child.take() {
            drop(c.stdin.take());
            let _ = c.wait();
        }
    }
}

#[cfg(target_os = "linux")]
impl Sink for V4l2 {
    fn frame(&mut self, p: &crate::video::Part) -> anyhow::Result<()> {
        use std::io::Write;
        if self.look.pause {
            // Il modulo tiene l'ultima immagine da solo.
            return Ok(());
        }
        if self.child.as_ref().is_some_and(|(_, c)| *c != p.codec) {
            self.stop();
        }
        if self.child.is_none() {
            if !p.key {
                return Ok(()); // si aspetta un fotogramma che si decodifica da solo
            }
            // Misura fissa per tutta la sessione: i cambi di gradino non
            // cambiano la webcam vista dai programmi.
            let (w, h) = *self.size.get_or_insert_with(|| crate::video::fit_size(p.size.or_else(|| lanusb_core::abr::jpeg_size(&p.data)), MAX_WIDTH, MAX_HEIGHT));
            let out: Vec<String> = ["-vf", &self.look.filter(w, h), "-pix_fmt", "yuv420p", "-f", "v4l2", &self.dev.to_string_lossy()].iter().map(|x| x.to_string()).collect();
            let mut c = crate::video::spawn_decoder(p.codec, &out).context(tr!("ffmpeg non parte", "ffmpeg does not start"))?;
            if let Some(i) = c.stdin.as_mut() {
                let _ = i.write_all(crate::video::decoder_preamble(p.codec));
            }
            self.child = Some((c, p.codec));
        }
        let ok = self.child.as_mut().and_then(|(c, _)| c.stdin.as_mut()).is_some_and(|i| i.write_all(&crate::video::decoder_bytes(p)).is_ok());
        if !ok {
            self.stop();
            bail!(tr!(
                format!("la webcam virtuale {} non accetta il video (modulo v4l2loopback caricato?)", self.dev.display()),
                format!("the virtual webcam {} does not accept the video (v4l2loopback module loaded?)", self.dev.display())
            ));
        }
        Ok(())
    }
    fn look(&mut self, l: crate::look::Look) {
        let held = l.pause && !self.look.pause;
        self.look = l;
        if !held {
            // Riparte con il filtro nuovo al prossimo fotogramma chiave.
            self.stop();
        }
    }
    fn label(&self) -> String {
        let name = std::fs::read_to_string(Path::new("/sys/class/video4linux").join(self.dev.file_name().unwrap_or_default()).join("name")).unwrap_or_default();
        match name.trim() {
            "" => self.dev.display().to_string(),
            n => format!("{n} ({})", self.dev.display()),
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for V4l2 {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Memoria condivisa del filtro Unity Capture (vedi `Source/shared.inl`
/// del progetto): mutex, evento "immagine inviata", evento "immagine
/// voluta" e un'intestazione seguita dai pixel RGBA a 8 bit.
#[cfg(windows)]
pub mod win {
    use super::*;
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Memory::{MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS};
    use windows_sys::Win32::System::Threading::{CreateEventW, OpenEventW, OpenMutexW, ReleaseMutex, SetEvent, WaitForSingleObject};

    const SYNCHRONIZE: u32 = 0x0010_0000;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const FILE_MAP_WRITE: u32 = 0x0002;
    /// Intestazione: maxSize, width, height, stride, format, resizemode,
    /// mirrormode, timeout (8 interi a 32 bit), poi i pixel.
    const HEADER: usize = 32;
    const RESIZE_LINEAR: i32 = 1;
    /// Dopo quanto il filtro mostra "trasmissione ferma" (ms).
    const TIMEOUT_MS: i32 = 2000;

    /// Gli oggetti condivisi con il filtro.
    struct Shm {
        slot: u32,
        mutex: HANDLE,
        want: HANDLE,
        sent: HANDLE,
        file: HANDLE,
        view: *mut u8,
        /// Avvisato che nessun programma usa ancora la webcam.
        waiting_told: bool,
    }

    // Le maniglie si usano da un thread alla volta (dietro un Mutex).
    unsafe impl Send for Shm {}

    fn name(base: &str, slot: u32) -> Vec<u16> {
        // Webcam 0: nome senza numero (compatibile con il filtro).
        let mut n: Vec<u16> = base.encode_utf16().collect();
        if slot > 0 {
            n.push(u16::from(b'0') + slot as u16);
        }
        n.push(0);
        n
    }

    fn label(slot: u32) -> String {
        if slot == 0 { NAME.to_string() } else { format!("{NAME} #{}", slot + 1) }
    }

    impl Shm {
        fn new(slot: u32) -> Self {
            Self { slot, mutex: std::ptr::null_mut(), want: std::ptr::null_mut(), sent: std::ptr::null_mut(), file: std::ptr::null_mut(), view: std::ptr::null_mut(), waiting_told: false }
        }

        /// Gli oggetti condivisi esistono solo mentre un programma ha la
        /// webcam aperta (li crea il filtro): si riprova a ogni immagine.
        fn open(&mut self) -> bool {
            if !self.view.is_null() {
                return true;
            }
            let ok = unsafe {
                if self.mutex.is_null() {
                    self.mutex = OpenMutexW(SYNCHRONIZE, 0, name("UnityCapture_Mutx", self.slot).as_ptr());
                    if self.mutex.is_null() {
                        return self.tell_waiting();
                    }
                }
                WaitForSingleObject(self.mutex, 0xFFFF_FFFF);
                let ok = (|| {
                    if self.want.is_null() {
                        self.want = CreateEventW(std::ptr::null(), 0, 0, name("UnityCapture_Want", self.slot).as_ptr());
                        if self.want.is_null() {
                            return false;
                        }
                    }
                    if self.sent.is_null() {
                        self.sent = OpenEventW(EVENT_MODIFY_STATE, 0, name("UnityCapture_Sent", self.slot).as_ptr());
                        if self.sent.is_null() {
                            return false;
                        }
                    }
                    if self.file.is_null() {
                        self.file = OpenFileMappingW(FILE_MAP_WRITE, 0, name("UnityCapture_Data", self.slot).as_ptr());
                        if self.file.is_null() {
                            return false;
                        }
                    }
                    let v: MEMORY_MAPPED_VIEW_ADDRESS = MapViewOfFile(self.file, FILE_MAP_WRITE, 0, 0, 0);
                    self.view = v.Value as *mut u8;
                    !self.view.is_null()
                })();
                ReleaseMutex(self.mutex);
                ok
            };
            ok || self.tell_waiting()
        }

        fn tell_waiting(&mut self) -> bool {
            if !self.waiting_told {
                self.waiting_told = true;
                println!("{}", tr!(format!("In attesa che un programma apra «{}»…", label(self.slot)), format!("Waiting for a program to open «{}»…", label(self.slot))));
            }
            false
        }

        /// Byte massimi di un'immagine (li scrive il filtro).
        fn max(&self) -> usize {
            unsafe { std::ptr::read_unaligned(self.view as *const u32) as usize }
        }

        /// Pixel RGBA dal basso verso l'alto.
        fn write(&mut self, w: u32, h: u32, rgba: &[u8]) -> anyhow::Result<()> {
            if !self.open() {
                return Ok(());
            }
            if rgba.len() > self.max() {
                bail!(tr!("immagine troppo grande per la webcam virtuale", "image too large for the virtual webcam"));
            }
            unsafe {
                WaitForSingleObject(self.mutex, 0xFFFF_FFFF);
                let hdr = self.view as *mut i32;
                // [0] = maxSize (lo scrive il filtro).
                for (i, v) in [w as i32, h as i32, w as i32, 0, RESIZE_LINEAR, 0, TIMEOUT_MS].into_iter().enumerate() {
                    std::ptr::write_unaligned(hdr.add(1 + i), v);
                }
                std::ptr::copy_nonoverlapping(rgba.as_ptr(), self.view.add(HEADER), rgba.len());
                ReleaseMutex(self.mutex);
                SetEvent(self.sent);
            }
            Ok(())
        }

        fn close(&mut self) {
            unsafe {
                if !self.view.is_null() {
                    UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as _ });
                }
                for h in [self.mutex, self.want, self.sent, self.file] {
                    if !h.is_null() {
                        CloseHandle(h);
                    }
                }
            }
            *self = Self::new(self.slot);
        }
    }

    impl Drop for Shm {
        fn drop(&mut self) {
            self.close();
        }
    }

    /// ffmpeg che decodifica i fotogrammi compressi (nel chip video) e un
    /// thread che porta ogni immagine al filtro appena è pronta.
    struct Decoder {
        child: std::process::Child,
        codec: VideoCodec,
        reader: Option<std::thread::JoinHandle<()>>,
    }

    impl Drop for Decoder {
        fn drop(&mut self) {
            drop(self.child.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
            if let Some(r) = self.reader.take() {
                let _ = r.join();
            }
        }
    }

    pub struct UnityCapture {
        slot: u32,
        shm: Arc<Mutex<Shm>>,
        decoder: Option<Decoder>,
        size: Option<(u32, u32)>,
        look: Arc<Mutex<Pose>>,
    }

    /// Inquadratura di adesso e, in pausa, l'immagine che resta.
    #[derive(Default)]
    struct Pose {
        look: crate::look::Look,
        still: Option<(u32, u32, Vec<u8>)>,
    }

    /// Un'immagine intera al filtro, inquadrata come chiesto.
    fn put(shm: &mut Shm, pose: &Mutex<Pose>, w: u32, h: u32, rgba: &[u8]) -> anyhow::Result<()> {
        let mut p = pose.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let (true, Some((w, h, still))) = (p.look.pause, &p.still) {
            // Si rimanda: il filtro senza immagini direbbe «fermo».
            return shm.write(*w, *h, still);
        }
        let made = (!p.look.plain()).then(|| p.look.apply(w, h, rgba, true));
        let out = made.as_deref().unwrap_or(rgba);
        shm.write(w, h, out)?;
        if p.look.pause {
            p.still = Some((w, h, out.to_vec()));
        }
        Ok(())
    }

    impl UnityCapture {
        pub fn new(slot: u32) -> Self {
            Self { slot, shm: Arc::new(Mutex::new(Shm::new(slot))), decoder: None, size: None, look: Arc::default() }
        }

        fn start_decoder(&mut self, p: &crate::video::Part) -> anyhow::Result<()> {
            use std::io::{Read, Write};
            // Misura fissa per tutta la sessione: i cambi di gradino non
            // cambiano la webcam vista dai programmi.
            let (w, h) = *self.size.get_or_insert_with(|| crate::video::fit_size(p.size, MAX_WIDTH, MAX_HEIGHT));
            // Il filtro vuole le righe dal basso verso l'alto.
            let out: Vec<String> = ["-vf", &format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,vflip"), "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"].iter().map(|x| x.to_string()).collect();
            let mut child = crate::video::spawn_decoder(p.codec, &out).context(tr!("ffmpeg non parte", "ffmpeg does not start"))?;
            if let Some(i) = child.stdin.as_mut() {
                let _ = i.write_all(crate::video::decoder_preamble(p.codec));
            }
            let mut stdout = child.stdout.take().context("ffmpeg")?;
            let (shm, look) = (self.shm.clone(), self.look.clone());
            let reader = std::thread::spawn(move || {
                let mut buf = vec![0u8; (w * h * 4) as usize];
                while stdout.read_exact(&mut buf).is_ok() {
                    let mut g = shm.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Err(e) = put(&mut g, &look, w, h, &buf) {
                        eprintln!("{e}");
                    }
                }
            });
            self.decoder = Some(Decoder { child, codec: p.codec, reader: Some(reader) });
            Ok(())
        }
    }

    impl Sink for UnityCapture {
        fn frame(&mut self, p: &crate::video::Part) -> anyhow::Result<()> {
            use std::io::Write;
            if p.codec == VideoCodec::Mjpeg {
                self.decoder = None;
                let mut shm = self.shm.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if !shm.open() {
                    return Ok(());
                }
                let max = shm.max();
                let (w, h, rgba) = jpeg_to_rgba_fit(&p.data, max)?;
                return put(&mut shm, &self.look, w, h, &rgba);
            }
            if self.decoder.as_ref().is_some_and(|d| d.codec != p.codec) {
                self.decoder = None;
            }
            if self.decoder.is_none() {
                if !p.key {
                    return Ok(()); // si aspetta un fotogramma che si decodifica da solo
                }
                self.start_decoder(p)?;
            }
            let ok = self.decoder.as_mut().and_then(|d| d.child.stdin.as_mut()).is_some_and(|i| i.write_all(&crate::video::decoder_bytes(p)).is_ok());
            if !ok {
                self.decoder = None;
                bail!(tr!("il decodificatore video si è fermato: riparte al prossimo fotogramma chiave", "the video decoder stopped: it restarts at the next key frame"));
            }
            Ok(())
        }

        fn look(&mut self, l: crate::look::Look) {
            let mut p = self.look.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            p.look = l;
            p.still = None;
        }

        fn label(&self) -> String {
            label(self.slot)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_flips_rows() {
        // 32×16: metà alta rossa, metà bassa blu.
        let (w, h) = (32u16, 16u16);
        let mut rgb = Vec::new();
        for y in 0..h {
            for _ in 0..w {
                rgb.extend_from_slice(if y < h / 2 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        let mut jpeg = Vec::new();
        jpeg_encoder::Encoder::new(&mut jpeg, 95).encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        let (dw, dh, px) = jpeg_to_rgba_bottom_up(&jpeg).unwrap();
        assert_eq!((dw, dh), (32, 16));
        assert_eq!(px.len(), 32 * 16 * 4);
        assert!(px.chunks(4).all(|p| p[3] == 255));
        // Prima riga del buffer = riga in basso dell'immagine (blu).
        assert!(px[2] > 200 && px[0] < 60, "{:?}", &px[0..4]);
        // Ultima riga = in alto (rossa).
        let last = &px[px.len() - 4..];
        assert!(last[0] > 200 && last[2] < 60, "{last:?}");
        // Anche l'immagine di prova del principale.
        assert!(jpeg_to_rgba_bottom_up(&crate::video::test_jpeg(1)).is_ok());
        // Troppo grande per il filtro: decodificata già a metà.
        let (sw, sh, spx) = jpeg_to_rgba_fit(&jpeg, 16 * 8 * 4).unwrap();
        assert_eq!((sw, sh, spx.len()), (16, 8, 16 * 8 * 4));
    }

    #[test]
    fn finds_loopback_devices() {
        let dir = tempfile::tempdir().unwrap();
        let mk = |n: &str, name: &str, physical: bool| {
            let d = dir.path().join(n);
            std::fs::create_dir_all(d.join(if physical { "device/driver" } else { "x" })).unwrap();
            std::fs::write(d.join("name"), name).unwrap();
        };
        mk("video0", "HD Webcam", true);
        mk("video40", "LanUSB Webcam", false);
        mk("video41", "LanUSB Webcam #2", false);
        mk("video9", "Dummy video device (0x0000)", false);
        let v = loopback_devices(dir.path());
        assert_eq!(v, vec![PathBuf::from("/dev/video40"), PathBuf::from("/dev/video41"), PathBuf::from("/dev/video9")]);
    }
}
