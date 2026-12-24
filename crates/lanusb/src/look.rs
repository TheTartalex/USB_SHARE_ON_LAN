//! **Inquadratura della webcam virtuale** (dalla 0.4.4): ingrandimento,
//! rotazione, specchio e pausa di quello che vedono Zoom, Teams, OBS…,
//! decisi da «Guarda live» mentre il video va. La finestra scrive un file
//! per webcam, chi trasmette lo rilegge quando cambia.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// 1 = immagine intera.
    pub zoom: f64,
    /// Centro dell'inquadratura nell'immagine già girata (0–1).
    pub x: f64,
    pub y: f64,
    /// 0, 90, 180, 270 in senso orario.
    pub rot: u32,
    pub mirror: bool,
    /// Chi guarda resta sull'ultima immagine.
    pub pause: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self { zoom: 1.0, x: 0.5, y: 0.5, rot: 0, mirror: false, pause: false }
    }
}

impl Look {
    /// Valori sempre usabili, qualunque cosa arrivi.
    pub fn clean(self) -> Self {
        let f = |v: f64, d: f64, lo: f64, hi: f64| if v.is_finite() { (v.clamp(lo, hi) * 10_000.0).round() / 10_000.0 } else { d };
        Self { zoom: f(self.zoom, 1.0, 1.0, 12.0), x: f(self.x, 0.5, 0.0, 1.0), y: f(self.y, 0.5, 0.0, 1.0), rot: self.rot / 90 % 4 * 90, ..self }
    }

    /// L'immagine com'è, senza ritocchi.
    pub fn plain(&self) -> bool {
        self.zoom <= 1.0 && self.rot == 0 && !self.mirror
    }

    /// Filtro di ffmpeg che porta l'immagine a `w`×`h`: prima ritaglia (così
    /// si ingrandisce solo quello che serve), poi adatta.
    pub fn filter(&self, w: u32, h: u32) -> String {
        let l = self.clean();
        let mut v: Vec<String> = Vec::new();
        if l.mirror {
            v.push("hflip".into());
        }
        match l.rot {
            90 => v.push("transpose=clock".into()),
            180 => v.push("hflip,vflip".into()),
            270 => v.push("transpose=cclock".into()),
            _ => {}
        }
        if l.zoom > 1.0 {
            // `k`: di quanto si ingrandisce l'immagine per stare in w×h.
            let k = format!("(min({w}/iw\\,{h}/ih)*{})", l.zoom);
            v.push(format!("crop=w=min(iw\\,{w}/{k}):h=min(ih\\,{h}/{k}):x=clip(iw*{}-ow/2\\,0\\,iw-ow):y=clip(ih*{}-oh/2\\,0\\,ih-oh)", l.x, l.y));
        }
        v.push(format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2"));
        v.join(",")
    }

    /// Lo stesso su un'immagine RGBA già pronta, `w`×`h` resta uguale.
    /// `bottom_up`: righe dal basso verso l'alto (filtro DirectShow).
    pub fn apply(&self, w: u32, h: u32, src: &[u8], bottom_up: bool) -> Vec<u8> {
        let l = self.clean();
        let (w, h) = (w as usize, h as usize);
        let mut out = vec![0u8; w * h * 4];
        if w < 2 || h < 2 || src.len() < out.len() {
            return out;
        }
        let side = matches!(l.rot, 90 | 270);
        let (rw, rh) = if side { (h as f64, w as f64) } else { (w as f64, h as f64) };
        let k = (w as f64 / rw).min(h as f64 / rh) * l.zoom;
        // Quanta immagine girata si vede, e da dove comincia.
        let span = |view: usize, len: f64, c: f64| {
            let seen = (view as f64 / k).min(len);
            let from = (len * c - seen / 2.0).clamp(0.0, len - seen);
            // Primo pixel dell'uscita: le bande nere stanno ai lati uguali.
            (from - (view as f64 / k - seen) / 2.0, len)
        };
        let ((fx, lx), (fy, ly)) = (span(w, rw, l.x), span(h, rh, l.y));
        // Con soli angoli retti ogni asse dell'uscita dipende da uno solo
        // dell'immagine: due tabelle bastano, niente conti per pixel.
        let table = |n: usize, from: f64, len: f64| -> Vec<Option<(u32, u32, u32)>> {
            (0..n)
                .map(|i| {
                    let p = from + (i as f64 + 0.5) / k;
                    if p < 0.0 || p >= len {
                        return None;
                    }
                    let p = (p - 0.5).clamp(0.0, len - 1.0);
                    let a = p.floor();
                    Some((a as u32, (a as u32 + 1).min(len as u32 - 1), ((p - a) * 256.0) as u32))
                })
                .collect()
        };
        let (tx, ty) = (table(w, fx, lx), table(h, fy, ly));
        let turn = |(a, b, f): (u32, u32, u32), len: usize| (len as u32 - 1 - a, len as u32 - 1 - b, f);
        // Colonna dell'immagine originale: dalla x (o dalla y, se girata).
        let row = |y: usize, line: &mut [u8]| {
            let Some(ry) = ty[y] else { return };
            for (x, px) in line.chunks_exact_mut(4).enumerate() {
                let Some(rx) = tx[x] else {
                    px[3] = 255;
                    continue;
                };
                let (mut sx, sy) = match l.rot {
                    90 => (ry, turn(rx, h)),
                    180 => (turn(rx, w), turn(ry, h)),
                    270 => (turn(ry, w), rx),
                    _ => (rx, ry),
                };
                if l.mirror {
                    sx = turn(sx, w);
                }
                let at = |x: u32, y: u32| {
                    let y = if bottom_up { h - 1 - y as usize } else { y as usize };
                    (y * w + x as usize) * 4
                };
                let (a, b, c, d) = (at(sx.0, sy.0), at(sx.1, sy.0), at(sx.0, sy.1), at(sx.1, sy.1));
                for i in 0..3 {
                    let up = u32::from(src[a + i]) * (256 - sx.2) + u32::from(src[b + i]) * sx.2;
                    let down = u32::from(src[c + i]) * (256 - sx.2) + u32::from(src[d + i]) * sx.2;
                    px[i] = ((up * (256 - sy.2) + down * sy.2) >> 16) as u8;
                }
                px[3] = 255;
            }
        };
        // Più righe insieme: a 4K un nucleo solo non starebbe dietro ai 30 fps.
        let jobs = std::thread::available_parallelism().map_or(1, |n| n.get().clamp(1, 4)).min(h);
        let per = h.div_ceil(jobs);
        std::thread::scope(|s| {
            for (j, part) in out.chunks_mut(per * w * 4).enumerate() {
                let row = &row;
                s.spawn(move || {
                    for (i, line) in part.chunks_exact_mut(w * 4).enumerate() {
                        let y = j * per + i;
                        row(if bottom_up { h - 1 - y } else { y }, line);
                    }
                });
            }
        });
        out
    }
}

fn file(key: &str) -> PathBuf {
    let k: String = key.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    crate::gui::user_dir().join("webcam").join(format!("{k}.json"))
}

pub fn load(key: &str) -> Look {
    std::fs::read(file(key)).ok().and_then(|b| serde_json::from_slice::<Look>(&b).ok()).unwrap_or_default().clean()
}

pub fn save(key: &str, l: Look) -> std::io::Result<()> {
    let p = file(key);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    lanusb_core::fsutil::write_atomic(&p, &serde_json::to_vec(&l.clean()).unwrap_or_default())
}

/// Chi trasmette: l'inquadratura di adesso, riletta quando il file cambia.
pub struct Follow {
    path: PathBuf,
    key: String,
    checked: Instant,
    stamp: Option<SystemTime>,
    pub now: Look,
}

impl Follow {
    pub fn new(key: &str) -> Self {
        let mut l = load(key);
        // La pausa di ieri non lascia nero il video di oggi.
        if l.pause {
            l.pause = false;
            let _ = save(key, l);
        }
        let path = file(key);
        let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        Self { path, key: key.into(), checked: Instant::now(), stamp, now: l }
    }

    /// `true` quando l'inquadratura è cambiata.
    pub fn poll(&mut self) -> bool {
        if self.checked.elapsed() < Duration::from_millis(60) {
            return false;
        }
        self.checked = Instant::now();
        let s = std::fs::metadata(&self.path).and_then(|m| m.modified()).ok();
        if s == self.stamp {
            return false;
        }
        self.stamp = s;
        let l = load(&self.key);
        std::mem::replace(&mut self.now, l) != l
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quattro quadranti di colori diversi: si vede da che parte è girata.
    fn quad(w: usize, h: usize, flip: bool) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            let y = if flip { h - 1 - y } else { y };
            for x in 0..w {
                v.extend_from_slice(&[if x < w / 2 { 200 } else { 0 }, if y < h / 2 { 200 } else { 0 }, 50, 255]);
            }
        }
        v
    }

    fn px(v: &[u8], w: usize, x: usize, y: usize) -> (bool, bool, bool) {
        let i = (y * w + x) * 4;
        (v[i] > 100, v[i + 1] > 100, v[i + 2] > 20)
    }

    #[test]
    fn turns_mirrors_and_zooms() {
        let (w, h) = (160usize, 90usize);
        let img = quad(w, h, false);
        let go = |l: Look| l.apply(w as u32, h as u32, &img, false);
        assert_eq!(go(Look::default()), img);
        // In alto a sinistra: rosso e verde. Specchiata va a destra.
        assert_eq!(px(&go(Look { mirror: true, ..Default::default() }), w, 150, 5), (true, true, true));
        assert_eq!(px(&go(Look { rot: 180, ..Default::default() }), w, 150, 85), (true, true, true));
        // Girata di 90° in senso orario: l'angolo in alto a sinistra va in
        // alto a destra, con le bande nere ai lati.
        let r = go(Look { rot: 90, ..Default::default() });
        assert_eq!(px(&r, w, 2, 45), (false, false, false));
        assert_eq!(px(&r, w, 98, 5), (true, true, true));
        assert_eq!(px(&r, w, 62, 5), (true, false, true), "in basso a sinistra va in alto a sinistra");
        let r = go(Look { rot: 270, ..Default::default() });
        assert_eq!(px(&r, w, 62, 85), (true, true, true));
        // Ingrandita sull'angolo in basso a destra: solo quello.
        let z = go(Look { zoom: 3.0, x: 1.0, y: 1.0, ..Default::default() });
        assert!((0..h).step_by(7).all(|y| (0..w).step_by(9).all(|x| px(&z, w, x, y) == (false, false, true))));
        // Righe al contrario: stesso risultato, capovolto.
        let l = Look { rot: 90, mirror: true, zoom: 1.7, x: 0.3, y: 0.8, pause: false };
        let (a, b) = (l.apply(w as u32, h as u32, &img, false), l.apply(w as u32, h as u32, &quad(w, h, true), true));
        for y in 0..h {
            assert_eq!(a[y * w * 4..(y + 1) * w * 4], b[(h - 1 - y) * w * 4..(h - y) * w * 4], "riga {y}");
        }
    }

    #[test]
    fn bad_values_are_harmless() {
        let l: Look = serde_json::from_str(r#"{"zoom":900,"x":-3,"rot":95}"#).unwrap();
        assert_eq!(l.clean(), Look { zoom: 12.0, x: 0.0, rot: 90, ..Default::default() });
        assert_eq!(Look { zoom: f64::NAN, ..Default::default() }.clean(), Look::default());
        assert!(Look::default().filter(640, 360).starts_with("scale=640:360"));
    }

    /// ffmpeg e il nostro calcolo devono mostrare la stessa inquadratura.
    #[test]
    fn same_picture_as_ffmpeg() {
        let Some(ff) = crate::video::find_ffmpeg() else { return };
        let (w, h) = (320u32, 180u32);
        let img = quad(w as usize, h as usize, false);
        for l in [Look { zoom: 2.5, x: 0.4, y: 0.7, ..Default::default() }, Look { rot: 90, mirror: true, zoom: 1.5, x: 0.6, y: 0.4, pause: false }, Look { rot: 270, ..Default::default() }] {
            use std::io::Write;
            let mut c = std::process::Command::new(&ff)
                .args(["-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", "320x180", "-i", "pipe:0", "-vf", &l.filter(w, h), "-frames:v", "1", "-pix_fmt", "rgba", "-f", "rawvideo", "pipe:1"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(&img).unwrap();
            let theirs = c.wait_with_output().unwrap().stdout;
            let ours = l.apply(w, h, &img, false);
            assert_eq!(theirs.len(), ours.len(), "{l:?}");
            let (mut diff, mut n) = (0, 0);
            for (y, x) in (0..180).flat_map(|y| (0..320).map(move |x| (y, x))) {
                n += 1;
                diff += usize::from(px(&theirs, 320, x, y) != px(&ours, 320, x, y));
            }
            assert!(diff * 100 < n * 3, "{l:?}: {diff} su {n} diversi");
        }
    }
}
