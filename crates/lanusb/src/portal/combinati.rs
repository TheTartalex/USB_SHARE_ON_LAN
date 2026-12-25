//! Prodotti combinati: la stampa e il file della stessa foto costano meno
//! che presi da soli. Il negozio scrive il prezzo insieme, lo sconto, o
//! quanto vale il secondo quando si aggiunge al primo.

use super::guests::{short, Format, Line};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const MAX: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    /// Il prezzo dei due insieme.
    #[default]
    Total,
    /// Quanto si toglie dalla somma.
    Off,
    /// Quanto costa `b` quando si aggiunge ad `a`.
    Add,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Combo {
    /// Vuoto: qualsiasi altro formato.
    #[serde(default)]
    pub a: String,
    pub b: String,
    #[serde(default)]
    pub how: How,
    /// Centesimi.
    pub amount: u32,
}

/// Una coppia con il conto già fatto, dalla più conveniente.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Pair {
    pub a: String,
    pub b: String,
    pub price: u32,
    pub off: u32,
}

/// Quello che un cliente risparmia su una foto, al prezzo di quando ha scelto.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Deal {
    pub file: String,
    pub a: String,
    pub b: String,
    pub n: u32,
    /// Centesimi in meno per ogni coppia.
    pub off: u32,
}

/// «15x20» e «15 × 20» sono lo stesso formato.
fn key(t: &str) -> String {
    t.to_lowercase().replace('×', "x").split_whitespace().collect()
}

/// Un file non si stampa e non serve due volte: si capisce dal nome.
pub fn is_digital(name: &str) -> bool {
    const FILE: &[&str] = &["file", "files", "jpg", "jpeg", "download", "datei", "dateien", "fichier", "fichiers", "archivo", "archivos", "ficheiro", "ficheiros", "bestand", "bestanden", "plik", "pliki"];
    const DIGITAL: &[&str] = &["digital", "numérique", "numerique", "digitaal", "cyfrow"];
    const PRINT: &[&str] = &["stamp", "print", "druck", "abzug", "tirage", "impres", "copia", "afdruk", "odbitk"];
    let n = name.to_lowercase();
    let words = || n.split(|c: char| !c.is_alphanumeric());
    words().any(|w| FILE.contains(&w)) || (words().any(|w| DIGITAL.iter().any(|d| w.starts_with(d))) && !n.contains(|c: char| c.is_ascii_digit()) && !PRINT.iter().any(|p| n.contains(p)))
}

/// «Qualsiasi altro + File digitale», in una delle lingue di LanUSB.
fn is_any(t: &str) -> bool {
    const ANY: &[&str] = &["*", "qualsiasi", "qualunque", "ogni", "any", "beliebig", "jede", "tout", "n’importe", "n'importe", "cualquier", "qualquer", "elk", "willekeurig", "dowoln", "każd"];
    let t = t.trim().to_lowercase();
    ANY.iter().any(|a| t.starts_with(a))
}

/// Una riga «15×20 + File digitale» che parla di due formati dell'elenco.
/// Il «+» può stare anche dentro un nome: si provano tutti.
pub fn read(label: &str, names: &[String], how: How, amount: u32) -> Option<Combo> {
    let find = |t: &str| names.iter().find(|n| key(n) == key(t)).cloned();
    label.match_indices('+').find_map(|(i, _)| {
        let (a, b) = (label[..i].trim(), label[i + 1..].trim());
        let b = find(b)?;
        let a = find(a).or_else(|| is_any(a).then(String::new))?;
        Some(Combo { a, b, how, amount })
    })
}

/// Formati veri, una volta sola, e i combinati che li usano. Una riga dei
/// formati scritta «A + B = 7» diventa un combinato.
pub fn tidy(formats: Vec<Format>, combos: Vec<Combo>) -> (Vec<Format>, Vec<Combo>) {
    let names: Vec<String> = formats.iter().map(|f| short(&f.name.replace('\n', " "), 40)).filter(|n| !n.is_empty()).collect();
    let prices: HashMap<String, u32> = formats.iter().filter_map(|f| Some((key(&short(&f.name, 40)), f.price?))).collect();
    let mut found = Vec::new();
    let formats = formats
        .into_iter()
        .filter(|f| {
            let Some(p) = f.price else { return true };
            let Some(mut c) = read(&f.name, &names, How::Total, p) else { return true };
            // Meno di uno dei due da solo non può essere il prezzo di entrambi:
            // è quanto vale l'aggiunta (Excel toglie il «+» davanti ai numeri).
            let of = |n: &str| prices.get(&key(n)).copied().unwrap_or(0);
            if c.a.is_empty() || p < of(&c.a).max(of(&c.b)) {
                c.how = How::Add;
            }
            found.push(c);
            false
        })
        .collect();
    let formats = super::negozio::clean_formats(formats);
    let real = |t: &str| formats.iter().find(|f| key(&f.name) == key(t)).map(|f| f.name.clone());
    let mut out: Vec<Combo> = Vec::new();
    for c in combos.into_iter().chain(found).take(MAX) {
        let Some(b) = real(&c.b) else { continue };
        let a = if c.a.is_empty() { String::new() } else if let Some(a) = real(&c.a) { a } else { continue };
        if (c.amount == 0 && c.how != How::Add) || out.iter().any(|o| (o.a == a && o.b == b) || (o.a == b && o.b == a)) {
            continue;
        }
        out.push(Combo { a, b, ..c });
    }
    (formats, out)
}

/// Le coppie che fanno risparmiare davvero.
pub fn pairs(formats: &[Format], combos: &[Combo]) -> Vec<Pair> {
    let price = |n: &str| formats.iter().find(|f| f.name == n).and_then(|f| f.price);
    let mut out: Vec<Pair> = Vec::new();
    // Prima le coppie scritte per esteso: valgono più di «qualsiasi altro».
    let (any, exact): (Vec<_>, Vec<_>) = combos.iter().partition(|c| c.a.is_empty());
    let mut done: Vec<(String, String)> = Vec::new();
    for c in exact.into_iter().chain(any) {
        let firsts: Vec<&str> = if c.a.is_empty() { formats.iter().map(|f| f.name.as_str()).filter(|n| *n != c.b).collect() } else { vec![&c.a] };
        for a in firsts {
            let (Some(pa), Some(pb)) = (price(a), price(&c.b)) else { continue };
            if done.iter().any(|(x, y)| (x == a && *y == c.b) || (*x == c.b && y == a)) {
                continue;
            }
            done.push((a.into(), c.b.clone()));
            let sum = pa.saturating_add(pb);
            let total = match c.how {
                How::Total => c.amount,
                How::Off => sum.saturating_sub(c.amount),
                How::Add => pa.saturating_add(c.amount),
            };
            if total < sum {
                out.push(Pair { a: a.into(), b: c.b.clone(), price: total, off: sum - total });
            }
        }
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.off));
    out
}

/// Foto per foto, le coppie che ci stanno nelle copie chieste. Lo stesso
/// conto lo fanno il tablet (`tablet.js`) e il telefono (`guest.js`).
pub fn deals(order: &[Line], pairs: &[Pair]) -> Vec<Deal> {
    let mut files: Vec<&str> = Vec::new();
    for l in order {
        if !files.contains(&l.file.as_str()) {
            files.push(&l.file);
        }
    }
    let mut out = Vec::new();
    for file in files {
        let mut left: HashMap<&str, u32> = order.iter().filter(|l| l.file == file).map(|l| (l.format.as_str(), l.copies)).collect();
        for p in pairs {
            let of = |n: &str| left.get(n).copied().unwrap_or(0);
            let n = if p.a == p.b { of(&p.a) / 2 } else { of(&p.a).min(of(&p.b)) };
            if n > 0 {
                for x in [&p.a, &p.b] {
                    *left.get_mut(x.as_str()).expect("n > 0") -= n;
                }
                out.push(Deal { file: file.into(), a: p.a.clone(), b: p.b.clone(), n, off: p.off });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: &str, p: u32) -> Format {
        Format { name: n.into(), price: Some(p), ..Default::default() }
    }

    fn order(l: &[(&str, &str, u32)]) -> Vec<Line> {
        l.iter().map(|(file, f, n)| Line { file: (*file).into(), format: (*f).into(), copies: *n, price: Some(500) }).collect()
    }

    fn c(a: &str, b: &str, how: How, amount: u32) -> Combo {
        Combo { a: a.into(), b: b.into(), how, amount }
    }

    #[test]
    fn a_print_and_its_file_cost_less_together() {
        let fs = [f("15×20", 500), f("File digitale", 500)];
        // Tre modi di dire la stessa cosa.
        for (how, n) in [(How::Total, 700), (How::Off, 300), (How::Add, 200)] {
            assert_eq!(pairs(&fs, &[c("15×20", "File digitale", how, n)]), [Pair { a: "15×20".into(), b: "File digitale".into(), price: 700, off: 300 }]);
        }
        let p = pairs(&fs, &[c("15×20", "File digitale", How::Total, 700)]);
        // Conta la stessa foto: la stampa di una e il file di un'altra no.
        let d = deals(&order(&[("a", "15×20", 3), ("a", "File digitale", 1), ("b", "15×20", 1), ("c", "File digitale", 1)]), &p);
        assert_eq!(d.iter().map(|d| (d.file.as_str(), d.n, d.off)).collect::<Vec<_>>(), [("a", 1, 300)]);
        // Un prezzo insieme più alto della somma non si applica.
        assert!(pairs(&fs, &[c("15×20", "File digitale", How::Total, 1200)]).is_empty());
    }

    #[test]
    fn a_file_added_to_any_print() {
        let fs = [f("10×15", 100), f("15×20", 500), f("File", 500), Format { name: "Tela".into(), ..Default::default() }];
        let p = pairs(&fs, &[c("", "File", How::Add, 200), c("File", "15×20", How::Total, 600)]);
        // Quella scritta per esteso vince; senza prezzo non c'è niente da scontare.
        assert_eq!(p.iter().map(|p| (p.a.as_str(), p.b.as_str(), p.off)).collect::<Vec<_>>(), [("File", "15×20", 400), ("10×15", "File", 300)]);
        // Il file è uno solo: si abbina dove conviene di più.
        let d = deals(&order(&[("a", "10×15", 1), ("a", "15×20", 1), ("a", "File", 1)]), &p);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].off, 400);
        // Anche due copie uguali possono costare meno.
        let p = pairs(&fs, &[c("15×20", "15×20", How::Total, 800)]);
        assert_eq!(deals(&order(&[("a", "15×20", 5)]), &p)[0].n, 2);
    }

    #[test]
    fn a_line_with_a_plus_is_a_combination() {
        let (fs, cs) = tidy(vec![f("15×20", 500), f("File digitale", 500), f("15x20 + file digitale", 700), f("Cornice + vetro", 900), f("qualsiasi altro + File digitale", 200)], vec![]);
        assert_eq!(fs.iter().map(|f| (f.name.as_str(), f.digital)).collect::<Vec<_>>(), [("15×20", false), ("File digitale", true), ("Cornice + vetro", false)]);
        assert_eq!(cs, [c("15×20", "File digitale", How::Total, 700), c("", "File digitale", How::Add, 200)]);
        // Da Excel «+2» arriva come 2: non può essere il prezzo dei due insieme.
        let (_, cs) = tidy(vec![f("15×20", 500), f("File", 500), f("15×20+File", 200)], vec![]);
        assert_eq!(cs, [c("15×20", "File", How::Add, 200)]);
        // Formati che non ci sono, doppioni e importi vuoti si scartano.
        let (_, cs) = tidy(vec![f("A", 1), f("B", 1)], vec![c("A", "X", How::Off, 1), c("a", "B", How::Off, 1), c("B", "A", How::Off, 2), c("A", "A", How::Off, 0)]);
        assert_eq!(cs, [c("A", "B", How::Off, 1)]);
    }

    #[test]
    fn a_digital_file_is_recognised() {
        for n in ["File digitale", "Solo file", "Digitale", "JPG alta risoluzione", "Digital copy", "Fichier numérique", "Plik cyfrowy", "Digitales Bild"] {
            assert!(is_digital(n), "{n}");
        }
        for n in ["15×20", "Stampa digitale", "Digitale 10×15", "Profilo", "Tela", "Impresión digital"] {
            assert!(!is_digital(n), "{n}");
        }
    }
}
