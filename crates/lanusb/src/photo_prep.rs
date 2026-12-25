//! Foto da stampare con CUPS (server Debian e Mac): i suoi filtri non
//! guardano né l'orientamento scritto dal telefono né il profilo colore del
//! file. Qui la foto si raddrizza e si porta in sRGB prima di mandarla. Su
//! Windows lo fa lo script di stampa.
//!
//! Una foto già dritta e già in sRGB (quasi tutte) passa com'è, senza essere
//! ricompressa.

use std::path::{Path, PathBuf};

/// Quello che serve sapere di un JPEG.
#[derive(Debug, Default, PartialEq)]
struct Head {
    /// 1–8, come nell'EXIF.
    orientation: u8,
    icc: Vec<u8>,
}

/// Da che parte sta il sopra (1–8, 1 = già dritta).
pub fn orientation(b: &[u8]) -> u8 {
    head(b).map_or(1, |h| h.orientation)
}

/// Il profilo colore scritto nel JPEG, vuoto se non c'è.
pub fn icc(b: &[u8]) -> Vec<u8> {
    head(b).map(|h| h.icc).unwrap_or_default()
}

fn head(b: &[u8]) -> Option<Head> {
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut h = Head { orientation: 1, icc: Vec::new() };
    let mut parts: Vec<(u8, &[u8])> = Vec::new();
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF {
        let m = b[i + 1];
        if m == 0xFF {
            i += 1;
            continue;
        }
        if m == 0xDA || m == 0xD9 {
            break;
        }
        let len = usize::from(b[i + 2]) << 8 | usize::from(b[i + 3]);
        let Some(seg) = b.get(i + 4..i + 2 + len) else { break };
        if m == 0xE1 {
            if let Some(o) = seg.strip_prefix(b"Exif\0\0").and_then(exif_orientation) {
                h.orientation = o;
            }
        } else if m == 0xE2 {
            if let Some(p) = seg.strip_prefix(b"ICC_PROFILE\0").filter(|p| p.len() > 2) {
                parts.push((p[0], &p[2..]));
            }
        }
        i += 2 + len;
    }
    parts.sort_by_key(|p| p.0);
    h.icc = parts.iter().flat_map(|p| p.1.iter().copied()).collect();
    Some(h)
}

fn exif_orientation(t: &[u8]) -> Option<u8> {
    let le = match t.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let u16_ = |o: usize| t.get(o..o + 2).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_ = |o: usize| t.get(o..o + 4).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) });
    let ifd = u32_(4)? as usize;
    (0..usize::from(u16_(ifd)?)).map(|k| ifd + 2 + k * 12).find(|&e| u16_(e) == Some(0x0112)).and_then(|e| u16_(e + 8)).and_then(|v| u8::try_from(v).ok()).filter(|v| (1..=8).contains(v))
}

// ------------------------------------------------------------ colore

/// Profilo RGB «a matrice» (sRGB, Adobe RGB, Display P3, ProPhoto…).
struct Matrix {
    /// Da 0–255 a luce lineare, per canale.
    curve: [Vec<f32>; 3],
    /// Colonne: XYZ (D50) dei tre primari.
    xyz: [[f32; 3]; 3],
}

fn matrix_profile(p: &[u8]) -> Option<Matrix> {
    if p.get(16..20)? != b"RGB " || p.get(20..24)? != b"XYZ " {
        return None;
    }
    let u32_ = |b: &[u8], o: usize| b.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    let fix = |b: &[u8], o: usize| u32_(b, o).map(|v| v as i32 as f32 / 65536.0);
    let tag = |sig: &[u8]| {
        (0..u32_(p, 128)?.min(100) as usize).map(|k| 132 + k * 12).find(|&e| p.get(e..e + 4) == Some(sig)).and_then(|e| {
            let (o, n) = (u32_(p, e + 4)? as usize, u32_(p, e + 8)? as usize);
            p.get(o..o.checked_add(n)?)
        })
    };
    // Con tabelle (stampanti, scanner) non basta la matrice.
    if tag(b"A2B0").is_some() {
        return None;
    }
    let xyz = |s: &[u8]| tag(s).and_then(|t| Some([fix(t, 8)?, fix(t, 12)?, fix(t, 16)?]));
    let curve = |s: &[u8]| -> Option<Vec<f32>> {
        let t = tag(s)?;
        let f: Box<dyn Fn(f32) -> f32> = match t.get(..4)? {
            b"curv" => {
                let n = u32_(t, 8)? as usize;
                let v: Vec<f32> = t.get(12..12 + n.checked_mul(2)?)?.chunks(2).map(|c| f32::from(u16::from_be_bytes([c[0], c[1]]))).collect();
                match n {
                    0 => Box::new(|x| x),
                    1 => {
                        let g = v[0] / 256.0;
                        Box::new(move |x| x.powf(g))
                    }
                    _ => Box::new(move |x| {
                        let k = x * (v.len() - 1) as f32;
                        let (a, r) = (k.floor() as usize, k.fract());
                        (v[a] + (v[(a + 1).min(v.len() - 1)] - v[a]) * r) / 65535.0
                    }),
                }
            }
            b"para" => {
                let kind = usize::from(u16::from_be_bytes([*t.get(8)?, *t.get(9)?]));
                let n = *[1, 3, 4, 5, 7].get(kind)?;
                let mut q = [0f32; 7];
                for (i, v) in q.iter_mut().take(n).enumerate() {
                    *v = fix(t, 12 + i * 4)?;
                }
                let [g, a, b, c, d, e, f] = q;
                match kind {
                    0 => Box::new(move |x| x.powf(g)),
                    1 => Box::new(move |x| if x >= -b / a { (a * x + b).powf(g) } else { 0.0 }),
                    2 => Box::new(move |x| if x >= -b / a { (a * x + b).powf(g) + c } else { c }),
                    3 => Box::new(move |x| if x >= d { (a * x + b).powf(g) } else { c * x }),
                    _ => Box::new(move |x| if x >= d { (a * x + b).powf(g) + e } else { c * x + f }),
                }
            }
            _ => return None,
        };
        Some((0..256).map(|i| f(i as f32 / 255.0)).collect())
    };
    let m = Matrix { curve: [curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?], xyz: [xyz(b"rXYZ")?, xyz(b"gXYZ")?, xyz(b"bXYZ")?] };
    m.curve.iter().flatten().chain(m.xyz.iter().flatten()).all(|v| v.is_finite()).then_some(m)
}

struct ToSrgb {
    m: Matrix,
    /// Da luce lineare (0–4095) a sRGB.
    out: Vec<u8>,
    k: [[f32; 3]; 3],
}

impl ToSrgb {
    fn new(m: Matrix) -> Self {
        // XYZ D50 → sRGB lineare (adattamento di Bradford).
        const X: [[f32; 3]; 3] = [[3.133_856, -1.616_867, -0.490_615], [-0.978_768, 1.916_142, 0.033_454], [0.071_945, -0.228_991, 1.405_243]];
        let mut k = [[0f32; 3]; 3];
        for (r, row) in k.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|i| X[r][i] * m.xyz[c][i]).sum();
            }
        }
        let out = (0..4096)
            .map(|i| {
                let l = i as f32 / 4095.0;
                let s = if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
                (s * 255.0).round() as u8
            })
            .collect();
        Self { m, out, k }
    }

    fn pixel(&self, p: [u8; 3]) -> [u8; 3] {
        let l = [self.m.curve[0][usize::from(p[0])], self.m.curve[1][usize::from(p[1])], self.m.curve[2][usize::from(p[2])]];
        [0, 1, 2].map(|r| {
            let v = self.k[r][0] * l[0] + self.k[r][1] * l[1] + self.k[r][2] * l[2];
            self.out[(v.clamp(0.0, 1.0) * 4095.0).round() as usize]
        })
    }

    /// Già sRGB, a meno di arrotondamenti.
    fn same(&self) -> bool {
        [[255, 0, 0], [0, 255, 0], [0, 0, 255], [128, 128, 128], [200, 120, 60], [30, 90, 160], [255, 255, 255]].iter().all(|&p| self.pixel(p).iter().zip(p).all(|(a, b)| a.abs_diff(b) <= 4))
    }
}

// ------------------------------------------------------------ orientamento

/// Misure dopo aver raddrizzato, e da dove viene ogni punto.
fn turn(px: &[u8], w: usize, h: usize, ch: usize, o: u8) -> (Vec<u8>, usize, usize) {
    if o <= 1 {
        return (px.to_vec(), w, h);
    }
    let (nw, nh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; px.len()];
    for y in 0..nh {
        for x in 0..nw {
            let (sx, sy) = match o {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            let (s, d) = ((sy * w + sx) * ch, (y * nw + x) * ch);
            out[d..d + ch].copy_from_slice(&px[s..s + ch]);
        }
    }
    (out, nw, nh)
}

/// Copia dritta e in sRGB accanto al file; `None` se va già bene così (o se
/// non è un JPEG che sappiamo leggere: ci pensa il driver).
pub fn for_cups(file: &Path) -> Option<PathBuf> {
    let mut start = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(std::fs::File::open(file).ok()?, 4 << 20), &mut start).ok()?;
    let h = head(&start)?;
    let color = matrix_profile(&h.icc).map(ToSrgb::new).filter(|c| !c.same());
    if h.orientation == 1 && color.is_none() {
        return None;
    }
    drop(start);
    let data = std::fs::read(file).ok()?;
    let mut d = jpeg_decoder::Decoder::new(&data[..]);
    let mut px = d.decode().map_err(|e| tracing::warn!("foto non raddrizzata prima della stampa: {e}")).ok()?;
    let i = d.info()?;
    let (ch, kind) = match i.pixel_format {
        jpeg_decoder::PixelFormat::L8 => (1, jpeg_encoder::ColorType::Luma),
        jpeg_decoder::PixelFormat::RGB24 => (3, jpeg_encoder::ColorType::Rgb),
        _ => return None,
    };
    if let (Some(c), 3) = (&color, ch) {
        px.chunks_exact_mut(3).for_each(|p| p.copy_from_slice(&c.pixel([p[0], p[1], p[2]])));
    }
    let (px, w, h_) = turn(&px, usize::from(i.width), usize::from(i.height), ch, h.orientation);
    let out = file.with_extension("dritta.jpg");
    let mut e = jpeg_encoder::Encoder::new_file(&out, 97).ok()?;
    e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    if let Err(e) = e.encode(&px, w as u16, h_ as u16, kind) {
        let _ = std::fs::remove_file(&out);
        tracing::warn!("foto non raddrizzata prima della stampa: {e}");
        return None;
    }
    tracing::info!("foto preparata per la stampa: orientamento {}{}", h.orientation, if color.is_some() { ", colori portati in sRGB" } else { "" });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exif(o: u16) -> Vec<u8> {
        let mut t = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
        t.extend(o.to_be_bytes());
        t.extend([0, 0, 0, 0, 0, 0]);
        t
    }

    /// Profilo a matrice con gamma semplice (0 = la curva di sRGB).
    fn icc(prim: [[f32; 3]; 3], gamma: f32) -> Vec<u8> {
        let mut p = vec![0u8; 128];
        p[16..20].copy_from_slice(b"RGB ");
        p[20..24].copy_from_slice(b"XYZ ");
        p.extend(6u32.to_be_bytes());
        let mut data: Vec<u8> = Vec::new();
        let base = 132 + 6 * 12;
        for (i, s) in [b"rXYZ", b"gXYZ", b"bXYZ", b"rTRC", b"gTRC", b"bTRC"].iter().enumerate() {
            let mut d: Vec<u8> = Vec::new();
            if i < 3 {
                d.extend(b"XYZ \0\0\0\0");
                prim[i].iter().for_each(|v| d.extend(((v * 65536.0) as i32).to_be_bytes()));
            } else if gamma == 0.0 {
                // La curva vera di sRGB (parametrica, tipo 3).
                d.extend(b"para\0\0\0\0\0\x03\0\0");
                [2.4f32, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.040_45].iter().for_each(|v| d.extend(((v * 65536.0) as i32).to_be_bytes()));
            } else {
                d.extend(b"curv\0\0\0\0\0\0\0\x01");
                d.extend(((gamma * 256.0) as u16).to_be_bytes());
                d.extend([0, 0]);
            }
            p.extend(*s);
            p.extend(((base + data.len()) as u32).to_be_bytes());
            p.extend((d.len() as u32).to_be_bytes());
            data.extend(d);
        }
        p.extend(data);
        p
    }
    const ADOBE: [[f32; 3]; 3] = [[0.609_74, 0.311_11, 0.019_47], [0.205_28, 0.625_67, 0.060_87], [0.149_19, 0.063_22, 0.744_57]];
    const SRGB: [[f32; 3]; 3] = [[0.436_07, 0.222_49, 0.013_92], [0.385_15, 0.716_87, 0.097_08], [0.143_07, 0.060_61, 0.714_1]];

    fn jpeg(dir: &Path, name: &str, o: u16, profile: Option<Vec<u8>>, f: impl Fn(usize, usize) -> [u8; 3]) -> PathBuf {
        let p = dir.join(name);
        let px: Vec<u8> = (0..32 * 64).flat_map(|i| f(i % 64, i / 64)).collect();
        let mut e = jpeg_encoder::Encoder::new_file(&p, 100).unwrap();
        e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
        e.add_app_segment(1, &exif(o)).unwrap();
        if let Some(c) = profile {
            e.add_icc_profile(&c).unwrap();
        }
        e.encode(&px, 64, 32, jpeg_encoder::ColorType::Rgb).unwrap();
        p
    }

    fn read(p: &Path) -> (Vec<u8>, usize, usize) {
        let b = std::fs::read(p).unwrap();
        let mut d = jpeg_decoder::Decoder::new(&b[..]);
        let px = d.decode().unwrap();
        let i = d.info().unwrap();
        (px, usize::from(i.width), usize::from(i.height))
    }

    #[test]
    fn upright_photos_are_left_alone() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(for_cups(&jpeg(d.path(), "a.jpg", 1, None, |_, _| [9, 9, 9])), None);
        assert_eq!(for_cups(&jpeg(d.path(), "b.jpg", 1, Some(icc(SRGB, 0.0)), |_, _| [9, 9, 9])), None, "sRGB: niente da fare");
        std::fs::write(d.path().join("c.pdf"), b"%PDF").unwrap();
        assert_eq!(for_cups(&d.path().join("c.pdf")), None);
    }

    #[test]
    fn phone_photo_is_turned_upright() {
        let d = tempfile::tempdir().unwrap();
        // Rosso in alto a sinistra nel file. Con 6 (telefono in verticale)
        // la foto dritta lo ha in alto a destra; con 8 in basso a sinistra.
        let red = |x: usize, y: usize| if x < 16 && y < 16 { [250, 0, 0] } else { [0, 0, 250] };
        for (o, at) in [(6, (24, 8)), (8, (8, 56)), (3, (56, 24))] {
            let out = for_cups(&jpeg(d.path(), "t.jpg", o, None, red)).unwrap();
            let (px, w, h) = read(&out);
            assert_eq!((w, h), if o == 3 { (64, 32) } else { (32, 64) });
            for y in [8, h - 8] {
                for x in [8, w - 8] {
                    let i = (y * w + x) * 3;
                    assert_eq!(px[i] > 128, (x, y) == at, "orientamento {o} punto {x},{y}");
                }
            }
        }
    }

    #[test]
    fn adobe_rgb_becomes_srgb() {
        let d = tempfile::tempdir().unwrap();
        let out = for_cups(&jpeg(d.path(), "adobe.jpg", 1, Some(icc(ADOBE, 2.199_2)), |_, _| [200, 100, 50])).unwrap();
        let (px, ..) = read(&out);
        // Valore di riferimento: (227, 100, 42) ± arrotondamenti del JPEG.
        for (v, want) in px[..3].iter().zip([227u8, 100, 42]) {
            assert!(v.abs_diff(want) <= 4, "{:?}", &px[..3]);
        }
        // I grigi restano grigi.
        let c = ToSrgb::new(matrix_profile(&icc(ADOBE, 2.199_2)).unwrap());
        for g in [0u8, 60, 128, 255] {
            let p = c.pixel([g, g, g]);
            assert!(p.iter().all(|v| v.abs_diff(g) <= 4), "{g}: {p:?}");
        }
    }
}
