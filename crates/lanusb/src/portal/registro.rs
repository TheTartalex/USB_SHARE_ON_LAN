//! Il registro di un ordine (dalla 0.4.13): un PDF A4 con i numeri delle foto
//! scelte, formati, copie, ritocchi, richieste, contatti e conto. Una copia
//! per il negozio e una per il cliente, ognuna nella sua lingua.
//!
//! Prima si impagina ([`Doc`]), poi si scrive: come PDF con testo vero, oppure
//! come immagini per la stampa da un server Windows, che i PDF non li stampa.

use super::guests::{gone, items, short, Kind, Link, Show, Visitor};
use super::negozio::Shop;
use super::{fail, ApiErr};
use crate::server::Server;
use axum::http::{header, StatusCode};
use axum::response::Response;
use lanusb_core::autoshare::print::{FitMode, PrintSettings, PrintSink};
use lanusb_core::i18n::Lang;
use lanusb_core::tr;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, OnceLock};

const REGULAR: &[u8] = include_bytes!("../../data/roboto-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../data/roboto-Bold.ttf");

/// A4 in punti.
const W: f32 = 595.28;
const H: f32 = 841.89;
const M: f32 = 42.0;
const INK: [u8; 3] = [0x1B, 0x1B, 0x1B];
const DIM: [u8; 3] = [0x5C, 0x5C, 0x5C];
const BLUE: [u8; 3] = [0x00, 0x5F, 0xB8];
const LINE: [u8; 3] = [0xD5, 0xD9, 0xDE];
const SOFT: [u8; 3] = [0xF1, 0xF5, 0xFA];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    #[default]
    Both,
    Shop,
    Customer,
}

fn font(bold: bool) -> &'static fontdue::Font {
    static F: [OnceLock<fontdue::Font>; 2] = [const { OnceLock::new() }; 2];
    F[usize::from(bold)].get_or_init(|| fontdue::Font::from_bytes(if bold { BOLD } else { REGULAR }, fontdue::FontSettings { scale: 40.0, ..Default::default() }).expect("carattere incluso"))
}

/// Un segno che il carattere non ha diventa «?»: meglio di un buco.
fn glyph(f: &fontdue::Font, c: char) -> u16 {
    match f.lookup_glyph_index(c) {
        0 => f.lookup_glyph_index('?'),
        g => g,
    }
}

fn width(t: &str, size: f32, bold: bool) -> f32 {
    let f = font(bold);
    t.chars().map(|c| f.metrics_indexed(glyph(f, c), 1000.0).advance_width).sum::<f32>() * size / 1000.0
}

enum Op {
    /// `y` è la riga di base, dall'alto.
    Text { x: f32, y: f32, size: f32, bold: bool, color: [u8; 3], text: String },
    Fill { x: f32, y: f32, w: f32, h: f32, color: [u8; 3] },
    Image { x: f32, y: f32, w: f32, h: f32, n: usize },
}

#[derive(Default)]
pub struct Doc {
    pages: Vec<Vec<Op>>,
    images: Vec<Vec<u8>>,
}

/// Una foto scelta.
pub struct Row {
    /// Il posto nella raccolta: «5» di 120.
    pub at: usize,
    pub name: String,
    pub thumb: Option<Vec<u8>>,
    /// Formato, copie, prezzo di una.
    pub lines: Vec<(String, u32, Option<u32>)>,
    /// Ritocchi e richiesta, già scritti.
    pub edit: String,
    pub note: String,
}

/// Tutto quello che finisce sul registro.
pub struct Data {
    pub shop: Shop,
    pub link: Link,
    pub v: Visitor,
    pub rows: Vec<Row>,
}

struct Pen<'a> {
    doc: &'a mut Doc,
    y: f32,
}

impl Pen<'_> {
    fn op(&mut self, o: Op) {
        if let Some(p) = self.doc.pages.last_mut() {
            p.push(o);
        }
    }

    fn text(&mut self, x: f32, y: f32, size: f32, bold: bool, color: [u8; 3], t: &str) {
        self.op(Op::Text { x, y, size, bold, color, text: t.to_string() });
    }

    fn right(&mut self, x: f32, y: f32, size: f32, bold: bool, color: [u8; 3], t: &str) {
        self.text(x - width(t, size, bold), y, size, bold, color, t);
    }

    fn page(&mut self) {
        self.doc.pages.push(Vec::new());
        self.y = M;
    }

    /// Spazio per `h` punti, altrimenti pagina nuova.
    fn room(&mut self, h: f32) {
        if self.y + h > H - M - 26.0 {
            self.page();
        }
    }
}

/// A capo tra le parole; una parola troppo lunga si spezza.
fn wrap(t: &str, size: f32, bold: bool, max: f32) -> Vec<String> {
    let mut out = Vec::new();
    for par in t.lines() {
        let mut line = String::new();
        for word in par.split_whitespace() {
            let next = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if width(&next, size, bold) <= max {
                line = next;
                continue;
            }
            if !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            for c in word.chars() {
                line.push(c);
                if width(&line, size, bold) > max && line.chars().count() > 1 {
                    line.pop();
                    out.push(std::mem::replace(&mut line, c.to_string()));
                }
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    out
}

fn cut(t: &str, size: f32, bold: bool, max: f32) -> String {
    let mut s = t.to_string();
    while width(&s, size, bold) > max && s.chars().count() > 2 {
        s = s.trim_end_matches('…').chars().take(s.trim_end_matches('…').chars().count() - 1).collect::<String>() + "…";
    }
    s
}

fn money(c: u32, cur: &str) -> String {
    let sep = if lanusb_core::i18n::lang() == Lang::En { '.' } else { ',' };
    format!("{}{sep}{:02} {}", c / 100, c % 100, if cur.is_empty() { "€" } else { cur })
}

/// Impagina una copia in coda a `doc`, nella lingua in uso.
pub fn lay(doc: &mut Doc, d: &Data, side: Side) {
    // Il negozio i prezzi li dice a voce: nella copia del cliente non ci sono.
    let hide = side == Side::Customer && d.link.showing() == Show::Never;
    let first = doc.pages.len();
    let imgs: Vec<Option<usize>> = d
        .rows
        .iter()
        .map(|r| {
            r.thumb.as_ref().map(|t| {
                doc.images.iter().position(|i| i == t).unwrap_or_else(|| {
                    doc.images.push(t.clone());
                    doc.images.len() - 1
                })
            })
        })
        .collect();
    let (v, l) = (&d.v, &d.link);
    let cur = l.currency.clone();
    let mut p = Pen { doc, y: M };
    p.page();

    // Intestazione a sinistra, numero a destra.
    let heads: Vec<String> = d.shop.heading.lines().take(6).map(|t| cut(t.trim(), 10.0, true, 330.0)).collect();
    let mut y = M + 14.0;
    for (i, t) in heads.iter().enumerate() {
        p.text(M, y, if i == 0 { 15.0 } else { 9.5 }, i == 0, if i == 0 { INK } else { DIM }, t);
        y += if i == 0 { 15.0 } else { 12.5 };
    }
    if v.number > 0 {
        p.right(W - M, M + 26.0, 34.0, true, BLUE, &v.number.to_string());
        p.right(W - M, M + 40.0, 9.0, false, DIM, tr!("numero d’ordine", "order number"));
    }
    p.y = y.max(M + 48.0) + 8.0;
    p.op(Op::Fill { x: M, y: p.y, w: W - 2.0 * M, h: 1.2, color: BLUE });
    p.y += 24.0;
    p.text(M, p.y, 17.0, true, INK, tr!("Riepilogo dell’ordine", "Order summary"));
    p.right(W - M, p.y, 9.5, false, DIM, &crate::logfile::local_minute(v.at));
    p.y += 16.0;
    p.text(M, p.y, 11.0, false, DIM, &cut(&l.title, 11.0, false, W - 2.0 * M));
    p.y += 14.0;

    // Il cliente.
    let who: Vec<(&str, &str)> = [(tr!("Cliente", "Customer"), v.name.as_str()), (tr!("Telefono", "Phone"), &v.phone), (tr!("E‑mail", "E‑mail"), &v.email), (tr!("Indirizzo", "Address"), &v.address)].into_iter().filter(|(_, t)| !t.is_empty()).collect();
    if !who.is_empty() {
        let h = 12.0 + 15.0 * who.len() as f32;
        p.op(Op::Fill { x: M, y: p.y, w: W - 2.0 * M, h, color: SOFT });
        let mut y = p.y + 18.0;
        for (k, t) in &who {
            p.text(M + 12.0, y, 9.5, false, DIM, k);
            p.text(M + 90.0, y, 10.5, true, INK, &cut(t, 10.5, true, W - 2.0 * M - 105.0));
            y += 15.0;
        }
        p.y += h;
    }
    p.y += 20.0;

    // Le foto, su due colonne.
    const GAP: f32 = 16.0;
    const PIC: f32 = 52.0;
    let col = (W - 2.0 * M - GAP) / 2.0;
    let tx = PIC + 10.0;
    type Texts = Vec<(String, bool, [u8; 3])>;
    let cells: Vec<(&Row, Option<usize>, Texts)> = d
        .rows
        .iter()
        .zip(&imgs)
        .map(|(r, i)| {
            let max = col - tx;
            let mut t = vec![(cut(&r.name, 10.0, true, max - 34.0), true, INK)];
            for (f, n, price) in &r.lines {
                let price = price.filter(|_| !hide).map(|c| format!("  {}", money(c.saturating_mul(*n), &cur))).unwrap_or_default();
                t.push((cut(&format!("{f} × {n}{price}"), 9.0, false, max), false, INK));
            }
            let off: u32 = v.deals.iter().filter(|d| d.file == r.name).map(|d| d.off.saturating_mul(d.n)).sum();
            if off > 0 && !hide {
                t.push((cut(&format!("{}  −{}", tr!("insieme", "together"), money(off, &cur)), 9.0, false, max), false, INK));
            }
            for (x, c) in [(&r.edit, BLUE), (&r.note, DIM)] {
                t.extend(wrap(x, 9.0, false, max).into_iter().take(6).map(|x| (x, false, c)));
            }
            (r, *i, t)
        })
        .collect();
    for pair in cells.chunks(2) {
        let h = pair.iter().map(|c| (c.2.len() as f32).mul_add(11.5, 6.0)).fold(PIC, f32::max) + 9.0;
        p.room(h);
        let y0 = p.y;
        for (k, (r, img, text)) in pair.iter().enumerate() {
            let x = M + k as f32 * (col + GAP);
            if let Some(n) = img {
                let (iw, ih) = lanusb_core::autoshare::pdf::jpeg_info(&p.doc.images[*n]).map_or((1.0, 1.0), |i| (i.0 as f32, i.1 as f32));
                let s = PIC / iw.max(ih);
                let (w, h) = (iw * s, ih * s);
                p.op(Op::Image { x: x + (PIC - w) / 2.0, y: y0 + (PIC - h) / 2.0, w, h, n: *n });
            } else {
                p.op(Op::Fill { x, y: y0, w: PIC, h: PIC, color: SOFT });
            }
            for (i, (t, bold, c)) in text.iter().enumerate() {
                p.text(x + tx, y0 + 10.0 + i as f32 * 11.5, if *bold { 10.0 } else { 9.0 }, *bold, *c, t);
            }
            if l.kind == Kind::Give {
                p.right(x + col, y0 + 10.0, 8.5, false, DIM, &format!("n. {}", r.at));
            }
        }
        p.y += h;
        p.op(Op::Fill { x: M, y: p.y - 5.0, w: W - 2.0 * M, h: 0.5, color: LINE });
    }

    // Il conto.
    let mut sums: Vec<(String, String)> = vec![(tr!("Foto scelte", "Photos chosen").into(), if l.quota > 0 { format!("{} / {}", d.rows.len(), l.quota) } else { d.rows.len().to_string() })];
    let mut total = 0u64;
    if v.extra > 0 {
        let c = v.extra_price.filter(|_| !hide).map(|e| e.saturating_mul(v.extra));
        total += u64::from(c.unwrap_or(0));
        let n = v.extra;
        sums.push((tr!(format!("Foto in più: {n}"), format!("Extra photos: {n}")), c.map(|c| money(c, &cur)).unwrap_or_default()));
    }
    let mut by: Vec<(String, u32, u64, bool)> = Vec::new();
    for (f, n, price) in d.rows.iter().flat_map(|r| &r.lines) {
        let price = price.filter(|_| !hide);
        let c = u64::from(price.unwrap_or(0)) * u64::from(*n);
        match by.iter_mut().find(|b| b.0 == *f) {
            Some(b) => (b.1, b.2, b.3) = (b.1 + n, b.2 + c, b.3 || price.is_some()),
            None => by.push((f.clone(), *n, c, price.is_some())),
        }
    }
    for (f, n, c, priced) in by {
        total += c;
        sums.push((format!("{} × {n}", short(&f, 40)), if priced { money(u32::try_from(c).unwrap_or(u32::MAX), &cur) } else { String::new() }));
    }
    // I combinati: la somma di sopra, meno quello che risparmia.
    let mut both: Vec<(String, u32, u64)> = Vec::new();
    for x in v.deals.iter().filter(|_| !hide).filter(|x| d.rows.iter().any(|r| r.name == x.file)) {
        let (k, c) = (format!("{} + {}", x.a, x.b), u64::from(x.off) * u64::from(x.n));
        match both.iter_mut().find(|b| b.0 == k) {
            Some(b) => (b.1, b.2) = (b.1 + x.n, b.2 + c),
            None => both.push((k, x.n, c)),
        }
    }
    for (k, n, c) in both {
        total = total.saturating_sub(c);
        sums.push((tr!(format!("Insieme: {k} × {n}"), format!("Together: {k} × {n}")), format!("−{}", money(u32::try_from(c).unwrap_or(u32::MAX), &cur))));
    }
    p.y += 12.0;
    p.room(sums.len() as f32 * 15.0 + 40.0);
    let left = W / 2.0;
    for (k, t) in &sums {
        p.text(left, p.y + 10.0, 10.0, false, INK, &cut(k, 10.0, false, W / 2.0 - M - 90.0));
        p.right(W - M, p.y + 10.0, 10.0, false, INK, t);
        p.y += 15.0;
    }
    if total > 0 {
        p.op(Op::Fill { x: left, y: p.y + 2.0, w: W - M - left, h: 1.0, color: INK });
        p.text(left, p.y + 20.0, 13.0, true, INK, if l.quota > 0 { tr!("Da aggiungere", "To add") } else { tr!("Totale", "Total") });
        p.right(W - M, p.y + 20.0, 13.0, true, INK, &money(u32::try_from(total).unwrap_or(u32::MAX), &cur));
        p.y += 30.0;
    }

    let block = |p: &mut Pen, title: &str, t: &str| {
        let ls = wrap(t, 10.0, false, W - 2.0 * M);
        if ls.is_empty() {
            return;
        }
        p.y += 10.0;
        p.room(34.0);
        p.text(M, p.y + 10.0, 9.5, true, DIM, title);
        p.y += 15.0;
        for x in ls {
            p.room(14.0);
            p.text(M, p.y + 10.0, 10.0, false, INK, &x);
            p.y += 13.5;
        }
    };
    block(&mut p, tr!("Note", "Notes"), &v.note);
    if side == Side::Shop && l.kind == Kind::Give {
        // Da copiare nella ricerca del programma di fotoritocco.
        block(&mut p, tr!("Numeri dei file", "File numbers"), &d.rows.iter().map(|r| r.name.rsplit_once('.').map_or(r.name.as_str(), |x| x.0)).collect::<Vec<_>>().join(", "));
    }
    block(&mut p, "", &d.shop.footer);
    if side == Side::Shop {
        p.y += 34.0;
        p.room(26.0);
        p.op(Op::Fill { x: W - M - 200.0, y: p.y, w: 200.0, h: 0.7, color: INK });
        p.right(W - M, p.y + 12.0, 9.0, false, DIM, tr!("Firma del cliente", "Customer’s signature"));
    }

    let n = doc.pages.len() - first;
    for (i, pg) in doc.pages[first..].iter_mut().enumerate() {
        let i = i + 1;
        let t = if side == Side::Shop { tr!("Copia per il negozio", "Shop copy") } else { tr!("Copia per il cliente", "Customer copy") };
        pg.push(Op::Text { x: M, y: H - M + 6.0, size: 8.5, bold: false, color: DIM, text: format!("{t} · {}", tr!("promemoria dell’ordine, non è un documento fiscale", "order reminder, not a tax document")) });
        let t = tr!(format!("pagina {i} di {n}"), format!("page {i} of {n}"));
        pg.push(Op::Text { x: W - M - width(&t, 8.5, false), y: H - M + 6.0, size: 8.5, bold: false, color: DIM, text: t });
    }
}

// ----------------------------------------------------------------- scrittura

fn deflate(b: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(b).and_then(|()| z.finish()).unwrap_or_default()
}

impl Doc {
    /// PDF con i caratteri incorporati: il testo si cerca e si copia.
    pub fn pdf(&self, title: &str) -> Vec<u8> {
        let mut out: Vec<u8> = b"%PDF-1.5\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut at: Vec<usize> = Vec::new();
        let mut put = |out: &mut Vec<u8>, dict: &str, stream: Option<&[u8]>| {
            at.push(out.len());
            let n = at.len();
            out.extend(format!("{n} 0 obj\n").as_bytes());
            match stream {
                None => out.extend(dict.as_bytes()),
                Some(s) => {
                    out.extend(format!("<< {dict} /Length {} >>\nstream\n", s.len()).as_bytes());
                    out.extend(s);
                    out.extend(b"\nendstream");
                }
            }
            out.extend(b"\nendobj\n");
        };
        // 1 catalogo, 2 pagine, 3 titolo, 4–13 caratteri, poi immagini e pagine.
        let img0 = 14;
        let page0 = img0 + self.images.len();
        put(&mut out, "<< /Type /Catalog /Pages 2 0 R >>", None);
        let kids: String = (0..self.pages.len()).map(|i| format!("{} 0 R ", page0 + i * 2)).collect();
        put(&mut out, &format!("<< /Type /Pages /Count {} /Kids [ {kids}] /MediaBox [0 0 {W} {H}] >>", self.pages.len()), None);
        let hex: String = title.encode_utf16().fold(String::from("FEFF"), |mut s, u| {
            let _ = write!(s, "{u:04X}");
            s
        });
        put(&mut out, &format!("<< /Title <{hex}> /Producer (LanUSB) >>"), None);
        for (k, bold) in [false, true].into_iter().enumerate() {
            let f = font(bold);
            let mut used: BTreeMap<u16, char> = BTreeMap::new();
            for o in self.pages.iter().flatten() {
                if let Op::Text { bold: b, text, .. } = o {
                    if *b == bold {
                        used.extend(text.chars().map(|c| (glyph(f, c), c)));
                    }
                }
            }
            let name = if bold { "Roboto-Bold" } else { "Roboto" };
            let n = 4 + k * 5;
            let w: String = used.keys().map(|g| format!("{g} [{:.0}] ", f.metrics_indexed(*g, 1000.0).advance_width)).collect();
            put(&mut out, &format!("<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{} 0 R] /ToUnicode {} 0 R >>", n + 1, n + 4), None);
            put(&mut out, &format!("<< /Type /Font /Subtype /CIDFontType2 /BaseFont /{name} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {} 0 R /CIDToGIDMap /Identity /DW 500 /W [ {w}] >>", n + 2), None);
            put(&mut out, &format!("<< /Type /FontDescriptor /FontName /{name} /Flags 4 /FontBBox [-740 -270 1160 1050] /ItalicAngle 0 /Ascent 928 /Descent -244 /CapHeight 711 /StemV {} /FontFile2 {} 0 R >>", if bold { 140 } else { 80 }, n + 3), None);
            let raw = if bold { BOLD } else { REGULAR };
            put(&mut out, &format!("/Length1 {} /Filter /FlateDecode", raw.len()), Some(&deflate(raw)));
            let mut map = String::from("/CIDInit /ProcSet findresource begin 12 dict begin begincmap /CMapName /L def /CMapType 2 def 1 begincodespacerange <0000> <FFFF> endcodespacerange\n");
            let used: Vec<_> = used.into_iter().collect();
            for c in used.chunks(100) {
                let _ = writeln!(map, "{} beginbfchar", c.len());
                for (g, c) in c {
                    let u: String = c.encode_utf16(&mut [0; 2]).iter().map(|u| format!("{u:04X}")).collect();
                    let _ = writeln!(map, "<{g:04X}> <{u}>");
                }
                map.push_str("endbfchar\n");
            }
            map.push_str("endcmap end end");
            put(&mut out, "/Filter /FlateDecode", Some(&deflate(map.as_bytes())));
        }
        for i in &self.images {
            let (w, h, c) = lanusb_core::autoshare::pdf::jpeg_info(i).unwrap_or((1, 1, 3));
            put(&mut out, &format!("/Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{} /BitsPerComponent 8 /Filter /DCTDecode", if c == 1 { "DeviceGray" } else { "DeviceRGB" }), Some(i));
        }
        let xo: String = (0..self.images.len()).map(|i| format!("/I{i} {} 0 R ", img0 + i)).collect();
        for (i, pg) in self.pages.iter().enumerate() {
            put(&mut out, &format!("<< /Type /Page /Parent 2 0 R /Resources << /Font << /F0 4 0 R /F1 9 0 R >> /XObject << {xo}>> >> /Contents {} 0 R >>", page0 + i * 2 + 1), None);
            let mut c = String::new();
            let rgb = |c: &[u8; 3]| c.map(|v| format!("{:.3}", f32::from(v) / 255.0)).join(" ");
            for o in pg {
                let _ = match o {
                    Op::Fill { x, y, w, h, color } => writeln!(c, "{} rg {x:.2} {:.2} {w:.2} {h:.2} re f", rgb(color), H - y - h),
                    Op::Image { x, y, w, h, n } => writeln!(c, "q {w:.2} 0 0 {h:.2} {x:.2} {:.2} cm /I{n} Do Q", H - y - h),
                    Op::Text { x, y, size, bold, color, text } => {
                        let f = font(*bold);
                        let g: String = text.chars().map(|c| format!("{:04X}", glyph(f, c))).collect();
                        writeln!(c, "BT {} rg /F{} {size} Tf {x:.2} {:.2} Td <{g}> Tj ET", rgb(color), u8::from(*bold), H - y)
                    }
                };
            }
            put(&mut out, "/Filter /FlateDecode", Some(&deflate(c.as_bytes())));
        }
        let x = out.len();
        let mut t = format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
        for a in &at {
            let _ = writeln!(t, "{a:010} 00000 n ");
        }
        let _ = write!(t, "trailer\n<< /Size {} /Root 1 0 R /Info 3 0 R >>\nstartxref\n{x}\n%%EOF\n", at.len() + 1);
        out.extend(t.as_bytes());
        out
    }

    /// Le pagine come JPEG, a `dpi` punti per pollice.
    pub fn jpegs(&self, dpi: f32) -> Vec<Vec<u8>> {
        let k = dpi / 72.0;
        let (w, h) = ((W * k).round() as usize, (H * k).round() as usize);
        let pics: Vec<Option<(usize, usize, Vec<u8>)>> = self
            .images
            .iter()
            .map(|j| {
                let mut d = jpeg_decoder::Decoder::new(&j[..]);
                let p = d.decode().ok()?;
                let i = d.info()?;
                let rgb = match i.pixel_format {
                    jpeg_decoder::PixelFormat::RGB24 => p,
                    jpeg_decoder::PixelFormat::L8 => p.into_iter().flat_map(|v| [v; 3]).collect(),
                    _ => return None,
                };
                Some((i.width.into(), i.height.into(), rgb))
            })
            .collect();
        self.pages
            .iter()
            .filter_map(|pg| {
                let mut px = vec![255u8; w * h * 3];
                let span = |a: f32, n: f32, max: usize| ((a * k).round().max(0.0) as usize).min(max)..(((a + n) * k).round().max(0.0) as usize).min(max);
                for o in pg {
                    match o {
                        Op::Fill { x, y, w: fw, h: fh, color } => {
                            let xs = span(*x, *fw, w);
                            let ys = span(*y, *fh, h);
                            let ys = ys.start..ys.end.max((ys.start + 1).min(h));
                            for yy in ys {
                                for xx in xs.clone() {
                                    px[(yy * w + xx) * 3..][..3].copy_from_slice(color);
                                }
                            }
                        }
                        Op::Image { x, y, w: iw, h: ih, n } => {
                            let Some((pw, ph, p)) = pics.get(*n).and_then(Option::as_ref) else { continue };
                            let (xs, ys) = (span(*x, *iw, w), span(*y, *ih, h));
                            let (nx, ny) = (xs.len().max(1), ys.len().max(1));
                            for (j, yy) in ys.enumerate() {
                                for (i, xx) in xs.clone().enumerate() {
                                    let s = (j * ph / ny * pw + i * pw / nx) * 3;
                                    px[(yy * w + xx) * 3..][..3].copy_from_slice(&p[s..s + 3]);
                                }
                            }
                        }
                        Op::Text { x, y, size, bold, color, text } => {
                            let f = font(*bold);
                            let mut at = x * k;
                            for c in text.chars() {
                                let (m, bits) = f.rasterize_indexed(glyph(f, c), size * k);
                                let (gx, gy) = ((at + m.xmin as f32).round() as i64, (y * k).round() as i64 - m.ymin as i64 - m.height as i64);
                                for (i, a) in bits.iter().enumerate().filter(|b| *b.1 > 0) {
                                    let (xx, yy) = (gx + (i % m.width) as i64, gy + (i / m.width) as i64);
                                    if xx < 0 || yy < 0 || xx >= w as i64 || yy >= h as i64 {
                                        continue;
                                    }
                                    let o = (yy as usize * w + xx as usize) * 3;
                                    for c in 0..3 {
                                        px[o + c] = ((u32::from(px[o + c]) * (255 - u32::from(*a)) + u32::from(color[c]) * u32::from(*a)) / 255) as u8;
                                    }
                                }
                                at += m.advance_width;
                            }
                        }
                    }
                }
                let mut v = Vec::new();
                let mut e = jpeg_encoder::Encoder::new(&mut v, 92);
                e.set_density(jpeg_encoder::Density::Inch { x: dpi as u16, y: dpi as u16 });
                e.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
                e.encode(&px, w as u16, h as u16, jpeg_encoder::ColorType::Rgb).ok()?;
                Some(v)
            })
            .collect()
    }
}

// ------------------------------------------------------------------ l'ordine

/// Raccoglie l'ordine: `None` se non c'è più.
fn collect(s: &Server, id: &str, who: &str) -> Option<Data> {
    let g = s.guests();
    let link = g.get(id)?;
    let v = g.visitor(id, who)?;
    let link = link.terms(Some(&v));
    let dir = g.folder(id, who)?;
    let base = g.dir(id)?;
    let mut shop = g.shop.get();
    if shop.heading.trim().is_empty() {
        // La scritta del tablet è di solito il nome del negozio.
        shop.heading = g.tablets.sign();
    }
    let give = link.kind == Kind::Give;
    let files = if give {
        // Si aspetta che le cartelle siano lette: qui servono i numeri giusti.
        g.view(&link, &v.folders, true);
        g.have(&link, &v, v.picks.iter())
    } else {
        items(&dir)
    };
    let rows = files
        .into_iter()
        .enumerate()
        .filter(|(_, f)| link.kind == Kind::Take || v.picks.contains(&f.name))
        .map(|(i, f)| {
            let e = v.edits.get(&f.name).cloned().unwrap_or_default();
            let small = if give { g.preview(&link, &f.name, 1, false) } else { crate::thumb::cached(&dir.join(&f.name), 1, None, &base.join(super::tablets::CACHE)) };
            Row {
                at: i + 1,
                thumb: small.and_then(|j| super::ritocco::render(&j, &e, Some(230))),
                lines: v.order.iter().filter(|o| o.file == f.name).map(|o| (o.format.clone(), o.copies, o.price)).collect(),
                edit: e.text(),
                note: v.notes.get(&f.name).cloned().unwrap_or_default(),
                name: f.name,
            }
        })
        .collect();
    Some(Data { shop, link, v, rows })
}

/// Le copie chieste: quella del negozio nella lingua di chi la chiede, quella
/// del cliente nella sua.
fn make(s: &Server, id: &str, who: &str, side: Side, pics: bool, here: Lang) -> Option<(Doc, String)> {
    // I ritocchi sono già scritti in una lingua: si raccoglie una volta per copia.
    let mut doc = Doc::default();
    let mut title = String::new();
    for x in [Side::Shop, Side::Customer] {
        if side != Side::Both && side != x {
            continue;
        }
        let theirs = s.guests().visitor(id, who).and_then(|v| Lang::known(&v.lang));
        let l = if x == Side::Customer { theirs.unwrap_or(here) } else { here };
        crate::language::speaking(l, || {
            let mut d = collect(s, id, who)?;
            if !pics {
                d.rows.iter_mut().for_each(|r| r.thumb = None);
            }
            if title.is_empty() {
                title = format!("{} {} {}", tr!("Ordine", "Order"), if d.v.number > 0 { d.v.number.to_string() } else { String::new() }, d.v.name).split_whitespace().collect::<Vec<_>>().join(" ");
            }
            lay(&mut doc, &d, x);
            Some(())
        })?;
    }
    Some((doc, title))
}

/// Il registro come PDF; senza `pics` ha i numeri delle foto ma non le miniature.
pub async fn pdf(s: Arc<Server>, id: String, who: String, side: Side, pics: bool) -> Result<Response, ApiErr> {
    use axum::response::IntoResponse;
    let here = lanusb_core::i18n::lang();
    let made = tokio::task::spawn_blocking(move || make(&s, &id, &who, side, pics, here).map(|(d, t)| (d.pdf(&t), t))).await;
    let (b, title) = made.map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.ok_or_else(gone)?;
    // Il nome con gli accenti va scritto anche come UTF‑8 (RFC 5987).
    let enc: String = title.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    Ok(([(header::CONTENT_TYPE, "application/pdf".to_string()), (header::CONTENT_DISPOSITION, format!("inline; filename=\"LanUSB.pdf\"; filename*=UTF-8''{enc}.pdf")), (header::CACHE_CONTROL, "private, no-store".to_string())], b).into_response())
}

/// Manda il foglio in coda: una stampa sola in PDF, o una per pagina.
fn send(doc: &Doc, title: &str, queue: &str, to: &dyn PrintSink, pages: bool) -> Result<(), String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let files = if pages { doc.jpegs(200.0) } else { vec![doc.pdf(title)] };
    // Una stampante di foto può essere rimasta sul 10×15.
    let a4 = to.capabilities(queue).ok().and_then(|c| c.papers.into_iter().find(|p| p.name.eq_ignore_ascii_case("a4"))).map(|p| p.name);
    let set = PrintSettings { fit: Some(FitMode::Fit), media: a4, ..Default::default() };
    for (i, b) in files.iter().enumerate() {
        let p = dir.path().join(format!("{i}.{}", if pages { "jpg" } else { "pdf" }));
        std::fs::write(&p, b).map_err(|e| e.to_string())?;
        let t = if files.len() > 1 { format!("{title} ({}/{})", i + 1, files.len()) } else { title.to_string() };
        to.submit(queue, &p, &t, &set).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Lo stampa sulla stampante scelta nelle impostazioni dei clienti.
pub async fn print(s: Arc<Server>, id: String, who: String, side: Side) -> Result<(), ApiErr> {
    let queue = s.guests().shop.get().queue;
    if queue.is_empty() {
        return Err(fail(StatusCode::CONFLICT, tr!("scegli prima la stampante del registro", "choose the printer for the summary first")));
    }
    let here = lanusb_core::i18n::lang();
    let r = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let (doc, title) = make(&s, &id, &who, side, true, here).ok_or_else(|| "?".to_string())?;
        // Windows stampa solo immagini; CUPS preferisce il PDF.
        send(&doc, &title, &queue, s.print_sink(), cfg!(windows))?;
        tracing::info!("registro stampato su «{queue}»");
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    r.map_err(|e| fail(StatusCode::BAD_GATEWAY, e))
}

/// Ordine confermato: se il negozio l'ha chiesto, il registro si stampa da solo.
pub fn auto(s: &Arc<Server>, id: &str, who: &str) {
    if !s.guests().shop.get().auto {
        return;
    }
    let (s, id, who) = (s.clone(), id.to_string(), who.to_string());
    tokio::spawn(async move {
        if let Err(e) = print(s, id, who, Side::Both).await {
            tracing::warn!("registro non stampato: {}", e.1.error);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::super::guests::Format;
    use super::*;

    fn data(n: usize) -> Data {
        let link: Link = serde_json::from_value(serde_json::json!({ "id": "a", "kind": "give", "title": "Cresima Demo", "by": "", "created": 0, "expires": null, "keep_days": 7, "quota": 4, "extra": 500, "currency": "€" })).unwrap();
        let link = Link { formats: vec![Format { name: "20×30".into(), price: Some(600), ..Default::default() }], ..link };
        let px = vec![120u8; 90 * 60 * 3];
        let mut jpg = Vec::new();
        jpeg_encoder::Encoder::new(&mut jpg, 80).encode(&px, 90, 60, jpeg_encoder::ColorType::Rgb).unwrap();
        let rows = (0..n).map(|i| Row { at: i + 1, name: format!("DSC_{:04}.jpg", i + 1), thumb: (i % 3 > 0).then(|| jpg.clone()), lines: vec![("20×30".into(), 2, Some(600))], edit: "bianco e nero".into(), note: if i == 1 { "Togliere il riflesso sugli occhiali, per favore: si vede molto nella stampa grande".into() } else { String::new() } }).collect();
        let v = Visitor { name: "Łucja Kowalska".into(), phone: "555 0100".into(), number: 418, note: "Album blu".into(), extra: 2, extra_price: Some(500), ..Default::default() };
        Data { shop: Shop { heading: "Foto Demo\nVia Esempio 1".into(), ..Default::default() }, link, v, rows }
    }

    #[test]
    fn a_print_and_its_file_are_cheaper_on_paper() {
        let mut x = data(2);
        x.v.extra = 0;
        x.link.quota = 0;
        for r in &mut x.rows {
            r.lines = vec![("15×20".into(), 1, Some(500)), ("File digitale".into(), 1, Some(500))];
            x.v.deals.push(super::super::combinati::Deal { file: r.name.clone(), a: "15×20".into(), b: "File digitale".into(), n: 1, off: 300 });
        }
        let mut d = Doc::default();
        lay(&mut d, &x, Side::Customer);
        let t: Vec<&str> = d.pages.iter().flatten().filter_map(|o| if let Op::Text { text, .. } = o { Some(text.as_str()) } else { None }).collect();
        for want in ["10,00 €", "−6,00 €", "14,00 €"] {
            assert!(t.iter().any(|t| t.replace('.', ",") == want), "{want}: {t:?}");
        }
        x.link.show = Some(Show::Never);
        for (side, euro) in [(Side::Customer, false), (Side::Shop, true)] {
            let mut d = Doc::default();
            lay(&mut d, &x, side);
            assert_eq!(d.pages.iter().flatten().any(|o| matches!(o, Op::Text { text, .. } if text.contains('€'))), euro);
        }
        assert_eq!(t.iter().filter(|t| t.ends_with("−3,00 €") || t.ends_with("−3.00 €")).count(), 2);
    }

    #[test]
    fn everything_is_on_paper() {
        for n in [0, 1, 30, 200] {
            let mut d = Doc::default();
            lay(&mut d, &data(n), Side::Shop);
            let t: Vec<&str> = d.pages.iter().flatten().filter_map(|o| if let Op::Text { text, .. } = o { Some(text.as_str()) } else { None }).collect();
            assert!((0..n).all(|i| t.contains(&format!("DSC_{:04}.jpg", i + 1).as_str())), "{n}");
            assert!(t.contains(&"418") && t.contains(&"Łucja Kowalska"));
            // Niente fuori dal foglio, e una foto uguale si scrive una volta.
            for o in d.pages.iter().flatten() {
                let (x, y, r) = match o {
                    Op::Text { x, y, size, bold, text, .. } => (*x, *y, x + width(text, *size, *bold)),
                    Op::Fill { x, y, w, h, .. } | Op::Image { x, y, w, h, .. } => (*x, y + h, x + w),
                };
                assert!(x >= M - 0.1 && r <= W - M + 0.6 && y <= H - M + 7.0, "{n}: {x} {y} {r}");
            }
            assert!(d.images.len() <= 1);
        }
    }

    #[test]
    fn the_pdf_is_whole() {
        let mut d = Doc::default();
        lay(&mut d, &data(30), Side::Shop);
        lay(&mut d, &data(30), Side::Customer);
        let b = d.pdf("Ordine 418 Łucja");
        if let Ok(p) = std::env::var("LANUSB_PROVA_PDF") {
            std::fs::write(&p, &b).unwrap();
            std::fs::write(format!("{p}.jpg"), &d.jpegs(110.0)[0]).unwrap();
        }
        // Ogni voce dell'indice porta al suo oggetto.
        let s = String::from_utf8_lossy(&b);
        let x: usize = s.rsplit("startxref\n").next().unwrap().lines().next().unwrap().parse().unwrap();
        let table = String::from_utf8(b[x..].to_vec()).unwrap();
        let n: Vec<usize> = table.lines().skip(3).take_while(|l| l.ends_with("n ")).map(|l| l[..10].parse().unwrap()).collect();
        assert!(n.len() > 16);
        assert!(n.iter().enumerate().all(|(i, a)| b[*a..].starts_with(format!("{} 0 obj", i + 1).as_bytes())));
        assert_eq!(d.jpegs(40.0).len(), d.pages.len());
    }

    #[test]
    fn it_goes_to_the_printer() {
        let mut d = Doc::default();
        lay(&mut d, &data(30), Side::Both);
        let to = lanusb_core::autoshare::print::MockSink::default();
        send(&d, "Ordine 418", "Finta", &to, false).unwrap();
        send(&d, "Ordine 418", "Finta", &to, true).unwrap();
        let got = to.received.lock().unwrap();
        assert_eq!(got.len(), 1 + d.pages.len());
        assert!(got.iter().all(|g| g.0 == "Finta" && g.2.media.as_deref() == Some("A4")));
        // A 200 punti per pollice un A4 intero.
        let j = lanusb_core::autoshare::pdf::jpeg_info(&d.jpegs(200.0)[0]).unwrap();
        assert_eq!((j.0, j.1), (1654, 2339));
    }

    #[test]
    fn long_words_and_strange_letters() {
        assert!(wrap(&"x".repeat(500), 9.0, false, 100.0).iter().all(|l| width(l, 9.0, false) <= 100.0));
        assert_eq!(glyph(font(false), '写'), glyph(font(false), '?'));
        assert!("ąćęłńóśźżßçñÀřΩЖ€×’–".chars().all(|c| font(false).lookup_glyph_index(c) != 0 && font(true).lookup_glyph_index(c) != 0));
    }
}
