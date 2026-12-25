//! Come il cliente vuole una foto: ritagliata, in bianco e nero (dalla 0.4.13).
//! L'originale non si tocca mai: la versione ritoccata si fa quando serve, per
//! stampare o per vederla, e sta accanto in `ritocchi`.

use serde::{Deserialize, Serialize};
use std::path::{Path as FsPath, PathBuf};

pub const DIR: &str = "ritocchi";
/// Un ritaglio più piccolo di così è un errore del dito.
const LEAST: f64 = 0.08;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    /// Sinistra, alto, larghezza, altezza: da 0 a 1, sulla foto già dritta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[f64; 4]>,
    /// L'inquadratura scelta è in piedi.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tall: bool,
    /// In bianco e nero.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub bw: bool,
}

impl Edit {
    /// Solo ritocchi possibili; `None` se la foto resta com'è.
    pub fn clean(mut self) -> Option<Self> {
        self.crop = self.crop.filter(|c| c.iter().all(|v| v.is_finite())).and_then(|[x, y, w, h]| {
            let (w, h) = (w.clamp(LEAST, 1.0), h.clamp(LEAST, 1.0));
            let (x, y) = (x.clamp(0.0, 1.0 - w), y.clamp(0.0, 1.0 - h));
            // Tutta la foto non è un ritaglio.
            (w < 0.998 || h < 0.998).then_some([x, y, w, h].map(|v| (v * 1e5).round() / 1e5))
        });
        self.tall &= self.crop.is_some();
        (self.crop.is_some() || self.bw).then_some(self)
    }

    /// «Bianco e nero, ritaglio verticale».
    pub fn text(&self) -> String {
        use lanusb_core::tr;
        let mut t: Vec<&str> = Vec::new();
        if self.bw {
            t.push(tr!("bianco e nero", "black and white"));
        }
        if self.crop.is_some() {
            t.push(if self.tall { tr!("ritaglio verticale", "portrait crop") } else { tr!("ritaglio orizzontale", "landscape crop") });
        }
        t.join(", ")
    }
}

/// Applica il ritocco a un JPEG. `to`: lato lungo del risultato, se deve
/// essere piccolo. Il profilo colore resta quello della foto.
pub fn render(jpg: &[u8], e: &Edit, to: Option<usize>) -> Option<Vec<u8>> {
    let mut d = jpeg_decoder::Decoder::new(jpg);
    d.set_max_decoding_buffer_size(600 << 20);
    let px = d.decode().ok()?;
    let i = d.info()?;
    let ch = match i.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => 3,
        jpeg_decoder::PixelFormat::L8 => 1,
        _ => return None,
    };
    let (sw, sh) = (usize::from(i.width), usize::from(i.height));
    let o = crate::photo_prep::orientation(jpg);
    let (w, h) = if o >= 5 { (sh, sw) } else { (sw, sh) };
    let [x, y, cw, chh] = e.crop.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let at = |v: f64, n: usize| ((v * n as f64).round() as usize).min(n.saturating_sub(1));
    let (x0, y0) = (at(x, w), at(y, h));
    let (tw, th) = (((cw * w as f64).round() as usize).clamp(1, w - x0), ((chh * h as f64).round() as usize).clamp(1, h - y0));
    let mut out = Vec::with_capacity(tw * th * 3);
    for yy in y0..y0 + th {
        for xx in x0..x0 + tw {
            let (sx, sy) = crate::thumb::upright(o, sw, sh, xx, yy);
            let p = &px[(sy * sw + sx) * ch..][..ch];
            let c = if ch == 3 { [p[0], p[1], p[2]] } else { [p[0]; 3] };
            // Gli stessi pesi dell'anteprima sul tablet.
            out.extend(if e.bw { [((u32::from(c[0]) * 2126 + u32::from(c[1]) * 7152 + u32::from(c[2]) * 722 + 5000) / 10_000) as u8; 3] } else { c });
        }
    }
    drop(px);
    if let Some(to) = to {
        return crate::thumb::encode(&out, tw, th, 3, to);
    }
    let mut v = Vec::new();
    let mut enc = jpeg_encoder::Encoder::new(&mut v, 96);
    enc.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    let icc = crate::photo_prep::icc(jpg);
    if !icc.is_empty() {
        let _ = enc.add_icc_profile(&icc);
    }
    enc.encode(&out, tw as u16, th as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(v)
}

/// La foto ritoccata a piena grandezza, per il cliente `who`; `d` è la
/// cartella del lavoro. `None`: di questo file non si sa fare.
pub fn edited(d: &FsPath, who: &str, src: &FsPath, e: &Edit) -> Option<PathBuf> {
    let name = crate::thumb::tag(src)?;
    let m = std::fs::metadata(src).ok()?;
    let mut key = crc32fast::Hasher::new();
    key.update(&serde_json::to_vec(e).ok()?);
    key.update(format!("{:?}{}", m.modified().ok(), m.len()).as_bytes());
    let (dir, start) = (d.join(DIR), format!("{who}.{name}."));
    let at = dir.join(format!("{start}{:08x}.jpg", key.finalize()));
    if at.is_file() {
        return Some(at);
    }
    let v = render(&crate::thumb::whole(src)?, e, None)?;
    std::fs::create_dir_all(&dir).ok()?;
    // Un ritaglio cambiato dieci volte tiene solo l'ultimo.
    for f in std::fs::read_dir(&dir).ok()?.flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&start)) {
        let _ = std::fs::remove_file(f.path());
    }
    lanusb_core::fsutil::write_atomic(&at, &v).ok()?;
    Some(at)
}

/// Il cliente è stato tolto.
pub fn forget(d: &FsPath, who: &str) {
    for f in std::fs::read_dir(d.join(DIR)).into_iter().flatten().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&format!("{who}."))) {
        let _ = std::fs::remove_file(f.path());
    }
}

/// Il nome con cui esce: dopo il ritocco è sempre un JPEG.
pub fn out_name(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, e)) if matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "jpe") => name.to_string(),
        Some((s, _)) => format!("{s}.jpg"),
        None => format!("{name}.jpg"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(w: u16, h: u16, f: impl Fn(u16, u16) -> [u8; 3]) -> Vec<u8> {
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [x, y])).collect::<Vec<_>>().chunks(2).flat_map(|p| f(p[0], p[1])).collect();
        let mut v = Vec::new();
        jpeg_encoder::Encoder::new(&mut v, 95).encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        v
    }

    fn pixels(j: &[u8]) -> (usize, usize, Vec<u8>) {
        let mut d = jpeg_decoder::Decoder::new(j);
        let p = d.decode().unwrap();
        let i = d.info().unwrap();
        (i.width.into(), i.height.into(), p)
    }

    #[test]
    fn only_edits_that_make_sense() {
        assert_eq!(Edit::default().clean(), None);
        assert_eq!(Edit { crop: Some([0.0, 0.0, 1.0, 1.0]), tall: true, bw: false }.clean(), None);
        assert_eq!(Edit { crop: Some([f64::NAN, 0.0, 0.5, 0.5]), ..Default::default() }.clean(), None);
        let e = Edit { crop: Some([0.9, -3.0, 0.5, 0.0]), tall: true, bw: true }.clean().unwrap();
        assert_eq!(e.crop, Some([0.5, 0.0, 0.5, LEAST]));
        assert_eq!(serde_json::to_string(&Edit { bw: true, ..Default::default() }).unwrap(), r#"{"bw":true}"#);
    }

    #[test]
    fn the_crop_is_where_the_customer_drew_it() {
        // Metà sinistra rossa, metà destra verde.
        let j = photo(400, 200, |x, _| if x < 200 { [220, 20, 20] } else { [20, 200, 20] });
        let (w, h, p) = pixels(&render(&j, &Edit { crop: Some([0.5, 0.25, 0.5, 0.5]), ..Default::default() }, None).unwrap());
        assert_eq!((w, h), (200, 100));
        let c = &p[(50 * w + 100) * 3..][..3];
        assert!(c[1] > 150 && c[0] < 60, "{c:?}");
        // In bianco e nero i tre colori sono uguali.
        let (_, _, p) = pixels(&render(&j, &Edit { bw: true, ..Default::default() }, Some(100)).unwrap());
        assert!(p.chunks(3).all(|c| c[0].abs_diff(c[1]) < 4 && c[1].abs_diff(c[2]) < 4));
    }

    #[test]
    fn a_new_edit_replaces_the_old_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("files")).unwrap();
        let src = d.path().join("files/a.jpg");
        let j = photo(300, 200, |_, _| [90, 90, 90]);
        std::fs::write(&src, &j).unwrap();
        let e = |w: f64| Edit { crop: Some([0.0, 0.0, w, w]), ..Default::default() };
        let a = edited(d.path(), "w1", &src, &e(0.5)).unwrap();
        assert_eq!(edited(d.path(), "w1", &src, &e(0.5)).unwrap(), a);
        let b = edited(d.path(), "w1", &src, &e(0.6)).unwrap();
        edited(d.path(), "w2", &src, &e(0.6)).unwrap();
        assert!(!a.exists() && b.exists());
        assert_eq!(std::fs::read_dir(d.path().join(DIR)).unwrap().count(), 2);
        assert_eq!(std::fs::read(&src).unwrap(), j);
        // Due cartelle con gli stessi numeri non si confondono.
        let other = d.path().join("altra/a.jpg");
        std::fs::create_dir_all(other.parent().unwrap()).unwrap();
        std::fs::copy(&src, &other).unwrap();
        assert_ne!(edited(d.path(), "w1", &other, &e(0.6)).unwrap(), b);
        assert!(b.exists());
        assert_eq!(out_name("x.PNG"), "x.jpg");
    }
}
