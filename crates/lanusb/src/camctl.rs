//! **Regolazioni della webcam** (luminosità, contrasto, saturazione,
//! nitidezza, esposizione, messa a fuoco...) lette e cambiate direttamente
//! nella webcam (Linux, V4L2): non costano niente al processore del server
//! e valgono per tutti quelli che guardano e per le registrazioni.
//!
//! Le scelte si salvano per dispositivo e si rimettono ogni volta che la
//! cattura riparte (la webcam le dimentica quando si scollega).
//! Su Windows e macOS il server non le offre: la finestra regola allora
//! l'immagine solo sul PC che guarda.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Una regolazione della webcam.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Control {
    pub id: u32,
    /// Nome dato dal driver, o quello italiano per le regolazioni comuni.
    pub name: String,
    /// «int», «bool» o «menu».
    pub kind: String,
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
    pub value: i32,
    /// Non regolabile adesso (es. esposizione con quella automatica accesa).
    pub inactive: bool,
    /// Voci dei menu: (valore, nome).
    #[serde(default)]
    pub menu: Vec<(i32, String)>,
}

const CID_BASE: u32 = 0x0098_0900;
const CID_CAMERA: u32 = 0x009a_0900;

/// Regolazioni comuni: nome italiano e ordine nella finestra.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const KNOWN: &[(u32, &str, &str)] = &[
    (CID_BASE, "Luminosità", "Brightness"),
    (CID_BASE + 1, "Contrasto", "Contrast"),
    (CID_BASE + 2, "Saturazione", "Saturation"),
    (CID_BASE + 27, "Nitidezza", "Sharpness"),
    (CID_BASE + 16, "Gamma", "Gamma"),
    (CID_BASE + 3, "Tonalità", "Hue"),
    (CID_BASE + 19, "Guadagno", "Gain"),
    (CID_BASE + 28, "Compensazione controluce", "Backlight compensation"),
    (CID_BASE + 12, "Bilanciamento del bianco automatico", "Automatic white balance"),
    (CID_BASE + 26, "Temperatura del bianco", "White balance temperature"),
    (CID_CAMERA + 1, "Esposizione automatica", "Auto exposure"),
    (CID_CAMERA + 2, "Esposizione", "Exposure"),
    (CID_CAMERA + 3, "Esposizione: meno fps al buio", "Exposure: fewer fps in the dark"),
    (CID_BASE + 24, "Frequenza della rete elettrica (sfarfallio)", "Power line frequency (flicker)"),
    (CID_CAMERA + 12, "Messa a fuoco automatica", "Autofocus"),
    (CID_CAMERA + 10, "Messa a fuoco", "Focus"),
    (CID_CAMERA + 13, "Zoom", "Zoom"),
    (CID_CAMERA + 8, "Panoramica", "Pan"),
    (CID_CAMERA + 9, "Inclinazione", "Tilt"),
];

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn known(id: u32) -> Option<(usize, &'static str)> {
    KNOWN.iter().position(|k| k.0 == id).map(|i| (i, if lanusb_core::i18n::italian() { KNOWN[i].1 } else { KNOWN[i].2 }))
}

/// Voci dei menu più comuni in italiano.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn menu_name(s: &str) -> String {
    if !lanusb_core::i18n::italian() {
        return s.to_string();
    }
    match s {
        "Manual Mode" => "Manuale".into(),
        "Aperture Priority Mode" => "Automatica".into(),
        "Shutter Priority Mode" => "Priorità ai tempi".into(),
        "Auto Mode" => "Automatica (tutto)".into(),
        "Disabled" => "Spenta".into(),
        "Auto" => "Automatica".into(),
        other => other.to_string(),
    }
}

/// Ordina: prima le regolazioni comuni (luminosità, contrasto...).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sort(v: &mut [Control]) {
    v.sort_by_key(|c| known(c.id).map_or(usize::MAX, |k| k.0));
}

#[cfg(target_os = "linux")]
mod v4l2 {
    use super::Control;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::path::Path;

    #[repr(C)]
    #[derive(Default)]
    pub(super) struct QueryCtrl {
        pub id: u32,
        pub kind: u32,
        pub name: [u8; 32],
        pub minimum: i32,
        pub maximum: i32,
        pub step: i32,
        pub default_value: i32,
        pub flags: u32,
        pub reserved: [u32; 2],
    }

    #[repr(C, packed)]
    #[derive(Default)]
    pub(super) struct QueryMenu {
        pub id: u32,
        pub index: u32,
        pub name: [u8; 32],
        pub reserved: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Ctrl {
        id: u32,
        value: i32,
    }

    const fn iowr(nr: u32, size: usize) -> u32 {
        (3 << 30) | ((size as u32) << 16) | ((b'V' as u32) << 8) | nr
    }
    const QUERYCTRL: u32 = iowr(36, std::mem::size_of::<QueryCtrl>());
    const QUERYMENU: u32 = iowr(37, std::mem::size_of::<QueryMenu>());
    const G_CTRL: u32 = iowr(27, std::mem::size_of::<Ctrl>());
    const S_CTRL: u32 = iowr(28, std::mem::size_of::<Ctrl>());
    const FLAG_NEXT: u32 = 0x8000_0000;
    const FLAG_DISABLED: u32 = 0x0001;
    const FLAG_READ_ONLY: u32 = 0x0004;
    const FLAG_INACTIVE: u32 = 0x0010;
    const FLAG_WRITE_ONLY: u32 = 0x0040;
    const TYPE_INT: u32 = 1;
    const TYPE_BOOL: u32 = 2;
    const TYPE_MENU: u32 = 3;

    fn open(node: &Path) -> std::io::Result<std::fs::File> {
        std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(node)
    }

    fn ioctl<T>(f: &std::fs::File, req: u32, arg: &mut T) -> std::io::Result<()> {
        // SAFETY: `arg` è la struttura che il kernel si aspetta per `req`.
        let r = unsafe { libc::ioctl(f.as_raw_fd(), req as _, arg as *mut T) };
        if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
    }

    fn text(b: &[u8]) -> String {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..end]).trim().to_string()
    }

    pub fn list(node: &Path) -> std::io::Result<Vec<Control>> {
        let f = open(node)?;
        let mut out = Vec::new();
        let mut id = 0u32;
        loop {
            let mut q = QueryCtrl { id: id | FLAG_NEXT, ..Default::default() };
            if ioctl(&f, QUERYCTRL, &mut q).is_err() {
                break;
            }
            id = q.id;
            if q.flags & (FLAG_DISABLED | FLAG_READ_ONLY | FLAG_WRITE_ONLY) != 0 || !matches!(q.kind, TYPE_INT | TYPE_BOOL | TYPE_MENU) {
                continue;
            }
            let mut c = Ctrl { id: q.id, value: 0 };
            let value = if ioctl(&f, G_CTRL, &mut c).is_ok() { c.value } else { q.default_value };
            let mut menu = Vec::new();
            if q.kind == TYPE_MENU {
                for i in q.minimum.max(0)..=q.maximum.min(64) {
                    let mut m = QueryMenu { id: q.id, index: i as u32, ..Default::default() };
                    if ioctl(&f, QUERYMENU, &mut m).is_ok() {
                        let name = m.name;
                        menu.push((i, super::menu_name(&text(&name))));
                    }
                }
            }
            let name = super::known(q.id).map(|k| k.1.to_string()).unwrap_or_else(|| text(&q.name));
            out.push(Control {
                id: q.id,
                name,
                kind: match q.kind {
                    TYPE_BOOL => "bool",
                    TYPE_MENU => "menu",
                    _ => "int",
                }
                .into(),
                min: q.minimum,
                max: q.maximum,
                step: q.step.max(1),
                default: q.default_value,
                value,
                inactive: q.flags & FLAG_INACTIVE != 0,
                menu,
            });
        }
        Ok(out)
    }

    pub fn set(node: &Path, id: u32, value: i32) -> std::io::Result<()> {
        let f = open(node)?;
        ioctl(&f, S_CTRL, &mut Ctrl { id, value })
    }
}

/// Regolazioni della webcam al nodo `node` (/dev/videoN).
pub fn list(node: &Path) -> Result<Vec<Control>, String> {
    #[cfg(target_os = "linux")]
    {
        let mut v = v4l2::list(node).map_err(|e| lanusb_core::tr!(format!("regolazioni della webcam non leggibili: {e}"), format!("webcam controls unreadable: {e}")))?;
        sort(&mut v);
        Ok(v)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = node;
        Err(lanusb_core::tr!("regolazioni della webcam dal server solo su Linux", "webcam controls from the server on Linux only").into())
    }
}

/// Cambia una regolazione (riletta poi con [`list`]).
pub fn set(node: &Path, id: u32, value: i32) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        v4l2::set(node, id, value).map_err(|e| lanusb_core::tr!(format!("regolazione non accettata dalla webcam: {e}"), format!("control not accepted by the webcam: {e}")))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (node, id, value);
        Err(lanusb_core::tr!("regolazioni della webcam dal server solo su Linux", "webcam controls from the server on Linux only").into())
    }
}

/// Scelte salvate, per dispositivo: id della regolazione → valore.
pub struct Saved {
    path: PathBuf,
    map: Mutex<HashMap<String, BTreeMap<u32, i32>>>,
}

impl Saved {
    pub fn new(data_dir: &Path) -> Self {
        let path = data_dir.join("webcam-regolazioni.json");
        let map = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { path, map: Mutex::new(map) }
    }

    fn save(&self, m: &HashMap<String, BTreeMap<u32, i32>>) {
        if let Err(e) = lanusb_core::fsutil::write_atomic(&self.path, &serde_json::to_vec_pretty(m).unwrap_or_default()) {
            tracing::warn!("regolazioni delle webcam non salvate: {e}");
        }
    }

    pub fn get(&self, key: &str) -> BTreeMap<u32, i32> {
        self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(key).cloned().unwrap_or_default()
    }

    pub fn put(&self, key: &str, id: u32, value: i32) {
        let mut m = self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.entry(key.to_string()).or_default().insert(id, value);
        self.save(&m);
    }

    pub fn clear(&self, key: &str) {
        let mut m = self.map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if m.remove(key).is_some() {
            self.save(&m);
        }
    }
}

/// Rimette nella webcam le scelte salvate (prima le automatiche: spente,
/// lasciano regolare i valori manuali).
pub fn apply(node: &Path, saved: &BTreeMap<u32, i32>) {
    if saved.is_empty() {
        return;
    }
    let autos = [CID_BASE + 12, CID_CAMERA + 1, CID_CAMERA + 12];
    let (first, rest): (Vec<_>, Vec<_>) = saved.iter().partition(|(id, _)| autos.contains(id));
    for (id, v) in first.into_iter().chain(rest) {
        if let Err(e) = set(node, *id, *v) {
            tracing::info!("webcam {}: regolazione {id:#x} non rimessa: {e}", node.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_and_saving() {
        let c = |id: u32| Control { id, name: String::new(), kind: "int".into(), min: 0, max: 10, step: 1, default: 5, value: 5, inactive: false, menu: vec![] };
        let mut v = vec![c(0x1234), c(CID_BASE + 1), c(CID_BASE)];
        sort(&mut v);
        assert_eq!(v.iter().map(|c| c.id).collect::<Vec<_>>(), vec![CID_BASE, CID_BASE + 1, 0x1234]);
        let dir = tempfile::tempdir().unwrap();
        let s = Saved::new(dir.path());
        s.put("cam", CID_BASE, 7);
        assert_eq!(Saved::new(dir.path()).get("cam").get(&CID_BASE), Some(&7));
        s.clear("cam");
        assert!(Saved::new(dir.path()).get("cam").is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn kernel_struct_sizes() {
        assert_eq!(std::mem::size_of::<v4l2::QueryCtrl>(), 68);
        assert_eq!(std::mem::size_of::<v4l2::QueryMenu>(), 44);
    }
}
