//! Nomi di riserva dei dispositivi dall'elenco pubblico usb.ids
//! (circa 24.000 modelli di 3.400 produttori; `data/usb-ids.txt`, licenza
//! BSD-3-Clause). Servono quando il sistema dà solo un nome generico
//! («Dispositivo di input USB») o nessun nome, su Windows, Debian e macOS.

use std::collections::HashMap;
use std::sync::OnceLock;

const IDS: &str = include_str!("../data/usb-ids.txt");

struct Db {
    vendors: HashMap<u16, &'static str>,
    products: HashMap<(u16, u16), &'static str>,
}

fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| {
        let mut vendors = HashMap::new();
        let mut products = HashMap::new();
        let mut vendor = None;
        for line in IDS.lines() {
            if line.starts_with('#') || line.len() < 6 {
                continue;
            }
            if let Some(rest) = line.strip_prefix('\t') {
                if let (Some(v), Ok(p)) = (vendor, u16::from_str_radix(&rest[..4], 16)) {
                    products.insert((v, p), rest[4..].trim());
                }
            } else if let Ok(v) = u16::from_str_radix(&line[..4], 16) {
                vendor = Some(v);
                vendors.insert(v, line[4..].trim());
            }
        }
        Db { vendors, products }
    })
}

/// Produttore, es. 0x04b8 → «Seiko Epson Corp.».
pub fn vendor(vid: u16) -> Option<&'static str> {
    db().vendors.get(&vid).copied()
}

/// Modello, es. (0x04b8, 0x012c) → «GT-X900 [Perfection V700 Photo]».
pub fn product(vid: u16, pid: u16) -> Option<&'static str> {
    db().products.get(&(vid, pid)).copied()
}

/// Marca breve dal nome del produttore: «Seiko Epson Corp.» → «Epson»,
/// «Logitech, Inc.» → «Logitech», «Hewlett-Packard» → «Hewlett-Packard».
pub fn brand(vendor: &str) -> String {
    const NOISE: &[&str] = &["corp", "corp.", "corporation", "inc", "inc.", "co.", "co", "ltd", "ltd.", "llc", "gmbh", "ag", "s.a.", "b.v.", "technology", "technologies", "electronics", "international", "co.,", "a/s", "oy", "ab"];
    let words: Vec<&str> = vendor.split(|c: char| c.is_whitespace() || c == ',').filter(|w| !w.is_empty()).filter(|w| !NOISE.contains(&w.to_lowercase().as_str())).collect();
    match words.as_slice() {
        ["Seiko", "Epson", ..] => "Epson".into(),
        [] => vendor.trim().to_string(),
        [one] => one.to_string(),
        [a, b, ..] if a.len() <= 3 => format!("{a} {b}"),
        [a, ..] => a.to_string(),
    }
}

/// Nome da mostrare: marca + modello (il nome tra parentesi quadre, se c'è,
/// è quello commerciale: «GT-X900 [Perfection V700 Photo]» → «Perfection V700 Photo»).
pub fn display_name(vid: u16, pid: u16) -> Option<String> {
    let p = product(vid, pid)?;
    let p = match (p.find('['), p.rfind(']')) {
        (Some(a), Some(b)) if b > a + 1 => &p[a + 1..b],
        _ => p,
    };
    let Some(v) = vendor(vid) else { return Some(p.to_string()) };
    let b = brand(v);
    Some(if p.to_lowercase().contains(&b.to_lowercase()) { p.to_string() } else { format!("{b} {p}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_devices() {
        assert!(vendor(0x046d).unwrap().starts_with("Logitech"));
        assert_eq!(brand("Seiko Epson Corp."), "Epson");
        assert_eq!(brand("Logitech, Inc."), "Logitech");
        let n = display_name(0x04b8, 0x012c).unwrap();
        assert!(n.contains("V700"), "{n}");
        assert!(db().products.len() > 20_000);
        assert_eq!(display_name(0xffff, 0xfffe), None);
    }
}
