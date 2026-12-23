//! PDF minimo: una fotografia JPEG per pagina, a grandezza naturale. Serve
//! dove il sistema non sa produrre PDF da una scansione (WIA su Windows) e
//! per le foto separate.

/// Larghezza, altezza e componenti (1 grigi, 3 colori) di un JPEG.
pub fn jpeg_info(b: &[u8]) -> Option<(u32, u32, u8)> {
    let mut i = 2;
    if !b.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    loop {
        while *b.get(i)? == 0xFF && *b.get(i + 1)? == 0xFF {
            i += 1;
        }
        if b[i] != 0xFF {
            return None;
        }
        let m = b[i + 1];
        let len = usize::from(u16::from_be_bytes([*b.get(i + 2)?, *b.get(i + 3)?]));
        // SOF0–SOF15, tranne DHT (C4), JPG (C8) e DAC (CC).
        if (0xC0..=0xCF).contains(&m) && ![0xC4, 0xC8, 0xCC].contains(&m) {
            let h = u16::from_be_bytes([*b.get(i + 5)?, *b.get(i + 6)?]);
            let w = u16::from_be_bytes([*b.get(i + 7)?, *b.get(i + 8)?]);
            return Some((w.into(), h.into(), *b.get(i + 9)?));
        }
        i += 2 + len;
    }
}

/// Un PDF con una pagina per JPEG. `None` se un'immagine non è un JPEG.
pub fn from_jpegs(pages: &[Vec<u8>], dpi: u32) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut at = vec![0usize; 3 + pages.len() * 3];
    let kids: String = (0..pages.len()).map(|n| format!("{} 0 R ", 3 + n * 3)).collect();
    at[1] = out.len();
    out.extend(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    at[2] = out.len();
    out.extend(format!("2 0 obj\n<< /Type /Pages /Count {} /Kids [ {kids}] >>\nendobj\n", pages.len()).bytes());
    for (n, jpg) in pages.iter().enumerate() {
        let (w, h, comp) = jpeg_info(jpg)?;
        let pt = |px: u32| f64::from(px) * 72.0 / f64::from(dpi.max(1));
        let (pw, ph) = (pt(w), pt(h));
        let (page, img, cont) = (3 + n * 3, 4 + n * 3, 5 + n * 3);
        at[page] = out.len();
        out.extend(format!("{page} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /I {img} 0 R >> >> /Contents {cont} 0 R >>\nendobj\n").bytes());
        at[img] = out.len();
        let space = match comp {
            1 => "DeviceGray",
            4 => "DeviceCMYK",
            _ => "DeviceRGB",
        };
        out.extend(format!("{img} 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{space} /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", jpg.len()).bytes());
        out.extend(jpg);
        out.extend(b"\nendstream\nendobj\n");
        at[cont] = out.len();
        let c = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /I Do Q");
        out.extend(format!("{cont} 0 obj\n<< /Length {} >>\nstream\n{c}\nendstream\nendobj\n", c.len()).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len()).bytes());
    for o in &at[1..] {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", at.len()).bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_jpeg_header_and_writes_pages() {
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 1, 1, 0xFF, 0xC4, 0, 3, 9, 0xFF, 0xC0, 0, 17, 8];
        j.extend(1200u16.to_be_bytes());
        j.extend(1800u16.to_be_bytes());
        j.extend([3, 0, 0]);
        assert_eq!(jpeg_info(&j), Some((1800, 1200, 3)));
        assert_eq!(jpeg_info(b"BM"), None);
        assert_eq!(jpeg_info(&j[..14]), None);
        let p = from_jpegs(&[j.clone(), j], 300).unwrap();
        let t = String::from_utf8_lossy(&p);
        assert!(t.contains("/Count 2") && t.contains("/MediaBox [0 0 432.00 288.00]"));
        assert!(from_jpegs(&[b"BM".to_vec()], 300).is_none());
    }
}
