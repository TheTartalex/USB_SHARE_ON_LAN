//! **Miniature** per la galleria di schede e dischi condivisi (0.4.4).
//!
//! Il server può essere un PC molto modesto: si usa prima la miniatura che
//! la fotocamera ha già messo nel file (pochi KB letti, nessun calcolo).
//! Solo per le foto che si guardano davvero, o che non ce l'hanno, si
//! decodifica l'immagine già ridotta. Dai negativi digitali si prende
//! l'anteprima JPEG che contengono: si vedono senza programmi appositi.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// Lato lungo delle miniature nitide.
const SIDE: usize = 480;
/// Lato lungo per lo schermo di un tablet.
const SCREEN: usize = 2048;
/// Anteprima più grande che si accetta da un negativo digitale.
const MAX_EMBED: u64 = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// Quella già nel file, se c'è.
    Quick,
    /// Nitida, `SIDE` pixel.
    Sharp,
    /// L'anteprima intera di un negativo digitale.
    Full,
    /// Per lo schermo di un tablet, `SCREEN` pixel.
    Screen,
    /// Tutti i pixel.
    Whole,
}

fn ext(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn is_raw(e: &str) -> bool {
    matches!(e, "cr2" | "nef" | "nrw" | "arw" | "sr2" | "dng" | "pef" | "srw" | "orf" | "rw2" | "raf" | "gpr" | "3fr" | "iiq" | "rwl")
}

/// Si sa farne un'anteprima?
pub fn can(p: &Path) -> bool {
    let e = ext(p);
    is_raw(&e) || matches!(e.as_str(), "jpg" | "jpeg" | "jpe" | "png")
}

/// Un negativo digitale?
pub fn raw(p: &Path) -> bool {
    is_raw(&ext(p))
}

/// JPEG da mostrare per `path`, già con l'orientamento giusto.
pub fn make(path: &Path, want: Want) -> Option<Vec<u8>> {
    let e = ext(path);
    let mut f = File::open(path).ok()?;
    if is_raw(&e) {
        let (o, mut list) = embedded(&mut f)?;
        list.sort_by_key(|x| x.1);
        let pick = match want {
            Want::Quick => list.iter().find(|x| x.1 > 2000),
            // La più piccola che basta: le anteprime medie pesano 100–800 KB.
            Want::Sharp => list.iter().find(|x| x.1 > 60_000).or(list.last()),
            Want::Full | Want::Screen | Want::Whole => list.last(),
        }?;
        let jpg = read_at(&mut f, pick.0, pick.1)?;
        // Alcuni negativi hanno lì dentro i dati grezzi (JPEG senza perdita).
        return match want {
            Want::Sharp if jpg.len() > 60_000 => shrink(&jpg, SIDE).map(|j| oriented(j, o)),
            Want::Screen if jpg.len() > 1_500_000 => shrink(&jpg, SCREEN).map(|j| oriented(j, o)),
            _ => jpeg_decoder::Decoder::new(&jpg[..]).read_info().ok().map(|_| oriented(jpg, o)),
        };
    }
    match e.as_str() {
        "jpg" | "jpeg" | "jpe" => {
            let mut head = vec![0; 128 << 10];
            let n = read_some(&mut f, &mut head);
            head.truncate(n);
            let (o, small) = jpeg_exif(&head);
            if want == Want::Quick {
                if let Some(s) = small {
                    return Some(oriented(s, o));
                }
            }
            let len = f.metadata().ok()?.len();
            if len > MAX_EMBED {
                return None;
            }
            f.seek(SeekFrom::Start(0)).ok()?;
            let mut all = Vec::with_capacity(len as usize);
            f.read_to_end(&mut all).ok()?;
            shrink(&all, if want == Want::Screen { SCREEN } else { SIDE }).map(|j| oriented(j, o))
        }
        "png" => {
            let mut d = png::Decoder::new_with_limits(std::io::BufReader::new(f), png::Limits { bytes: 256 << 20 });
            d.set_transformations(png::Transformations::normalize_to_color8());
            let mut r = d.read_info().ok()?;
            let size = r.output_buffer_size()?;
            if size > 256 << 20 {
                return None;
            }
            let mut b = vec![0; size];
            let i = r.next_frame(&mut b).ok()?;
            let ch = i.color_type.samples();
            let rgb: Vec<u8> = b[..i.buffer_size()]
                .chunks_exact(ch)
                .flat_map(|p| {
                    // Trasparente: su bianco, come verrebbe stampata.
                    let a = if ch % 2 == 0 { u16::from(p[ch - 1]) } else { 255 };
                    let m = move |v: u8| ((u16::from(v) * a + 255 * (255 - a)) / 255) as u8;
                    if ch < 3 { [m(p[0]); 3] } else { [m(p[0]), m(p[1]), m(p[2])] }
                })
                .collect();
            encode(&rgb, i.width as usize, i.height as usize, 3, match want { Want::Screen => SCREEN, Want::Whole => usize::from(u16::MAX), _ => SIDE })
        }
        _ => None,
    }
}

/// La miniatura come risposta: `level` 0 = subito, 1 = nitida, 2 = intera, 3 = per lo schermo.
/// 404 se il file non ne ha e non si sa leggere: chi guarda mostra l'icona.
pub async fn serve(path: std::path::PathBuf, level: u8) -> axum::response::Response {
    serve_with(path, level, None).await
}

/// Come [`serve`], con una scritta sopra: `mark` è il file PNG della filigrana.
/// Se la filigrana non si legge la foto non esce: meglio niente che senza.
pub async fn serve_with(path: std::path::PathBuf, level: u8, mark: Option<std::path::PathBuf>) -> axum::response::Response {
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    // Poche per volta: il server può avere altro da fare.
    static HEAVY: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let want = match level {
        0 => Want::Quick,
        1 => Want::Sharp,
        3 => Want::Screen,
        _ => Want::Full,
    };
    let _turn = HEAVY.acquire().await;
    let work = move || match mark {
        None => make(&path, want),
        Some(m) => Mark::open(&std::fs::read(m).ok()?)?.over(&make(&path, want)?),
    };
    match tokio::task::spawn_blocking(work).await {
        // L'indirizzo porta la data del file: si può tenere a lungo.
        Ok(Some(j)) => ([(header::CONTENT_TYPE, "image/jpeg"), (header::CACHE_CONTROL, "private, max-age=604800, immutable")], j).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Il nome del file con davanti la sua cartella: due cartelle hanno spesso
/// gli stessi numeri.
pub fn tag(path: &Path) -> Option<String> {
    Some(format!("{:08x}-{}", crc32fast::hash(path.parent()?.to_string_lossy().as_bytes()), path.file_name()?.to_string_lossy()))
}

fn kept_at(path: &Path, level: u8, mark: bool, dir: &Path) -> Option<std::path::PathBuf> {
    Some(dir.join(format!("{}.{level}{}.jpg", tag(path)?, if mark { "m" } else { "" })))
}

/// L'anteprima già fatta, senza guardare la foto.
pub fn kept(path: &Path, level: u8, mark: bool, dir: &Path) -> Option<Vec<u8>> {
    std::fs::read(kept_at(path, level, mark, dir)?).ok()
}

/// Le anteprime che si stanno facendo adesso: chi chiede la stessa aspetta
/// quella, invece di rifarla.
static MAKING: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
static MADE: std::sync::Condvar = std::sync::Condvar::new();

struct Making(std::path::PathBuf);

impl Making {
    fn begin(at: &Path) -> Self {
        let g = MAKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut g = MADE.wait_while(g, |v| v.iter().any(|p| p == at)).unwrap_or_else(std::sync::PoisonError::into_inner);
        g.push(at.to_path_buf());
        Self(at.to_path_buf())
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        MAKING.lock().unwrap_or_else(std::sync::PoisonError::into_inner).retain(|p| *p != self.0);
        MADE.notify_all();
    }
}

/// Come [`make`], tenendo il risultato in `dir`. Si rifà se la foto o la
/// scritta `mark` sono più nuove.
pub fn cached(path: &Path, level: u8, mark: Option<&Path>, dir: &Path) -> Option<Vec<u8>> {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let at = kept_at(path, level, mark.is_some(), dir)?;
    let source = time(path)?.max(mark.and_then(time).unwrap_or(std::time::UNIX_EPOCH));
    let ready = || time(&at).filter(|t| *t >= source).and_then(|_| std::fs::read(&at).ok());
    if let Some(b) = ready() {
        return Some(b);
    }
    let _mine = Making::begin(&at);
    if let Some(b) = ready() {
        return Some(b);
    }
    let j = make(path, if level == 3 { Want::Screen } else { Want::Sharp })?;
    let j = match mark {
        None => j,
        Some(m) => Mark::open(&std::fs::read(m).ok()?)?.over(&j)?,
    };
    // Senza spazio si va avanti lo stesso, solo più piano.
    let _ = std::fs::create_dir_all(dir).and_then(|()| lanusb_core::fsutil::write_atomic(&at, &j));
    Some(j)
}

/// Da dove viene il pixel (`x`, `y`) della foto dritta, per ognuno degli otto
/// versi EXIF; `sw` e `sh` sono le misure del file.
pub fn upright(o: u8, sw: usize, sh: usize, x: usize, y: usize) -> (usize, usize) {
    match o {
        2 => (sw - 1 - x, y),
        3 => (sw - 1 - x, sh - 1 - y),
        4 => (x, sh - 1 - y),
        5 => (y, x),
        6 => (y, sh - 1 - x),
        7 => (sw - 1 - y, sh - 1 - x),
        8 => (sw - 1 - y, x),
        _ => (x, y),
    }
}

/// La foto intera come JPEG: quello che è, l'anteprima più grande di un
/// negativo digitale, un PNG convertito.
pub fn whole(path: &Path) -> Option<Vec<u8>> {
    let e = path.extension()?.to_string_lossy().to_lowercase();
    if matches!(e.as_str(), "jpg" | "jpeg" | "jpe") {
        return std::fs::metadata(path).ok().filter(|m| m.len() <= 200 << 20).and_then(|_| std::fs::read(path).ok());
    }
    make(path, Want::Whole)
}

/// Filigrana: un riquadro trasparente ripetuto su tutta la foto. Il disegno è
/// pensato per una foto di `SCREEN` pixel di lato e si riduce con lei.
pub struct Mark {
    w: usize,
    h: usize,
    /// Colore già moltiplicato per l'opacità.
    px: Vec<[u8; 4]>,
}

impl Mark {
    /// `None` se non è un PNG con trasparenza, o è fuori misura.
    pub fn open(b: &[u8]) -> Option<Self> {
        let mut r = png::Decoder::new_with_limits(std::io::Cursor::new(b), png::Limits { bytes: 32 << 20 }).read_info().ok()?;
        let i = r.info();
        let (w, h) = (i.width as usize, i.height as usize);
        if i.color_type != png::ColorType::Rgba || i.bit_depth != png::BitDepth::Eight || !(16..=2048).contains(&w) || !(16..=2048).contains(&h) {
            return None;
        }
        let mut b = vec![0; r.output_buffer_size()?];
        r.next_frame(&mut b).ok()?;
        let m = |v: u8, a: u8| (u16::from(v) * u16::from(a) / 255) as u8;
        let px = b.chunks_exact(4).map(|p| [m(p[0], p[3]), m(p[1], p[3]), m(p[2], p[3]), p[3]]).collect();
        Some(Self { w, h, px })
    }

    /// La foto, girata nel verso giusto, con la filigrana sopra.
    fn over(&self, jpg: &[u8]) -> Option<Vec<u8>> {
        let mut d = jpeg_decoder::Decoder::new(jpg);
        d.set_max_decoding_buffer_size(100 << 20);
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
        // Il riquadro, ridotto quanto la foto.
        let k = (w.max(h) as f64 / SCREEN as f64).min(1.0);
        let (mw, mh) = (((self.w as f64 * k) as usize).max(1), ((self.h as f64 * k) as usize).max(1));
        let mut tile = Vec::with_capacity(mw * mh);
        for y in 0..mh {
            let (y0, y1) = (y * self.h / mh, ((y + 1) * self.h / mh).max(y * self.h / mh + 1));
            for x in 0..mw {
                let (x0, x1) = (x * self.w / mw, ((x + 1) * self.w / mw).max(x * self.w / mw + 1));
                let n = ((y1 - y0) * (x1 - x0)) as u32;
                let mut sum = [0u32; 4];
                for p in (y0..y1).flat_map(|yy| &self.px[yy * self.w + x0..yy * self.w + x1]) {
                    (0..4).for_each(|c| sum[c] += u32::from(p[c]));
                }
                tile.push(sum.map(|v| v / n));
            }
        }
        let mut out = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = upright(o, sw, sh, x, y);
                let at = (sy * sw + sx) * ch;
                let m = tile[(y % mh) * mw + x % mw];
                for c in 0..3 {
                    let v = u32::from(px[at + if ch == 1 { 0 } else { c }]);
                    out.push((v * (255 - m[3]) / 255 + m[c]).min(255) as u8);
                }
            }
        }
        let mut v = Vec::new();
        jpeg_encoder::Encoder::new(&mut v, 80).encode(&out, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).ok()?;
        Some(v)
    }
}

fn read_some(f: &mut File, b: &mut [u8]) -> usize {
    let mut n = 0;
    while n < b.len() {
        match f.read(&mut b[n..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => n += k,
        }
    }
    n
}

fn read_at(f: &mut File, off: u64, len: u64) -> Option<Vec<u8>> {
    if len > MAX_EMBED {
        return None;
    }
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut v = vec![0; len as usize];
    f.read_exact(&mut v).ok()?;
    Some(v)
}

/// JPEG → JPEG piccolo, decodificando solo quello che serve.
fn shrink(jpg: &[u8], to: usize) -> Option<Vec<u8>> {
    let mut d = jpeg_decoder::Decoder::new(jpg);
    d.set_max_decoding_buffer_size(400 << 20);
    d.read_info().ok()?;
    let i = d.info()?;
    let side = usize::from(i.width.max(i.height));
    if let Some(k) = [8usize, 4, 2].into_iter().find(|k| side / k >= to) {
        d.scale((usize::from(i.width) / k) as u16, (usize::from(i.height) / k) as u16).ok()?;
    }
    let px = d.decode().ok()?;
    let i = d.info()?;
    let ch = match i.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => 3,
        jpeg_decoder::PixelFormat::L8 => 1,
        _ => return None,
    };
    encode(&px, usize::from(i.width), usize::from(i.height), ch, to)
}

/// Quali pixel di partenza coprono ognuno dei `t` di arrivo, e quanto pesano
/// (in 4096-esimi): anche una riduzione piccola resta liscia.
fn cover(n: usize, t: usize) -> Vec<(usize, Vec<u32>)> {
    let k = n as f64 / t as f64;
    (0..t)
        .map(|i| {
            let (a, b) = (i as f64 * k, ((i + 1) as f64 * k).min(n as f64));
            let (first, last) = ((a as usize).min(n - 1), (b.ceil() as usize).clamp(1, n));
            let last = last.max(first + 1);
            let mut w: Vec<u32> = (first..last).map(|p| ((b.min((p + 1) as f64) - a.max(p as f64)).max(0.0) / k * 4096.0).round() as u32).collect();
            // Gli arrotondamenti al pixel più pesante: la somma è sempre 4096.
            let rest = 4096 - i64::from(w.iter().sum::<u32>());
            if let Some(m) = w.iter_mut().max() {
                *m = (i64::from(*m) + rest).max(0) as u32;
            }
            (first, w)
        })
        .collect()
}

/// Riduce facendo la media pesata dei pixel e comprime.
pub(crate) fn encode(px: &[u8], w: usize, h: usize, ch: usize, to: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || px.len() < w * h * ch {
        return None;
    }
    let k = (to as f64 / w.max(h) as f64).min(1.0);
    let (tw, th) = (((w as f64 * k).round() as usize).max(1), ((h as f64 * k).round() as usize).max(1));
    let (cols, rows) = (cover(w, tw), cover(h, th));
    // Una riga di partenza alla volta, già ridotta in larghezza.
    let row = |y: usize| -> Vec<u32> {
        let line = &px[y * w * ch..(y + 1) * w * ch];
        cols.iter()
            .flat_map(|(x, ww)| (0..3).map(move |c| (x, ww, if ch == 1 { 0 } else { c })))
            .map(|(x, ww, c)| ww.iter().enumerate().map(|(i, m)| m * u32::from(line[(x + i) * ch + c])).sum::<u32>() >> 4)
            .collect()
    };
    let mut out = Vec::with_capacity(tw * th * 3);
    let mut last: Option<(usize, Vec<u32>)> = None;
    for (y, ww) in &rows {
        let mut sum = vec![0u64; tw * 3];
        for (i, m) in ww.iter().enumerate() {
            // La riga a cavallo serve anche a quella dopo.
            let r = match last.take() {
                Some((n, r)) if n == y + i => r,
                _ => row(y + i),
            };
            for (a, b) in sum.iter_mut().zip(&r) {
                *a += u64::from(*m) * u64::from(*b);
            }
            last = Some((y + i, r));
        }
        out.extend(sum.iter().map(|v| ((v + (1 << 19)) >> 20).min(255) as u8));
    }
    let mut jpg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpg, match to { t if t > SCREEN => 96, t if t > SIDE => 90, _ => 82 }).encode(&out, tw as u16, th as u16, jpeg_encoder::ColorType::Rgb).ok()?;
    Some(jpg)
}

/// Segna nel JPEG da che parte sta il sopra: il browser lo gira da solo.
fn oriented(jpg: Vec<u8>, o: u8) -> Vec<u8> {
    if o <= 1 || !jpg.starts_with(&[0xFF, 0xD8]) || crate::photo_prep::orientation(&jpg) == o {
        return jpg;
    }
    let mut v = Vec::with_capacity(jpg.len() + 40);
    v.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1, 0, 34]);
    v.extend_from_slice(b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0");
    v.extend_from_slice(&[o, 0, 0, 0, 0, 0, 0]);
    v.extend_from_slice(&jpg[2..]);
    v
}

/// Orientamento e miniatura scritti dalla fotocamera in un JPEG.
fn jpeg_exif(b: &[u8]) -> (u8, Option<Vec<u8>>) {
    let o = crate::photo_prep::orientation(b);
    let mut i = 2;
    while i + 4 <= b.len() && b[i] == 0xFF && b[i + 1] != 0xDA {
        let len = usize::from(b[i + 2]) << 8 | usize::from(b[i + 3]);
        let Some(seg) = b.get(i + 4..i + 2 + len.max(2)) else { break };
        if let (0xE1, Some(t)) = (b[i + 1], seg.strip_prefix(b"Exif\0\0")) {
            let small = Tiff::open(t).and_then(|mut x| x.jpegs().into_iter().next()).and_then(|(o, n)| t.get(o as usize..(o + n) as usize)).filter(|j| j.starts_with(&[0xFF, 0xD8]) && j.len() > 1000);
            return (o, small.map(<[u8]>::to_vec));
        }
        i += 2 + len.max(2);
    }
    (o, None)
}

/// Orientamento e anteprime JPEG (posizione, lunghezza) di un negativo.
fn embedded(f: &mut File) -> Option<(u8, Vec<(u64, u64)>)> {
    let size = f.metadata().ok()?.len();
    let mut head = vec![0; 108];
    let n = read_some(f, &mut head);
    // Fujifilm: la posizione è scritta all'inizio.
    if head.starts_with(b"FUJIFILMCCD-RAW") && n == 108 {
        let g = |o: usize| u64::from(u32::from_be_bytes([head[o], head[o + 1], head[o + 2], head[o + 3]]));
        let (o, n) = (g(84), g(88));
        let start = read_at(f, o, n.min(128 << 10))?;
        // Rimpicciolita perde l'orientamento che ha dentro: lo si ridà.
        let turn = crate::photo_prep::orientation(&start);
        return (o + n <= size).then_some((turn, vec![(o, n)]));
    }
    let mut t = Tiff::open(f)?;
    let list = t.jpegs();
    let o = t.orientation;
    let list: Vec<_> = list.into_iter().filter(|(o, n)| *n > 0 && o + n <= size).collect();
    (!list.is_empty()).then_some((o, list))
}

/// Dove si leggono i pezzi di un TIFF: memoria o file.
trait Bytes {
    fn at(&mut self, off: u64, n: usize) -> Option<Vec<u8>>;
}

impl Bytes for &[u8] {
    fn at(&mut self, off: u64, n: usize) -> Option<Vec<u8>> {
        let o = usize::try_from(off).ok()?;
        self.get(o..o.checked_add(n)?).map(<[u8]>::to_vec)
    }
}

impl Bytes for &mut File {
    fn at(&mut self, off: u64, n: usize) -> Option<Vec<u8>> {
        read_at(self, off, n as u64)
    }
}

struct Tiff<B> {
    b: B,
    le: bool,
    first: u64,
    orientation: u8,
}

impl<B: Bytes> Tiff<B> {
    fn open(mut b: B) -> Option<Self> {
        let h = b.at(0, 8)?;
        let le = match &h[..2] {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        let mut t = Self { b, le, first: 0, orientation: 1 };
        t.first = t.u32(&h, 4);
        Some(t)
    }

    fn u16(&self, b: &[u8], o: usize) -> u64 {
        let x = [b[o], b[o + 1]];
        u64::from(if self.le { u16::from_le_bytes(x) } else { u16::from_be_bytes(x) })
    }

    fn u32(&self, b: &[u8], o: usize) -> u64 {
        let x = [b[o], b[o + 1], b[o + 2], b[o + 3]];
        u64::from(if self.le { u32::from_le_bytes(x) } else { u32::from_be_bytes(x) })
    }

    /// Tutti i JPEG indicati nelle cartelle del TIFF e in quelle dentro.
    fn jpegs(&mut self) -> Vec<(u64, u64)> {
        let mut out = Vec::new();
        let mut todo = vec![self.first];
        let mut seen = Vec::new();
        while let Some(ifd) = todo.pop() {
            if ifd == 0 || seen.contains(&ifd) || seen.len() > 24 {
                continue;
            }
            seen.push(ifd);
            let Some(n) = self.b.at(ifd, 2).map(|b| self.u16(&b, 0) as usize).filter(|n| *n <= 512) else { continue };
            let Some(t) = self.b.at(ifd + 2, n * 12 + 4).or_else(|| self.b.at(ifd + 2, n * 12)) else { continue };
            let (mut off, mut len, mut strip, mut strip_len, mut comp) = (0, 0, 0, 0, 0);
            for e in t.chunks_exact(12).take(n) {
                let (tag, kind, count) = (self.u16(e, 0), self.u16(e, 2), self.u32(e, 4));
                let v = if kind == 3 { self.u16(e, 8) } else { self.u32(e, 8) };
                match tag {
                    0x0112 if ifd == self.first => self.orientation = u8::try_from(v).ok().filter(|o| (1..=8).contains(o)).unwrap_or(1),
                    0x0201 => off = v,
                    0x0202 => len = v,
                    0x0103 => comp = v,
                    0x0111 if count == 1 => strip = v,
                    0x0117 if count == 1 => strip_len = v,
                    // Anteprima di Panasonic, tutta in un campo.
                    0x002E if count > 1000 => out.push((v, count)),
                    0x014A if count == 1 => todo.push(v),
                    0x014A if count <= 16 => {
                        if let Some(b) = self.b.at(v, count as usize * 4) {
                            todo.extend((0..count as usize).map(|k| self.u32(&b, k * 4)));
                        }
                    }
                    _ => {}
                }
            }
            if off > 0 && len > 0 {
                out.push((off, len));
            } else if matches!(comp, 6 | 7) && strip > 0 && strip_len > 0 {
                out.push((strip, strip_len));
            }
            if t.len() >= n * 12 + 4 {
                todo.push(self.u32(&t, n * 12));
            }
        }
        // Solo quelli che cominciano davvero come un JPEG.
        out.retain(|(o, _)| self.b.at(*o, 2).is_some_and(|b| b == [0xFF, 0xD8]));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_reduction_stays_smooth() {
        for (n, t) in [(2400, 2048), (3000, 2048), (7, 7), (5, 1), (4000, 480)] {
            let c = cover(n, t);
            assert!(c.len() == t && c.iter().all(|(x, w)| x + w.len() <= n && w.iter().sum::<u32>() == 4096), "{n} {t}");
        }
        // Righe chiare e scure alternate: tutte grigie uguali, non a strisce.
        let (w, h) = (3000, 40);
        let px: Vec<u8> = (0..w * h).map(|i| if i % w % 2 == 0 { 100 } else { 156 }).collect();
        let j = encode(&px, w, h, 1, 1500).unwrap();
        let b = jpeg_decoder::Decoder::new(&j[..]).decode().unwrap();
        assert!(b.iter().all(|v| (126..=130).contains(v)));
    }

    #[test]
    fn the_same_preview_is_made_once() {
        let at = Path::new("una-sola.jpg");
        let (first, count) = (Making::begin(at), std::sync::atomic::AtomicUsize::new(0));
        std::thread::scope(|s| {
            s.spawn(|| {
                let _m = Making::begin(at);
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            });
            // Un'altra foto non aspetta.
            drop(Making::begin(Path::new("un-altra.jpg")));
            std::thread::sleep(std::time::Duration::from_millis(60));
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
            drop(first);
        });
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn photo(w: u16, h: u16, dark: bool) -> Vec<u8> {
        let px: Vec<u8> = (0..usize::from(w) * usize::from(h)).flat_map(|i| [if dark { 10 } else { (i % 251) as u8 }, (i / 7 % 256) as u8, 90]).collect();
        let mut v = Vec::new();
        jpeg_encoder::Encoder::new(&mut v, 80).encode(&px, w, h, jpeg_encoder::ColorType::Rgb).unwrap();
        v
    }

    fn dims(j: &[u8]) -> (u16, u16) {
        let mut d = jpeg_decoder::Decoder::new(j);
        d.read_info().unwrap();
        (d.info().unwrap().width, d.info().unwrap().height)
    }

    /// TIFF con orientamento, miniatura in IFD1 e, se c'è, l'anteprima
    /// grande in una cartella interna: com'è fatto un NEF.
    fn tiff(o: u8, small: &[u8], big: Option<&[u8]>) -> Vec<u8> {
        let mut t = b"II*\0\x08\0\0\0".to_vec();
        let ent = |tag: u16, kind: u16, v: u32| [&tag.to_le_bytes()[..], &kind.to_le_bytes(), &1u32.to_le_bytes(), &v.to_le_bytes()].concat();
        let n: u16 = if big.is_some() { 2 } else { 1 };
        let ifd1 = 8 + 2 + u32::from(n) * 12 + 4;
        let sub = ifd1 + 2 + 24 + 4;
        let data = sub + if big.is_some() { 2 + 24 + 4 } else { 0 };
        t.extend(n.to_le_bytes());
        t.extend(ent(0x0112, 3, o.into()));
        if big.is_some() {
            t.extend(ent(0x014A, 4, sub));
        }
        t.extend(ifd1.to_le_bytes());
        let mut dir = |off: u32, len: usize| {
            t.extend(2u16.to_le_bytes());
            t.extend(ent(0x0201, 4, off));
            t.extend(ent(0x0202, 4, len as u32));
            t.extend(0u32.to_le_bytes());
        };
        dir(data, small.len());
        if let Some(b) = big {
            dir(data + small.len() as u32, b.len());
        }
        t.extend(small);
        t.extend(big.unwrap_or_default());
        t
    }

    #[test]
    fn camera_thumbnail_first_then_sharp() {
        let d = tempfile::tempdir().unwrap();
        let (small, big) = (photo(160, 120, true), photo(1600, 1200, false));
        let p = d.path().join("IMG_1.JPG");
        let ex = tiff(6, &small, None);
        let seg = [&[0xFF, 0xE1][..], &((ex.len() + 8) as u16).to_be_bytes(), b"Exif\0\0", &ex].concat();
        std::fs::write(&p, [&big[..2], &seg, &big[2..]].concat()).unwrap();
        let q = make(&p, Want::Quick).unwrap();
        assert_eq!(dims(&q), (160, 120));
        assert_eq!(crate::photo_prep::orientation(&q), 6);
        let s = make(&p, Want::Sharp).unwrap();
        assert_eq!(dims(&s), (480, 360));
        assert_eq!(crate::photo_prep::orientation(&s), 6);
        // Senza miniatura: subito quella calcolata.
        std::fs::write(&p, &big).unwrap();
        assert_eq!(dims(&make(&p, Want::Quick).unwrap()), (480, 360));
    }

    #[test]
    fn raw_files_show_their_preview() {
        let d = tempfile::tempdir().unwrap();
        let (small, big) = (photo(160, 120, false), photo(1600, 1200, false));
        assert!(big.len() > 60_000 && small.len() > 2000);
        let p = d.path().join("DSC_1.NEF");
        std::fs::write(&p, tiff(8, &small, Some(&big))).unwrap();
        assert_eq!(dims(&make(&p, Want::Quick).unwrap()), (160, 120));
        assert_eq!(dims(&make(&p, Want::Sharp).unwrap()), (480, 360));
        let f = make(&p, Want::Full).unwrap();
        assert_eq!((dims(&f), crate::photo_prep::orientation(&f)), ((1600, 1200), 8));
        // File rovinati: niente miniatura, niente errori.
        for cut in [0, 5, 9, 40, 90, 200] {
            std::fs::write(&p, &tiff(8, &small, Some(&big))[..cut]).unwrap();
            assert!(make(&p, Want::Sharp).is_none());
        }
        std::fs::write(d.path().join("x.jpg"), b"non una foto").unwrap();
        assert!(make(&d.path().join("x.jpg"), Want::Quick).is_none());
        assert!(make(&d.path().join("x.mp4"), Want::Quick).is_none());
    }

    #[test]
    fn png_on_white() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("logo.png");
        let mut e = png::Encoder::new(File::create(&p).unwrap(), 8, 8);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(&[0, 0, 0, 0].repeat(64)).unwrap();
        let j = make(&p, Want::Quick).unwrap();
        assert!(jpeg_decoder::Decoder::new(&j[..]).decode().unwrap().iter().all(|v| *v > 245));
    }

    #[test]
    fn the_mark_covers_the_photo_the_right_way_up() {
        let mut b = Vec::new();
        {
            let mut e = png::Encoder::new(&mut b, 200, 100);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            // Metà sinistra rossa piena, metà destra trasparente.
            let px: Vec<u8> = (0..200 * 100).flat_map(|i| if i % 200 < 100 { [255, 0, 0, 255] } else { [0; 4] }).collect();
            e.write_header().unwrap().write_image_data(&px).unwrap();
        }
        let m = Mark::open(&b).unwrap();
        // Foto in piedi (verso 6), larga 1024 e alta 2048 una volta girata.
        let j = m.over(&oriented(photo(2048, 1024, true), 6)).unwrap();
        assert_eq!(dims(&j), (1024, 2048));
        assert_eq!(crate::photo_prep::orientation(&j), 1);
        let px = jpeg_decoder::Decoder::new(&j[..]).decode().unwrap();
        let at = |x: usize, y: usize| px[(y * 1024 + x) * 3];
        assert!(at(50, 50) > 200 && at(150, 50) < 60 && at(250, 1500) > 200, "{} {} {}", at(50, 50), at(150, 50), at(250, 1500));
        assert!(Mark::open(b"\x89PNG no").is_none());
    }
}
