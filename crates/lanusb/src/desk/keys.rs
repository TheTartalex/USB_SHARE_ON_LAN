//! Codici dei tasti fisici: in rete vanno quelli di Linux (evdev), su
//! Windows si traducono nei codici di scansione della tastiera.

/// evdev → (codice di scansione, prefisso E0) per i tasti con il prefisso.
const EXT: &[(u16, u16)] = &[
    (96, 0x1C),  // Invio del tastierino
    (97, 0x1D),  // Ctrl destro
    (98, 0x35),  // / del tastierino
    (99, 0x37),  // Stamp
    (100, 0x38), // AltGr
    (102, 0x47), // Home
    (103, 0x48), // su
    (104, 0x49), // Pag su
    (105, 0x4B), // sinistra
    (106, 0x4D), // destra
    (107, 0x4F), // Fine
    (108, 0x50), // giù
    (109, 0x51), // Pag giù
    (110, 0x52), // Ins
    (111, 0x53), // Canc
    (113, 0x20), // muto
    (114, 0x2E), // volume giù
    (115, 0x30), // volume su
    (125, 0x5B), // Windows sinistro
    (126, 0x5C), // Windows destro
    (127, 0x5D), // menu
    (163, 0x19), // brano successivo
    (164, 0x22), // riproduci
    (165, 0x10), // brano precedente
    (166, 0x24), // ferma
];

/// Bloc Num ha il prefisso, Pausa no: al contrario di quanto si direbbe.
pub const NUMLOCK: u16 = 69;
pub const PAUSE: u16 = 119;

pub const HOME: u16 = 102;
pub const CTRL: [u16; 2] = [29, 97];
pub const ALT: [u16; 2] = [56, 100];

/// (codice, prefisso E0) di Windows per un tasto.
pub fn to_scan(k: u16) -> Option<(u16, bool)> {
    match k {
        NUMLOCK => Some((0x45, true)),
        PAUSE => Some((0x45, false)),
        1..=83 | 86..=88 => Some((k, false)),
        89 => Some((0x73, false)),
        92 => Some((0x79, false)),
        93 => Some((0x70, false)),
        94 => Some((0x7B, false)),
        124 => Some((0x7D, false)),
        183..=193 => Some((k - 183 + 0x64, false)),
        194 => Some((0x76, false)),
        _ => EXT.iter().find(|e| e.0 == k).map(|e| (e.1, true)),
    }
}

pub fn from_scan(scan: u16, ext: bool) -> Option<u16> {
    if ext {
        return if scan == 0x45 { Some(NUMLOCK) } else { EXT.iter().find(|e| e.1 == scan).map(|e| e.0) };
    }
    match scan {
        0x45 => Some(PAUSE),
        1..=83 | 0x56..=0x58 => Some(scan),
        0x64..=0x6E => Some(scan - 0x64 + 183),
        0x76 => Some(194),
        0x73 => Some(89),
        0x79 => Some(92),
        0x70 => Some(93),
        0x7B => Some(94),
        0x7D => Some(124),
        _ => None,
    }
}

/// Tasti che tenuti premuti non si ripetono.
pub fn modifier(k: u16) -> bool {
    matches!(k, 29 | 97 | 42 | 54 | 56 | 100 | 125 | 126 | 58 | NUMLOCK | 70)
}
