//! **Più foto in una scansione**: trova le foto appoggiate sul vetro, le
//! raddrizza e le salva una per una (dalla 0.4.3).
//!
//! La scansione arriva in PNG e non viene mai tenuta tutta in memoria: si
//! legge a righe una prima volta per farne una copia piccola (circa 100 dpi)
//! su cui cercare le foto, poi una volta per ogni foto tenendo solo le righe
//! che la contengono. Così anche un server poco potente regge i 1200 dpi.
//!
//! Il fondo è il colore più comune lungo i bordi del vetro: va bene sia il
//! coperchio bianco sia un foglio scuro appoggiato sopra (che serve per le
//! foto con il bordo bianco, altrimenti indistinguibile dal coperchio).

use lanusb_core::autoshare::pdf;
use lanusb_core::autoshare::scan::ScanFormat;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

/// Oltre, è rumore o un vetro sporco.
const MAX_PHOTOS: usize = 40;
/// Lato minimo di una foto (più piccola di una fototessera) in millimetri.
const MIN_SIDE_MM: f64 = 15.0;
const MIN_AREA_MM2: f64 = 400.0;

/// Copia piccola della scansione, a colori.
pub struct Thumb {
    pub w: usize,
    pub h: usize,
    pub rgb: Vec<u8>,
    pub dpi: f64,
}

/// Una foto: rettangolo ruotato di `angle` radianti attorno al centro, in
/// pixel della copia piccola.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Photo {
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    pub angle: f64,
}

impl Photo {
    fn corners(&self) -> [(f64, f64); 4] {
        let (s, c) = self.angle.sin_cos();
        [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)].map(|(a, b)| {
            let (x, y) = (a * self.w, b * self.h);
            (self.cx + x * c - y * s, self.cy + x * s + y * c)
        })
    }

    /// Rettangolo dritto che la contiene: (x0, y0, x1, y1).
    fn bounds(&self) -> (f64, f64, f64, f64) {
        self.corners().iter().fold((f64::MAX, f64::MAX, f64::MIN, f64::MIN), |b, p| (b.0.min(p.0), b.1.min(p.1), b.2.max(p.0), b.3.max(p.1)))
    }

    fn contains(&self, x: f64, y: f64) -> bool {
        let (s, c) = self.angle.sin_cos();
        let (dx, dy) = (x - self.cx, y - self.cy);
        (dx * c + dy * s).abs() <= self.w / 2.0 && (dy * c - dx * s).abs() <= self.h / 2.0
    }
}

// ------------------------------------------------------------ ricerca

/// Colore del fondo e soglia oltre la quale un punto non è fondo.
fn background(t: &Thumb) -> ([i32; 3], i32) {
    let band = ((t.dpi * 3.0 / 25.4) as usize).clamp(2, (t.w.min(t.h) / 4).max(2));
    let mut px: Vec<[u8; 3]> = Vec::new();
    for y in 0..t.h {
        for x in 0..t.w {
            if x < band || y < band || x + band >= t.w || y + band >= t.h {
                let i = (y * t.w + x) * 3;
                px.push([t.rgb[i], t.rgb[i + 1], t.rgb[i + 2]]);
            }
        }
    }
    let luma = |p: &[u8; 3]| (i32::from(p[0]) * 3 + i32::from(p[1]) * 6 + i32::from(p[2])) / 10;
    let mut hist = [0u32; 256];
    px.iter().for_each(|p| hist[luma(p) as usize] += 1);
    // Il livello più comune, contando anche i vicini (±4).
    let sum = |l: i32| ((l - 4).max(0)..=(l + 4).min(255)).map(|k| hist[k as usize]).sum::<u32>();
    let mode = (0..256).max_by_key(|l| sum(*l)).unwrap_or(255);
    px.retain(|p| (luma(p) - mode).abs() <= 12);
    let median = |v: &mut Vec<i32>| {
        let m = v.len() / 2;
        *v.select_nth_unstable(m).1
    };
    let mut bg = [255; 3];
    let mut noise = 0;
    if !px.is_empty() {
        for c in 0..3 {
            let mut v: Vec<i32> = px.iter().map(|p| i32::from(p[c])).collect();
            bg[c] = median(&mut v);
            let mut d: Vec<i32> = v.iter().map(|x| (x - bg[c]).abs()).collect();
            noise = noise.max(median(&mut d));
        }
    }
    (bg, (6 * noise + 8).clamp(12, 30))
}

/// Allarga (`grow`) o restringe una maschera di `r` punti in ogni direzione.
fn morph(m: &[bool], w: usize, h: usize, r: usize, grow: bool) -> Vec<bool> {
    // Un passaggio per riga e uno per colonna; fuori dall'immagine conta come
    // il bordo (una foto che tocca il bordo non si restringe da lì).
    let line = |get: &dyn Fn(usize) -> bool, n: usize, put: &mut dyn FnMut(usize)| {
        let mut last: Option<usize> = None;
        let mut near = vec![false; n];
        for (i, v) in near.iter_mut().enumerate() {
            if get(i) == grow {
                last = Some(i);
            }
            *v = last.is_some_and(|l| i - l <= r);
        }
        last = None;
        for i in (0..n).rev() {
            if get(i) == grow {
                last = Some(i);
            }
            if near[i] || last.is_some_and(|l| l - i <= r) {
                put(i);
            }
        }
    };
    let mut a = m.to_vec();
    for y in 0..h {
        let row = m[y * w..(y + 1) * w].to_vec();
        line(&|i| row[i], w, &mut |i| a[y * w + i] = grow);
    }
    let src = a.clone();
    for x in 0..w {
        line(&|i| src[i * w + x], h, &mut |i| a[i * w + x] = grow);
    }
    a
}

/// Riempie i buchi: quello che non si raggiunge dal bordo è foto.
fn fill_holes(m: &mut [bool], w: usize, h: usize) {
    let mut seen = vec![false; m.len()];
    let mut stack: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).collect();
    while let Some(i) = stack.pop() {
        if m[i] || std::mem::replace(&mut seen[i], true) {
            continue;
        }
        let (x, y) = (i % w, i / w);
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < w {
            stack.push(i + 1);
        }
        if y > 0 {
            stack.push(i - w);
        }
        if y + 1 < h {
            stack.push(i + w);
        }
    }
    m.iter_mut().zip(&seen).for_each(|(v, s)| *v = !s);
}

/// Rettangolo di area minima attorno ai punti (i lati seguono un lato
/// dell'inviluppo convesso).
fn min_area_rect(mut p: Vec<(f64, f64)>) -> Option<Photo> {
    p.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    p.dedup();
    if p.len() < 3 {
        return None;
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &(f64, f64)>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0.0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    let mut best: Option<(f64, Photo)> = None;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let ang = (b.1 - a.1).atan2(b.0 - a.0);
        let (s, c) = ang.sin_cos();
        let (mut u0, mut u1, mut v0, mut v1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for q in &hull {
            let (u, v) = (q.0 * c + q.1 * s, q.1 * c - q.0 * s);
            u0 = u0.min(u);
            u1 = u1.max(u);
            v0 = v0.min(v);
            v1 = v1.max(v);
        }
        let area = (u1 - u0) * (v1 - v0);
        if best.is_none_or(|(k, _)| area < k) {
            let (u, v) = ((u0 + u1) / 2.0, (v0 + v1) / 2.0);
            best = Some((area, Photo { cx: u * c - v * s, cy: u * s + v * c, w: u1 - u0, h: v1 - v0, angle: ang }));
        }
    }
    let mut r = best?.1;
    // Angolo tra -45° e 45°: la foto si raddrizza, non si gira.
    let q = std::f64::consts::FRAC_PI_2;
    let turns = (r.angle / q).round();
    r.angle -= turns * q;
    if turns as i64 % 2 != 0 {
        std::mem::swap(&mut r.w, &mut r.h);
    }
    Some(r)
}

/// Le foto sul vetro, in ordine di lettura (dall'alto, da sinistra).
pub fn find_photos(t: &Thumb) -> Vec<Photo> {
    let (w, h) = (t.w, t.h);
    if w < 16 || h < 16 {
        return vec![];
    }
    let mm = t.dpi / 25.4;
    let (bg, limit) = background(t);
    let mask: Vec<bool> = t.rgb.chunks_exact(3).map(|p| (0..3).any(|c| (i32::from(p[c]) - bg[c]).abs() > limit)).collect();
    // Chiude le zone chiare dentro le foto, poi toglie polvere, peli e i
    // ponti sottili tra foto vicine.
    let close = (mm * 0.8).round().max(1.0) as usize;
    let open = (mm * 1.5).round().max(1.0) as usize;
    let mut m = morph(&morph(&mask, w, h, close, true), w, h, close, false);
    fill_holes(&mut m, w, h);
    let m = morph(&morph(&m, w, h, open, false), w, h, open, true);

    let mut seen = vec![false; m.len()];
    let mut found: Vec<Photo> = Vec::new();
    for start in 0..m.len() {
        if !m[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut stack = vec![start];
        let mut area = 0usize;
        // Estremi di ogni riga: bastano per l'inviluppo.
        let mut rows: std::collections::BTreeMap<usize, (usize, usize)> = Default::default();
        while let Some(i) = stack.pop() {
            area += 1;
            let (x, y) = (i % w, i / w);
            let e = rows.entry(y).or_insert((x, x));
            *e = (e.0.min(x), e.1.max(x));
            let mut go = |j: usize| {
                if m[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                go(i - 1);
            }
            if x + 1 < w {
                go(i + 1);
            }
            if y > 0 {
                go(i - w);
            }
            if y + 1 < h {
                go(i + w);
            }
        }
        let pts: Vec<(f64, f64)> = rows.iter().flat_map(|(y, (a, b))| [(*a, *y), (*a, *y + 1), (*b + 1, *y), (*b + 1, *y + 1)]).map(|(x, y)| (x as f64, y as f64)).collect();
        let Some(mut r) = min_area_rect(pts) else { continue };
        // Forma strana (foto che si toccano, foglio strappato): niente
        // rotazione, il rettangolo dritto che contiene tutto.
        if (area as f64) < r.w * r.h * 0.75 {
            let (x0, x1) = rows.values().fold((usize::MAX, 0), |b, r| (b.0.min(r.0), b.1.max(r.1 + 1)));
            let (y0, y1) = (*rows.keys().next().unwrap_or(&0), *rows.keys().last().unwrap_or(&0) + 1);
            r = Photo { cx: (x0 + x1) as f64 / 2.0, cy: (y0 + y1) as f64 / 2.0, w: (x1 - x0) as f64, h: (y1 - y0) as f64, angle: 0.0 };
        }
        if r.angle.abs() < 0.15f64.to_radians() {
            r.angle = 0.0;
        }
        if r.w.min(r.h) >= MIN_SIDE_MM * mm && r.w * r.h >= MIN_AREA_MM2 * mm * mm {
            found.push(r);
        }
    }
    // Pezzi rimasti dentro una foto più grande.
    let all = found.clone();
    found.retain(|p| !all.iter().any(|o| o.w * o.h > p.w * p.h && o.contains(p.cx, p.cy)));
    found.sort_by(|a, b| (b.w * b.h).total_cmp(&(a.w * a.h)));
    found.truncate(MAX_PHOTOS);
    // Ordine di lettura: file di foto dall'alto, ognuna da sinistra.
    let mut out = Vec::new();
    while !found.is_empty() {
        let top = found.iter().min_by(|a, b| a.bounds().1.total_cmp(&b.bounds().1)).copied().expect("non vuoto");
        let (mut row, rest): (Vec<Photo>, Vec<Photo>) = found.into_iter().partition(|p| p.bounds().1 < top.cy);
        row.sort_by(|a, b| a.cx.total_cmp(&b.cx));
        out.extend(row);
        found = rest;
    }
    out
}

// ------------------------------------------------------------ lettura

type Reader = png::Reader<BufReader<File>>;

struct Info {
    w: usize,
    h: usize,
    /// Canali nel file (1 grigi, 2 grigi+alfa, 3 colori, 4 colori+alfa).
    ch: usize,
    /// Byte per canale: 1 o 2.
    depth: usize,
}

fn open(path: &Path) -> io::Result<(Reader, Info)> {
    let mut d = png::Decoder::new_with_limits(BufReader::with_capacity(1 << 18, File::open(path)?), png::Limits { bytes: 1 << 30 });
    d.set_transformations(png::Transformations::EXPAND);
    let r = d.read_info().map_err(io::Error::other)?;
    let (color, depth) = r.output_color_type();
    let i = Info { w: r.info().width as usize, h: r.info().height as usize, ch: color.samples(), depth: if depth == png::BitDepth::Sixteen { 2 } else { 1 } };
    if r.info().interlaced || i.w == 0 || i.h == 0 {
        return Err(io::Error::other("PNG?"));
    }
    Ok((r, i))
}

fn next_row(r: &mut Reader) -> io::Result<&[u8]> {
    match r.next_row().map_err(io::Error::other)? {
        Some(row) => Ok(row.data()),
        None => Err(io::ErrorKind::UnexpectedEof.into()),
    }
}

/// Copia piccola della scansione, leggendola a righe.
fn thumbnail(path: &Path, dpi: u32) -> io::Result<Thumb> {
    let (mut r, i) = open(path)?;
    let k = (dpi as usize / 100).max(1);
    let (w, h) = (i.w / k, i.h / k);
    let step = i.ch * i.depth;
    let color = i.ch >= 3;
    let mut rgb = Vec::with_capacity(w * h * 3);
    let mut acc = vec![0u32; w * 3];
    for y in 0..h * k {
        let row = next_row(&mut r)?;
        for (x, px) in row.chunks_exact(step).take(w * k).enumerate() {
            let a = x / k * 3;
            for c in 0..3 {
                // A 16 bit basta il byte alto (in PNG viene per primo).
                acc[a + c] += u32::from(px[if color { c * i.depth } else { 0 }]);
            }
        }
        if y % k == k - 1 {
            rgb.extend(acc.iter().map(|v| (v / (k * k) as u32) as u8));
            acc.fill(0);
        }
    }
    Ok(Thumb { w, h, rgb, dpi: f64::from(dpi) / k as f64 })
}

// ------------------------------------------------------------ ritaglio

/// Un ritaglio pronto da scrivere, prodotto a righe.
struct Crop {
    /// Righe della scansione che contengono la foto.
    px: Vec<u8>,
    pw: usize,
    ph: usize,
    /// Canali in uscita (1 o 3) e byte per canale.
    ch: usize,
    depth: usize,
    w: usize,
    h: usize,
    /// Primo punto e passo (per colonna e per riga) nel pezzo letto.
    origin: (f64, f64),
    dir: (f64, f64),
}

impl Crop {
    /// `p` in pixel della scansione intera.
    fn read(path: &Path, p: &Photo) -> io::Result<Crop> {
        let (mut r, i) = open(path)?;
        let (bx0, by0, bx1, by1) = p.bounds();
        let clamp = |v: f64, max: usize| v.clamp(0.0, max as f64) as usize;
        let (x0, y0) = (clamp(bx0.floor() - 1.0, i.w), clamp(by0.floor() - 1.0, i.h));
        let (x1, y1) = (clamp(bx1.ceil() + 1.0, i.w), clamp(by1.ceil() + 1.0, i.h));
        if x1 <= x0 || y1 <= y0 {
            return Err(io::Error::other("ritaglio vuoto"));
        }
        let ch = if i.ch >= 3 { 3 } else { 1 };
        let (step, keep) = (i.ch * i.depth, ch * i.depth);
        let mut px = Vec::with_capacity((x1 - x0) * (y1 - y0) * keep);
        for y in 0..y1 {
            let row = next_row(&mut r)?;
            if y >= y0 {
                if step == keep {
                    px.extend_from_slice(&row[x0 * step..x1 * step]);
                } else {
                    row[x0 * step..x1 * step].chunks_exact(step).for_each(|c| px.extend_from_slice(&c[..keep]));
                }
            }
        }
        let (w, h) = ((p.w.round() as usize).max(1), (p.h.round() as usize).max(1));
        let (s, c) = p.angle.sin_cos();
        // Centro del primo punto in uscita, nel sistema del pezzo letto.
        let (u, v) = (0.5 - w as f64 / 2.0, 0.5 - h as f64 / 2.0);
        let mut origin = (p.cx + u * c - v * s - 0.5 - x0 as f64, p.cy + u * s + v * c - 0.5 - y0 as f64);
        if p.angle == 0.0 {
            // Dritta: i punti si copiano così come sono.
            origin = (origin.0.round(), origin.1.round());
        }
        Ok(Crop { px, pw: x1 - x0, ph: y1 - y0, ch, depth: i.depth, w, h, origin, dir: (c, s) })
    }

    /// Riga `y` della foto raddrizzata.
    fn row(&self, y: usize, out: &mut Vec<u8>) {
        out.clear();
        let (c, s) = self.dir;
        let (sx, sy) = (self.origin.0 - y as f64 * s, self.origin.1 + y as f64 * c);
        let at = |x: usize, y: usize, k: usize| {
            let i = (y * self.pw + x) * self.ch * self.depth + k * self.depth;
            if self.depth == 2 { f64::from(u16::from_be_bytes([self.px[i], self.px[i + 1]])) } else { f64::from(self.px[i]) }
        };
        for x in 0..self.w {
            let fx = (sx + x as f64 * c).clamp(0.0, (self.pw - 1) as f64);
            let fy = (sy + x as f64 * s).clamp(0.0, (self.ph - 1) as f64);
            let (x0, y0) = (fx as usize, fy as usize);
            let (dx, dy) = (fx - x0 as f64, fy - y0 as f64);
            let (x1, y1) = ((x0 + 1).min(self.pw - 1), (y0 + 1).min(self.ph - 1));
            for k in 0..self.ch {
                let v = if dx == 0.0 && dy == 0.0 {
                    at(x0, y0, k)
                } else {
                    (at(x0, y0, k) * (1.0 - dx) + at(x1, y0, k) * dx) * (1.0 - dy) + (at(x0, y1, k) * (1.0 - dx) + at(x1, y1, k) * dx) * dy
                };
                if self.depth == 2 {
                    out.extend(((v + 0.5) as u16).to_be_bytes());
                } else {
                    out.push((v + 0.5) as u8);
                }
            }
        }
    }

    fn jpeg(&self, dpi: u32) -> io::Result<Vec<u8>> {
        let (w, h) = (u16::try_from(self.w), u16::try_from(self.h));
        let (Ok(w), Ok(h)) = (w, h) else { return Err(io::Error::other(lanusb_core::tr!("foto troppo grande per il JPEG: usa TIFF o PNG", "photo too large for JPEG: use TIFF or PNG"))) };
        let mut all = Vec::with_capacity(self.w * self.h * self.ch);
        let mut row = Vec::new();
        for y in 0..self.h {
            self.row(y, &mut row);
            // Il JPEG è a 8 bit: dei 16 resta il byte alto.
            all.extend(row.iter().step_by(self.depth));
        }
        let mut out = Vec::new();
        let mut e = jpeg_encoder::Encoder::new(&mut out, 95);
        let d = dpi.min(65535) as u16;
        e.set_density(jpeg_encoder::Density::Inch { x: d, y: d });
        e.encode(&all, w, h, if self.ch == 3 { jpeg_encoder::ColorType::Rgb } else { jpeg_encoder::ColorType::Luma }).map_err(io::Error::other)?;
        Ok(out)
    }

    fn write_png(&self, path: &Path, dpi: u32) -> io::Result<()> {
        let mut e = png::Encoder::new(BufWriter::new(File::create(path)?), self.w as u32, self.h as u32);
        e.set_color(if self.ch == 3 { png::ColorType::Rgb } else { png::ColorType::Grayscale });
        e.set_depth(if self.depth == 2 { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
        e.set_compression(png::Compression::Fast);
        let ppm = (f64::from(dpi) / 0.0254).round() as u32;
        e.set_pixel_dims(Some(png::PixelDimensions { xppu: ppm, yppu: ppm, unit: png::Unit::Meter }));
        let mut w = e.write_header().map_err(io::Error::other)?;
        let mut s = w.stream_writer().map_err(io::Error::other)?;
        let mut row = Vec::new();
        for y in 0..self.h {
            self.row(y, &mut row);
            s.write_all(&row)?;
        }
        s.finish().map_err(io::Error::other)
    }

    /// TIFF non compresso, a una striscia sola.
    fn write_tiff(&self, path: &Path, dpi: u32) -> io::Result<()> {
        let data = u32::try_from(self.w * self.h * self.ch * self.depth).ok().filter(|n| *n < u32::MAX - 1024).ok_or_else(|| io::Error::other("TIFF > 4 GB"))?;
        let bits = 8 * self.depth as u32;
        // «MM»: come i campioni a 16 bit del PNG, prima il byte alto.
        const ENTRIES: u16 = 12;
        let extra = 8 + 2 + u32::from(ENTRIES) * 12 + 4;
        let start = extra + 6 + 16;
        let (short, long, ratio) = (3u16, 4u16, 5u16);
        let mut b: Vec<u8> = b"MM\0*\0\0\0\x08".to_vec();
        b.extend(ENTRIES.to_be_bytes());
        let mut put = |tag: u16, kind: u16, n: u32, v: u32| {
            b.extend(tag.to_be_bytes());
            b.extend(kind.to_be_bytes());
            b.extend(n.to_be_bytes());
            // Un valore SHORT occupa i primi due byte dei quattro.
            b.extend(if kind == 3 && n == 1 { v << 16 } else { v }.to_be_bytes());
        };
        put(256, long, 1, self.w as u32);
        put(257, long, 1, self.h as u32);
        put(258, short, self.ch as u32, if self.ch == 3 { extra } else { bits });
        put(259, short, 1, 1);
        put(262, short, 1, if self.ch == 3 { 2 } else { 1 });
        put(273, long, 1, start);
        put(277, short, 1, self.ch as u32);
        put(278, long, 1, self.h as u32);
        put(279, long, 1, data);
        put(282, ratio, 1, extra + 6);
        put(283, ratio, 1, extra + 14);
        put(296, short, 1, 2);
        b.extend(0u32.to_be_bytes());
        for _ in 0..3 {
            b.extend((bits as u16).to_be_bytes());
        }
        for v in [dpi, 1, dpi, 1] {
            b.extend(v.to_be_bytes());
        }
        debug_assert_eq!(b.len(), start as usize);
        let mut f = BufWriter::new(File::create(path)?);
        f.write_all(&b)?;
        let mut row = Vec::new();
        for y in 0..self.h {
            self.row(y, &mut row);
            f.write_all(&row)?;
        }
        f.flush()
    }
}

/// Separa le foto della scansione `src` (PNG a `dpi`) in file `stem-N` nella
/// cartella `dir`. Se non si trova nessuna foto resta la scansione intera.
/// In PDF: un solo documento, una foto per pagina.
pub fn split(src: &Path, dpi: u32, format: ScanFormat, dir: &Path, stem: &str) -> io::Result<(Vec<PathBuf>, usize)> {
    let t = thumbnail(src, dpi)?;
    let k = f64::from(dpi) / t.dpi;
    // Mezzo punto della copia piccola in meno per lato: via l'orlo di fondo.
    let trim = 0.2 / 25.4 * f64::from(dpi);
    let mut photos: Vec<Photo> =
        find_photos(&t).into_iter().map(|p| Photo { cx: p.cx * k, cy: p.cy * k, w: p.w * k - 2.0 * trim, h: p.h * k - 2.0 * trim, angle: p.angle }).collect();
    let found = photos.len();
    if photos.is_empty() {
        let (_, i) = open(src)?;
        photos.push(Photo { cx: i.w as f64 / 2.0, cy: i.h as f64 / 2.0, w: i.w as f64, h: i.h as f64, angle: 0.0 });
    }
    let mut files = Vec::new();
    let mut pages = Vec::new();
    for (n, p) in photos.iter().enumerate() {
        let c = Crop::read(src, p)?;
        let path = dir.join(format!("{stem}-{}.{}", n + 1, format.ext()));
        match format {
            ScanFormat::Pdf => {
                pages.push(c.jpeg(dpi)?);
                continue;
            }
            ScanFormat::Jpeg => std::fs::write(&path, c.jpeg(dpi)?)?,
            ScanFormat::Png => c.write_png(&path, dpi)?,
            ScanFormat::Tiff => c.write_tiff(&path, dpi)?,
        }
        files.push(path);
    }
    if format == ScanFormat::Pdf {
        let path = dir.join(format!("{stem}.pdf"));
        std::fs::write(&path, pdf::from_jpegs(&pages, dpi).ok_or_else(|| io::Error::other("PDF?"))?)?;
        files.push(path);
    }
    Ok((files, found))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vetro finto: fondo con un po' di rumore e foto (rettangoli ruotati con
    /// un disegno a colori), in millimetri e gradi.
    fn glass(path: &Path, dpi: u32, bg: u8, deep: bool, photos: &[(f64, f64, f64, f64, f64)]) {
        let mm = f64::from(dpi) / 25.4;
        let (w, h) = ((210.0 * mm) as u32, (297.0 * mm) as u32);
        let list: Vec<Photo> = photos.iter().map(|p| Photo { cx: p.0 * mm, cy: p.1 * mm, w: p.2 * mm, h: p.3 * mm, angle: p.4.to_radians() }).collect();
        let mut e = png::Encoder::new(BufWriter::new(File::create(path).unwrap()), w, h);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(if deep { png::BitDepth::Sixteen } else { png::BitDepth::Eight });
        e.set_compression(png::Compression::Fast);
        let mut wr = e.write_header().unwrap();
        let mut s = wr.stream_writer().unwrap();
        let mut rnd = 12345u32;
        for y in 0..h {
            let mut row = Vec::new();
            for x in 0..w {
                rnd = rnd.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (rnd >> 24) as i32 % 5 - 2;
                let (fx, fy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
                let c = match list.iter().position(|p| p.contains(fx, fy)) {
                    Some(i) => {
                        let p = &list[i];
                        let (sn, cs) = p.angle.sin_cos();
                        let u = ((fx - p.cx) * cs + (fy - p.cy) * sn) / p.w + 0.5;
                        let v = ((fy - p.cy) * cs - (fx - p.cx) * sn) / p.h + 0.5;
                        // Angolo in alto a sinistra rosso: si vede se è dritta.
                        if u < 0.2 && v < 0.2 { [200, 20, 20] } else { [(40.0 + 120.0 * u) as i32, (150.0 - 100.0 * v) as i32, 60 + 30 * i as i32] }
                    }
                    None => [i32::from(bg); 3],
                };
                for v in c {
                    let v = (v + n).clamp(0, 255) as u8;
                    row.push(v);
                    if deep {
                        row.push(v);
                    }
                }
            }
            s.write_all(&row).unwrap();
        }
        s.finish().unwrap();
    }

    const FOUR: &[(f64, f64, f64, f64, f64)] = &[(55.0, 80.0, 90.0, 130.0, 2.5), (155.0, 85.0, 89.0, 127.0, -4.0), (60.0, 215.0, 100.0, 70.0, 0.0), (160.0, 200.0, 35.0, 45.0, 12.0)];

    #[test]
    fn finds_straightens_and_orders_four_photos() {
        let d = tempfile::tempdir().unwrap();
        for bg in [246u8, 20] {
            let src = d.path().join("vetro.png");
            glass(&src, 150, bg, false, FOUR);
            let found = find_photos(&thumbnail(&src, 150).unwrap());
            assert_eq!(found.len(), 4, "fondo {bg}: {found:?}");
            let mm = 150.0 / 25.4;
            for (p, want) in found.iter().zip(FOUR) {
                assert!((p.cx / mm - want.0).abs() < 0.6 && (p.cy / mm - want.1).abs() < 0.6, "{p:?} {want:?}");
                assert!((p.w / mm - want.2).abs() < 1.0 && (p.h / mm - want.3).abs() < 1.0, "{p:?} {want:?}");
                assert!((p.angle.to_degrees() - want.4).abs() < 0.35, "{p:?} {want:?}");
            }
        }
    }

    #[test]
    fn writes_every_format() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("vetro.png");
        glass(&src, 150, 245, false, FOUR);
        let (f, n) = split(&src, 150, ScanFormat::Png, d.path(), "p").unwrap();
        assert_eq!((f.len(), n), (4, 4));
        for (file, want) in f.iter().zip(FOUR) {
            let (mut r, i) = open(file).unwrap();
            assert!((i.w as f64 / 150.0 * 25.4 - want.2).abs() < 1.5 && (i.h as f64 / 150.0 * 25.4 - want.3).abs() < 1.5);
            // Dritta: l'angolo in alto a sinistra è rosso, niente fondo.
            let row = next_row(&mut r).unwrap();
            for px in [&row[9..12], &row[i.w / 8 * 3..i.w / 8 * 3 + 3]] {
                assert!(px[0] > 180 && px[1] < 60, "{px:?}");
            }
            assert!(row.chunks_exact(3).all(|p| p[1] < 200), "resta del fondo in {}", file.display());
        }
        let (f, _) = split(&src, 150, ScanFormat::Jpeg, d.path(), "j").unwrap();
        assert_eq!(pdf::jpeg_info(&std::fs::read(&f[2]).unwrap()).unwrap().2, 3);
        let (f, n) = split(&src, 150, ScanFormat::Pdf, d.path(), "d").unwrap();
        assert_eq!((f.len(), n), (1, 4));
        assert!(String::from_utf8_lossy(&std::fs::read(&f[0]).unwrap()).contains("/Count 4"));
        let (f, _) = split(&src, 150, ScanFormat::Tiff, d.path(), "t").unwrap();
        let t = std::fs::read(&f[3]).unwrap();
        assert!(t.starts_with(b"MM\0*"));
    }

    #[test]
    fn keeps_16_bits_and_the_whole_scan_when_empty() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("v16.png");
        glass(&src, 100, 240, true, &FOUR[..1]);
        let (f, n) = split(&src, 100, ScanFormat::Png, d.path(), "p").unwrap();
        assert_eq!((f.len(), n), (1, 1));
        assert_eq!(open(&f[0]).unwrap().1.depth, 2);
        glass(&src, 100, 240, false, &[]);
        let (f, n) = split(&src, 100, ScanFormat::Jpeg, d.path(), "v").unwrap();
        assert_eq!((f.len(), n), (1, 0));
        assert_eq!(pdf::jpeg_info(&std::fs::read(&f[0]).unwrap()), Some((826, 1169, 3)));
    }

    #[test]
    fn dust_is_not_a_photo_and_a_gap_is_enough() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("v.png");
        // Granelli da 3 mm e due foto a 5 mm l'una dall'altra.
        glass(&src, 100, 248, false, &[(20.0, 20.0, 3.0, 3.0, 0.0), (190.0, 280.0, 2.0, 9.0, 30.0), (60.0, 100.0, 60.0, 90.0, 0.0), (125.0, 100.0, 60.0, 90.0, 0.0)]);
        assert_eq!(find_photos(&thumbnail(&src, 100).unwrap()).len(), 2);
    }

    /// A4 a 1200 dpi (420 MB di punti) con quattro foto: tempo e memoria.
    /// `cargo test --release --lib photos -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn big_scan_stays_small_in_memory() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("v.png");
        glass(&src, 1200, 245, false, FOUR);
        let t = std::time::Instant::now();
        let (f, n) = split(&src, 1200, ScanFormat::Tiff, d.path(), "p").unwrap();
        assert_eq!((f.len(), n), (4, 4));
        let mem = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        println!("{:.1} s, {}", t.elapsed().as_secs_f32(), mem.lines().find(|l| l.starts_with("VmHWM")).unwrap_or("?"));
    }
}
