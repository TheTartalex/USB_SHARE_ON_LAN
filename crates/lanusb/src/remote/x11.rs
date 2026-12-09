//! Debian (X11): finestra trovata e comandata con `xdotool`, catturata con
//! `ffmpeg -f x11grab -window_id` (immagini JPEG senza passare dal disco).

use super::{to_pixels, x11_keysym, Surface, ViewerMsg, WindowInfo};
use crate::video::MjpegSplitter;
use bytes::Bytes;
use lanusb_core::autoshare::remoteapp::RemoteAppConfig;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Win {
    id: u64,
    w: u32,
    h: u32,
}

struct Capture {
    child: Child,
    latest: Arc<Mutex<(u64, Option<Bytes>)>>,
    seen: u64,
    win: Win,
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub struct X11Surface {
    exe: String,
    pid: Option<u32>,
    fps: u32,
    display: String,
    xdotool: PathBuf,
    ffmpeg: PathBuf,
    win: Option<Win>,
    capture: Option<Capture>,
    /// Nascosto: schermo senza monitor (Xvfb) e programma aperto lì.
    hidden: Option<Hidden>,
}

struct Hidden {
    xvfb: Child,
    app: Child,
}

impl Drop for Hidden {
    fn drop(&mut self) {
        // Il programma vive solo per le postazioni: si chiude con la trasmissione.
        let _ = self.app.kill();
        let _ = self.app.wait();
        let _ = self.xvfb.kill();
        let _ = self.xvfb.wait();
    }
}

/// Dimensione dello schermo nascosto (ci stanno le finestre dei programmi
/// del laboratorio; la postazione la vede rimpicciolita se serve).
const HIDDEN_SCREEN: &str = "1920x1200x24";

fn in_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

impl X11Surface {
    pub fn new(app: &RemoteAppConfig, pid: Option<u32>, fps: u32) -> Result<Self, String> {
        let display = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()).ok_or(lanusb_core::tr!("nessuno schermo sul server: serve una sessione grafica (DISPLAY)", "no screen on the server: a graphical session is needed (DISPLAY)"))?;
        Self::with_display(app, pid, fps, &display)
    }

    /// **Nascosto**: il programma si apre su uno schermo senza monitor
    /// (Xvfb), che chi è al principale non vede; ogni apertura ha il suo.
    pub fn hidden(app: &RemoteAppConfig, fps: u32) -> Result<Self, String> {
        if !in_path("Xvfb") {
            return Err(lanusb_core::tr!("manca Xvfb sul server (apt install xvfb)", "Xvfb is missing on the server (apt install xvfb)").into());
        }
        let n = (90..400)
            .find(|n| !std::path::Path::new(&format!("/tmp/.X11-unix/X{n}")).exists() && !std::path::Path::new(&format!("/tmp/.X{n}-lock")).exists())
            .ok_or(lanusb_core::tr!("nessuno schermo nascosto libero", "no free hidden screen"))?;
        let display = format!(":{n}");
        let mut xvfb = Command::new("Xvfb")
            .args([display.as_str(), "-screen", "0", HIDDEN_SCREEN, "-nolisten", "tcp"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| lanusb_core::tr!(format!("Xvfb non parte: {e}"), format!("Xvfb does not start: {e}")))?;
        let sock = std::path::PathBuf::from(format!("/tmp/.X11-unix/X{n}"));
        let t = std::time::Instant::now();
        while !sock.exists() {
            if t.elapsed() > std::time::Duration::from_secs(10) || xvfb.try_wait().ok().flatten().is_some() {
                let _ = xvfb.kill();
                let _ = xvfb.wait();
                return Err(lanusb_core::tr!("lo schermo nascosto non parte", "the hidden screen does not start").into());
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut cmd = Command::new(&app.exe);
        cmd.args(&app.args).env("DISPLAY", &display).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        if let Some(dir) = std::path::Path::new(&app.exe).parent().filter(|d| d.is_dir()) {
            cmd.current_dir(dir);
        }
        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = xvfb.kill();
                let _ = xvfb.wait();
                return Err(lanusb_core::tr!(format!("il programma non si apre sul server: {e}"), format!("the program does not open on the server: {e}")));
            }
        };
        let pid = child.id();
        // Come Specchio, ma sullo schermo nascosto.
        let mut s = match Self::with_display(app, Some(pid), fps, &display) {
            Ok(s) => s,
            Err(e) => {
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                let _ = xvfb.kill();
                let _ = xvfb.wait();
                return Err(e);
            }
        };
        s.hidden = Some(Hidden { xvfb, app: child });
        Ok(s)
    }

    fn with_display(app: &RemoteAppConfig, pid: Option<u32>, fps: u32, display: &str) -> Result<Self, String> {
        let xdotool = PathBuf::from("xdotool");
        if Command::new(&xdotool).arg("version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_err() {
            return Err(lanusb_core::tr!("manca xdotool sul server (apt install xdotool)", "xdotool is missing on the server (apt install xdotool)").into());
        }
        let ffmpeg = crate::video::find_ffmpeg().ok_or(lanusb_core::tr!("manca ffmpeg sul server (apt install ffmpeg)", "ffmpeg is missing on the server (apt install ffmpeg)"))?;
        Ok(Self { exe: app.exe.clone(), pid, fps, display: display.to_string(), xdotool, ffmpeg, win: None, capture: None, hidden: None })
    }

    fn xdo(&self, args: &[String]) -> Result<String, String> {
        let out = Command::new(&self.xdotool).args(args).env("DISPLAY", &self.display).stdin(Stdio::null()).output().map_err(|e| format!("xdotool: {e}"))?;
        if !out.status.success() {
            return Err(format!("xdotool {}: {}", args.first().map(String::as_str).unwrap_or(""), lanusb_core::text::decode(&out.stderr).trim()));
        }
        Ok(lanusb_core::text::decode(&out.stdout).into_owned())
    }

    fn ids(out: &str) -> Vec<u64> {
        out.split_whitespace().filter_map(|s| s.parse().ok()).collect()
    }

    /// Finestre visibili del programma.
    fn windows(&self) -> Vec<u64> {
        let mut ids = Vec::new();
        for p in lanusb_core::apphost::related_pids(&self.exe, self.pid) {
            if let Ok(o) = self.xdo(&["search".into(), "--onlyvisible".into(), "--pid".into(), p.to_string()]) {
                ids.extend(Self::ids(&o));
            }
        }
        if ids.is_empty() {
            // Programmi che non dichiarano il processo: si cerca per classe.
            let stem = lanusb_core::apphost::process_name(&self.exe);
            let stem = stem.split('.').next().unwrap_or(&stem).to_string();
            if let Ok(o) = self.xdo(&["search".into(), "--onlyvisible".into(), "--classname".into(), format!("^{stem}$")]) {
                ids.extend(Self::ids(&o));
            }
        }
        ids
    }

    fn geometry(&self, id: u64) -> Option<(u32, u32)> {
        let o = self.xdo(&["getwindowgeometry".into(), "--shell".into(), id.to_string()]).ok()?;
        let get = |k: &str| o.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')?.trim().parse::<u32>().ok());
        Some((get("WIDTH")?, get("HEIGHT")?))
    }

    fn start_capture(&mut self, win: Win) -> Result<(), String> {
        self.capture = None;
        let mut child = Command::new(&self.ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "x11grab", "-framerate"])
            .arg(self.fps.to_string())
            .arg("-window_id")
            .arg(format!("0x{:x}", win.id))
            .arg("-i")
            .arg(&self.display)
            .args(["-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:v", "mjpeg", "-q:v", "6", "-f", "mjpeg", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| lanusb_core::tr!(format!("ffmpeg non parte: {e}"), format!("ffmpeg does not start: {e}")))?;
        let mut out = child.stdout.take().ok_or(lanusb_core::tr!("ffmpeg senza uscita", "ffmpeg without output"))?;
        let latest: Arc<Mutex<(u64, Option<Bytes>)>> = Arc::default();
        let l2 = latest.clone();
        std::thread::spawn(move || {
            let mut split = MjpegSplitter::default();
            let mut buf = vec![0u8; 256 * 1024];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Some(f) = split.push(&buf[..n]).pop() {
                    let mut g = l2.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    g.0 += 1;
                    g.1 = Some(f);
                }
            }
        });
        self.capture = Some(Capture { child, latest, seen: 0, win });
        Ok(())
    }

    fn win(&self) -> Result<Win, String> {
        self.win.ok_or_else(|| lanusb_core::tr!("finestra del programma non trovata", "program window not found").into())
    }
}

fn button(b: u8) -> String {
    match b {
        1 => "2",
        2 => "3",
        _ => "1",
    }
    .into()
}

impl Surface for X11Surface {
    fn locate(&mut self) -> Result<Option<WindowInfo>, String> {
        let ids = self.windows();
        if ids.is_empty() {
            self.win = None;
            self.capture = None;
            return Ok(None);
        }
        let active = self.xdo(&["getactivewindow".into()]).ok().and_then(|o| Self::ids(&o).first().copied());
        let id = match active {
            Some(a) if ids.contains(&a) => a,
            _ => match self.win {
                Some(w) if ids.contains(&w.id) => w.id,
                _ => *ids.last().unwrap(),
            },
        };
        let Some((w, h)) = self.geometry(id) else { return Ok(None) };
        let win = Win { id, w, h };
        if self.win != Some(win) || self.capture.is_none() {
            self.win = Some(win);
            self.start_capture(win)?;
        }
        let title = self.xdo(&["getwindowname".into(), id.to_string()]).unwrap_or_default().trim().to_string();
        Ok(Some(WindowInfo { title, w, h }))
    }

    fn grab(&mut self) -> Result<Option<Bytes>, String> {
        let Some(c) = &mut self.capture else { return Ok(None) };
        if let Ok(Some(st)) = c.child.try_wait() {
            let win = c.win;
            self.capture = None;
            self.start_capture(win)?;
            return Err(lanusb_core::tr!(format!("cattura interrotta ({st}), riavviata"), format!("capture interrupted ({st}), restarted")));
        }
        let g = c.latest.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if g.0 == c.seen {
            return Ok(None);
        }
        let f = g.1.clone();
        let seq = g.0;
        drop(g);
        c.seen = seq;
        Ok(f)
    }

    fn inject(&mut self, m: &ViewerMsg) -> Result<(), String> {
        let w = self.win()?;
        let at = |x: f64, y: f64| {
            let (px, py) = to_pixels(x, y, w.w, w.h);
            vec!["mousemove".to_string(), "--window".into(), w.id.to_string(), px.to_string(), py.to_string()]
        };
        let args: Vec<String> = match m {
            ViewerMsg::Move { x, y } => at(*x, *y),
            ViewerMsg::Down { b, x, y } => [at(*x, *y), vec!["mousedown".into(), button(*b)]].concat(),
            ViewerMsg::Up { b, x, y } => [at(*x, *y), vec!["mouseup".into(), button(*b)]].concat(),
            ViewerMsg::Wheel { dy, x, y } => {
                let n = dy.abs().round().max(1.0) as u32;
                [at(*x, *y), vec!["click".into(), "--repeat".into(), n.to_string(), if *dy > 0.0 { "5" } else { "4" }.into()]].concat()
            }
            ViewerMsg::Key { code, down } => {
                let Some(sym) = x11_keysym(code) else { return Ok(()) };
                vec![if *down { "keydown" } else { "keyup" }.into(), sym]
            }
            ViewerMsg::Text { text } => vec!["type".into(), "--delay".into(), "0".into(), "--".into(), text.clone()],
            ViewerMsg::Take | ViewerMsg::Release | ViewerMsg::Close | ViewerMsg::Refresh | ViewerMsg::Patches { .. } => return Ok(()),
        };
        self.xdo(&args).map(|_| ())
    }
}
