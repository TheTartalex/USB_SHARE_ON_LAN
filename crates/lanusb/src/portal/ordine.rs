//! L'ordine delle foto di un lavoro, e i gruppi in cui il negozio le divide
//! («Chiesa», «Ristorante»). Sta in `ordine.json` accanto alle foto: tablet,
//! telefono, riepilogo e ZIP lo seguono tutti.

use super::guests::{gone, items, short, Guests, Item, Kind};
use super::{fail, ApiErr};
use crate::server::Server;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::Path as FsPath;
use std::sync::Arc;

const FILE: &str = "ordine.json";
const MAX_GROUPS: usize = 100;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Vuoto: foto senza gruppo.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// Cresce a ogni modifica: i tablet aperti si allineano.
    #[serde(default)]
    pub rev: u32,
    #[serde(default)]
    pub sections: Vec<Section>,
}

/// Un gruppo per chi guarda: il nome e quante delle prossime foto sono sue.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub name: String,
    pub n: usize,
}

impl Layout {
    pub fn read(dir: &FsPath) -> Self {
        std::fs::read(dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    /// Le foto nell'ordine del negozio. Quelle aggiunte dopo stanno in fondo,
    /// senza gruppo, per nome. Senza gruppi l'elenco dei gruppi è vuoto.
    pub fn arrange(&self, files: Vec<Item>) -> (Vec<Item>, Vec<Group>) {
        let mut left: HashMap<String, Item> = HashMap::with_capacity(files.len());
        let names: Vec<String> = files.iter().map(|f| f.name.clone()).collect();
        left.extend(files.into_iter().map(|f| (f.name.clone(), f)));
        let mut out = Vec::with_capacity(names.len());
        let mut groups: Vec<Group> = Vec::new();
        let rest = Section { name: String::new(), files: names };
        for s in self.sections.iter().chain([&rest]) {
            let from = out.len();
            out.extend(s.files.iter().filter_map(|f| left.remove(f)));
            match (out.len() - from, groups.last_mut()) {
                (0, _) => {}
                (n, Some(g)) if g.name == s.name => g.n += n,
                (n, _) => groups.push(Group { name: s.name.clone(), n }),
            }
        }
        if groups.iter().all(|g| g.name.is_empty()) {
            groups.clear();
        }
        (out, groups)
    }
}

/// Nomi puliti, ogni foto una volta sola, gruppi con lo stesso nome uniti.
fn tidy(sections: Vec<Section>, have: &[Item]) -> Vec<Section> {
    let real: HashSet<&str> = have.iter().map(|f| f.name.as_str()).collect();
    let mut seen = HashSet::new();
    let mut out: Vec<Section> = Vec::new();
    for s in sections {
        let name = short(&s.name.replace('\n', " "), 40);
        let files: Vec<String> = s.files.into_iter().filter(|f| real.contains(f.as_str()) && seen.insert(f.clone())).collect();
        if files.is_empty() {
            continue;
        }
        match out.iter().position(|o| o.name == name) {
            Some(i) => out[i].files.extend(files),
            // Oltre il massimo restano in fondo, senza gruppo.
            None if out.len() >= MAX_GROUPS => {}
            None => out.push(Section { name, files }),
        }
    }
    out
}

impl Guests {
    pub fn layout(&self, id: &str) -> Layout {
        self.dir(id).map(|d| Layout::read(&d)).unwrap_or_default()
    }

    /// Le foto consegnate in un lavoro, come le vede il cliente.
    pub fn photos(&self, id: &str) -> Option<(Vec<Item>, Vec<Group>)> {
        Some(self.layout(id).arrange(items(&self.folder(id, "")?)))
    }
}

/// Dove finisce una foto nello ZIP: una cartella per gruppo.
pub fn zip_folder(name: &str) -> String {
    let n: String = name.chars().map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c }).collect();
    let n = n.trim().trim_end_matches('.').trim();
    if n.is_empty() { String::new() } else { format!("{n}/") }
}

// ------------------------------------------------------- ora di scatto

/// «2026-05-10T10:12:33.120»: si ordina da sola, senza fusi orari.
fn taken(p: &FsPath) -> Option<String> {
    let mut b = Vec::new();
    std::fs::File::open(p).ok()?.take(256 << 10).read_to_end(&mut b).ok()?;
    // JPEG e HEIC portano un blocco «Exif»; RAW e TIFF cominciano così.
    let t = if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") { &b[..] } else { &b[b.windows(6).position(|w| w == b"Exif\0\0")? + 6..] };
    date_of(t)
}

fn date_of(t: &[u8]) -> Option<String> {
    let le = t.starts_with(b"II");
    let n16 = |i: usize| t.get(i..i.checked_add(2)?).map(|b| if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let n32 = |i: usize| t.get(i..i.checked_add(4)?).map(|b| if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } as usize);
    let find = |ifd: usize, tag: u16| (0..n16(ifd)? as usize).map(|k| ifd + 2 + k * 12).find(|e| n16(*e) == Some(tag));
    let text = |e: usize| {
        let n = n32(e + 4)?.min(64);
        let at = if n <= 4 { e + 8 } else { n32(e + 8)? };
        t.get(at..at.checked_add(n)?).map(|b| String::from_utf8_lossy(b).trim_matches(['\0', ' ']).to_string())
    };
    let top = n32(4)?;
    let exif = find(top, 0x8769).and_then(|e| n32(e + 8));
    let d = exif.and_then(|x| find(x, 0x9003)).or_else(|| find(top, 0x0132)).and_then(text)?;
    // «2026:05:10 10:12:33»
    let c: Vec<u32> = d.split([':', ' ']).map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [y, m, d, h, mi, s] = c[..] else { return None };
    if !(1970..=2200).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    // I centesimi tengono in ordine le raffiche.
    let sub: String = exif.and_then(|x| find(x, 0x9291)).and_then(text).unwrap_or_default().chars().take_while(char::is_ascii_digit).take(3).collect();
    Some(format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}.{sub:0<3}"))
}

// ------------------------------------------------------------ dai PC

pub fn routes() -> axum::Router<Arc<Server>> {
    axum::Router::new().route("/api/v1/guests/{id}/layout", get(show).put(save))
}

async fn show(State(s): State<Arc<Server>>, Path(id): Path<String>) -> Result<Json<serde_json::Value>, ApiErr> {
    let g = s.guests();
    g.get(&id).filter(|l| l.kind == Kind::Give).ok_or_else(gone)?;
    let dir = g.folder(&id, "").ok_or_else(gone)?;
    let (files, groups) = g.photos(&id).ok_or_else(gone)?;
    let files = tokio::task::spawn_blocking(move || files.into_iter().map(|f| serde_json::json!({ "taken": taken(&dir.join(&f.name)), "name": f.name, "size": f.size })).collect::<Vec<_>>())
        .await
        .map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "files": files, "groups": groups })))
}

#[derive(Deserialize)]
struct Save {
    sections: Vec<Section>,
}

async fn save(State(s): State<Arc<Server>>, Path(id): Path<String>, Json(b): Json<Save>) -> Result<StatusCode, ApiErr> {
    let g = s.guests();
    g.get(&id).filter(|l| l.kind == Kind::Give).ok_or_else(gone)?;
    let (dir, have) = (g.dir(&id).ok_or_else(gone)?, items(&g.folder(&id, "").ok_or_else(gone)?));
    let l = Layout { rev: Layout::read(&dir).rev.wrapping_add(1), sections: tidy(b.sections, &have) };
    let io = |e: std::io::Error| fail(StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    lanusb_core::fsutil::write_atomic(&dir.join(FILE), &serde_json::to_vec(&l).map_err(|e| io(e.into()))?).map_err(io)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn it(n: &[&str]) -> Vec<Item> {
        n.iter().map(|n| Item { name: (*n).into(), size: 1 }).collect()
    }

    fn sec(name: &str, f: &[&str]) -> Section {
        Section { name: name.into(), files: f.iter().map(|f| (*f).into()).collect() }
    }

    fn seen(l: &Layout, f: &[&str]) -> (String, Vec<(String, usize)>) {
        let (f, g) = l.arrange(it(f));
        (f.into_iter().map(|f| f.name).collect::<Vec<_>>().join(" "), g.into_iter().map(|g| (g.name, g.n)).collect())
    }

    #[test]
    fn photos_follow_the_shop() {
        let l = Layout { rev: 1, sections: vec![sec("Chiesa", &["c", "a", "tolta"]), sec("Festa", &["b"])] };
        // «d» è arrivata dopo: in fondo, senza gruppo.
        assert_eq!(seen(&l, &["a", "b", "c", "d"]), ("c a b d".into(), vec![("Chiesa".into(), 2), ("Festa".into(), 1), (String::new(), 1)]));
        // Solo un ordine, senza gruppi; o niente del tutto.
        assert_eq!(seen(&Layout { rev: 1, sections: vec![sec("", &["b", "a"])] }, &["a", "b", "c"]), ("b a c".into(), vec![]));
        assert_eq!(seen(&Layout::default(), &["a", "b"]), ("a b".into(), vec![]));
    }

    #[test]
    fn groups_are_tidy() {
        let s = tidy(vec![sec(" Chiesa ", &["a", "a", "x"]), sec("Vuoto", &[]), sec("Festa", &["b", "a"]), sec("Chiesa", &["c"])], &it(&["a", "b", "c"]));
        assert_eq!(s, [sec("Chiesa", &["a", "c"]), sec("Festa", &["b"])]);
        assert_eq!((zip_folder("Chiesa / altare."), zip_folder(""), zip_folder("..")), ("Chiesa _ altare/".into(), String::new(), String::new()));
    }

    #[test]
    fn the_time_of_a_shot() {
        // IFD0 → ExifIFD con ora di scatto e centesimi.
        let mut t = b"II*\0\x08\0\0\0\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0".to_vec();
        t.extend(b"\x02\0\x03\x90\x02\0\x14\0\0\0\x38\0\0\0\x91\x92\x02\0\x03\0\0\0\x34\x32\0\0\0\0\0\0");
        t.extend(b"2026:05:10 10:12:33\0");
        assert_eq!(date_of(&t).as_deref(), Some("2026-05-10T10:12:33.420"));
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.jpg");
        std::fs::write(&p, [&b"\xFF\xD8\xFF\xE1\0\x50Exif\0\0"[..], &t].concat()).unwrap();
        assert_eq!(taken(&p).as_deref(), Some("2026-05-10T10:12:33.420"));
        // Rovinati: nessuna ora, nessun blocco.
        for n in 0..t.len() {
            let _ = date_of(&t[..n]);
            let mut x = t.clone();
            x[n] = 0xFF;
            let _ = date_of(&x);
        }
        std::fs::write(&p, b"niente").unwrap();
        assert_eq!(taken(&p), None);
    }
}
