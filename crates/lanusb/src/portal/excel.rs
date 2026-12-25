//! Listini da un foglio di calcolo (dalla 0.4.13): `.xlsx` e `.csv`, senza
//! librerie esterne. Di un `.xlsx` servono solo i valori delle celle; ogni
//! foglio è un listino. Quello che si capisce torna alla finestra, che lo fa
//! rileggere al negozio prima di salvarlo.

use super::combinati::{self, Combo, How};
use super::guests::Format;
use super::negozio::PriceList;
use lanusb_core::tr;
use std::io::{Read, Write};

/// Un file più grande non è un listino.
pub const MAX: usize = 8 << 20;
/// Quanto può diventare grande un pezzo decompresso.
const MAX_PART: u64 = 48 << 20;
const MAX_ROWS: usize = 5000;

#[derive(Debug, Clone, PartialEq)]
enum Cell {
    Empty,
    Text(String),
    Num(f64),
}

/// I listini di un file. `name` serve ai `.csv`, che non hanno fogli.
pub fn lists(b: &[u8], name: &str) -> Result<Vec<PriceList>, String> {
    let sheets = if b.starts_with(b"PK\x03\x04") {
        xlsx(b).ok_or_else(|| tr!("non riesco a leggere questo file Excel: salvalo di nuovo come .xlsx", "this Excel file cannot be read: save it again as .xlsx").to_string())?
    } else if b.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        return Err(tr!("è un Excel vecchio (.xls) o protetto da password: aprilo e salvalo come .xlsx", "this is an old Excel file (.xls) or is password protected: open it and save it as .xlsx").into());
    } else {
        let stem = name.rsplit_once('.').map_or(name, |x| x.0).trim();
        vec![(if stem.is_empty() { tr!("Listino", "Price list").to_string() } else { stem.to_string() }, csv(b))]
    };
    let out: Vec<PriceList> = sheets.into_iter().filter_map(|(n, rows)| list_of(&n, &rows)).collect();
    if out.is_empty() {
        return Err(tr!("nel file non ho trovato formati con un prezzo: servono due colonne, formato e prezzo", "no formats with a price were found in the file: it needs two columns, format and price").into());
    }
    Ok(out)
}

// ------------------------------------------------------------ dal foglio

const CURRENCIES: &[(&str, &str)] = &[("€", "€"), ("EUR", "€"), ("$", "$"), ("£", "£"), ("GBP", "£"), ("CHF", "CHF"), ("zł", "zł"), ("PLN", "zł")];

/// «€ 1.234,50», «0,30 €», «5.00» → centesimi e simbolo.
fn price(t: &str) -> Option<(u32, Option<&'static str>)> {
    let mut t = t.trim();
    let mut cur = None;
    for (k, c) in CURRENCIES {
        let l = t.to_lowercase();
        let k = k.to_lowercase();
        // Le minuscole possono avere un'altra lunghezza: si taglia solo se torna.
        if l.len() == t.len() && l.starts_with(&k) {
            (t, cur) = (t[k.len()..].trim(), Some(*c));
            break;
        }
        if l.len() == t.len() && l.ends_with(&k) {
            (t, cur) = (t[..t.len() - k.len()].trim(), Some(*c));
            break;
        }
    }
    if t.is_empty() || !t.starts_with(|c: char| c.is_ascii_digit()) || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) {
        return None;
    }
    // L'ultimo separatore è quello dei decimali, se dopo ci sono una o due cifre.
    let cut = t.rfind(['.', ',']).filter(|i| (1..=2).contains(&(t.len() - i - 1)));
    let (int, dec) = cut.map_or((t, ""), |i| (&t[..i], &t[i + 1..]));
    let int: String = int.chars().filter(char::is_ascii_digit).collect();
    let cents = int.parse::<u64>().ok()? * 100 + format!("{dec:0<2}").parse::<u64>().ok()?;
    u32::try_from(cents).ok().map(|c| (c, cur))
}

/// Un importo con il segno: «-3,00» è uno sconto, «+2,00» un'aggiunta.
fn signed(c: &Cell) -> Option<(How, u32)> {
    match c {
        Cell::Num(v) if *v < 0.0 => cents(-v).map(|c| (How::Off, c)),
        Cell::Text(t) => {
            let t = t.trim();
            let (how, t) = t.strip_prefix(['-', '−', '–']).map(|x| (How::Off, x)).or_else(|| t.strip_prefix('+').map(|x| (How::Add, x)))?;
            price(t).map(|p| (how, p.0))
        }
        _ => None,
    }
}

fn cents(v: f64) -> Option<u32> {
    (v.is_finite() && (0.0..1e7).contains(&v)).then(|| (v * 100.0).round() as u32)
}

fn list_of(name: &str, rows: &[Vec<Cell>]) -> Option<PriceList> {
    const HEAD: &[&str] = &["prezzo", "prezzi", "price", "costo", "importo", "euro", "preis", "prix", "tarif", "precio", "preço", "preco", "prijs", "cena"];
    // La colonna del prezzo, se le intestazioni lo dicono.
    let head = rows.iter().take(20).enumerate().find_map(|(r, row)| {
        let c = row.iter().position(|c| matches!(c, Cell::Text(t) if { let t = t.to_lowercase(); HEAD.iter().any(|h| t.contains(h)) && price(&t).is_none() }))?;
        (c > 0 && row.iter().filter(|c| **c != Cell::Empty).count() > 1).then_some((r, c))
    });
    let mut l = PriceList { name: super::guests::short(&name.replace('\n', " "), 60), ..Default::default() };
    // Sconti e aggiunte: si leggono quando si conoscono tutti i formati.
    let mut plus: Vec<(String, How, u32)> = Vec::new();
    for row in rows.iter().skip(head.map_or(0, |h| h.0 + 1)) {
        let value = |c: &Cell| match c {
            Cell::Num(v) => cents(*v).map(|c| (c, None)),
            Cell::Text(t) => price(t),
            Cell::Empty => None,
        };
        // Senza intestazioni il prezzo è la prima cella con un numero dopo il nome.
        let at = head.map(|h| h.1).or_else(|| row.iter().enumerate().skip(1).find(|(i, c)| (value(c).is_some() || signed(c).is_some()) && row[..*i].iter().any(|c| matches!(c, Cell::Text(_)))).map(|(i, _)| i));
        let label = row[..at.unwrap_or(1).min(row.len())].iter().filter_map(|c| match c { Cell::Text(t) => Some(t.trim().to_string()), Cell::Num(v) => Some(v.to_string()), Cell::Empty => None }).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            continue;
        }
        let v = at.and_then(|i| row.get(i)).and_then(value);
        if let Some((_, Some(c))) = v {
            l.currency = c.into();
        }
        let low = label.to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| low.contains(w));
        if has(&["foto", "photo", "scatti", "fotos", "zdj"]) {
            if has(&["compres", "inclus", "includ", "enthalten", "inbegrepen", "w cenie", "incluid"]) {
                l.quota = v.map_or(0, |v| v.0 / 100).min(10_000);
                continue;
            }
            if has(&["in più", "in piu", "extra", "aggiunt", "weiter", "en plus", "dodatk"]) {
                l.extra = v.map(|v| v.0);
                continue;
            }
        }
        if let Some((how, n)) = at.and_then(|i| row.get(i)).and_then(signed).filter(|_| label.contains('+')) {
            plus.push((label, how, n));
            continue;
        }
        // Senza prezzo si tiene solo se le colonne sono dichiarate: altrimenti è un titolo.
        if v.is_none() && head.is_none() {
            continue;
        }
        // Un combinato porta due nomi: più lungo di un formato.
        let name = super::guests::short(&label, 90);
        if !l.formats.iter().any(|f| f.name == name) {
            l.formats.push(Format { name, price: v.map(|v| v.0), ..Default::default() });
        }
    }
    let names: Vec<String> = l.formats.iter().map(|f| f.name.clone()).collect();
    l.combos = plus.iter().filter_map(|(t, how, n)| combinati::read(t, &names, *how, *n)).collect();
    let l = l.clean();
    (l.formats.iter().any(|f| f.price.is_some()) || l.quota > 0).then_some(l)
}

fn csv(b: &[u8]) -> Vec<Vec<Cell>> {
    let text = match std::str::from_utf8(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b)) {
        Ok(t) => t.to_string(),
        // Excel in Italia salva ancora in Windows‑1252.
        Err(_) => b.iter().map(|&c| if c == 0x80 { '€' } else { char::from(c) }).collect(),
    };
    let count = |c: char| text.lines().take(20).filter(|l| l.contains(c)).count();
    let sep = [';', '\t', ',', '='].into_iter().max_by_key(|c| (count(*c), u8::from(*c == ';'))).unwrap_or(';');
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut it = text.chars().peekable();
    let push = |row: &mut Vec<Cell>, cell: &mut String| {
        let t = std::mem::take(cell).trim().to_string();
        row.push(if t.is_empty() { Cell::Empty } else { Cell::Text(t) });
    };
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => {
                cell.push('"');
                it.next();
            }
            '"' if quoted || cell.trim().is_empty() => quoted = !quoted,
            '\n' if !quoted => {
                push(&mut row, &mut cell);
                rows.push(std::mem::take(&mut row));
                if rows.len() >= MAX_ROWS {
                    return rows;
                }
            }
            c if c == sep && !quoted => push(&mut row, &mut cell),
            c => cell.push(c),
        }
    }
    push(&mut row, &mut cell);
    rows.push(row);
    rows
}

// ------------------------------------------------------------- lettura .xlsx

/// Il contenuto di un file dello ZIP.
fn part(zip: &[u8], want: &str) -> Option<String> {
    let u16_at = |i: usize| zip.get(i..i + 2).map(|b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let u32_at = |i: usize| zip.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let from = zip.len().saturating_sub(66_000);
    let end = zip[from..].windows(4).rposition(|w| w == b"PK\x05\x06")? + from;
    let (n, mut at) = (u16_at(end + 10)?, u32_at(end + 16)?);
    for _ in 0..n {
        if zip.get(at..at + 4)? != b"PK\x01\x02" {
            return None;
        }
        let (method, size, nl, xl, cl, local) = (u16_at(at + 10)?, u32_at(at + 20)?, u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?, u32_at(at + 42)?);
        if zip.get(at + 46..at + 46 + nl)?.eq_ignore_ascii_case(want.as_bytes()) {
            let data = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let raw = zip.get(data..data.checked_add(size)?)?;
            let mut out = Vec::new();
            match method {
                0 => out.extend_from_slice(raw),
                8 => {
                    let n = flate2::read::DeflateDecoder::new(raw).take(MAX_PART + 1).read_to_end(&mut out).ok()?;
                    if n as u64 > MAX_PART {
                        return None;
                    }
                }
                _ => return None,
            }
            return Some(String::from_utf8_lossy(&out).into_owned());
        }
        at += 46 + nl + xl + cl;
    }
    None
}

enum Xml<'a> {
    /// Nome senza prefisso, attributi, si chiude da sé.
    Open(&'a str, &'a str, bool),
    Close(&'a str),
    Text(&'a str),
}

/// Quel tanto di XML che serve: aperture, chiusure e testo.
fn xml(s: &str) -> impl Iterator<Item = Xml<'_>> {
    let mut rest = s;
    std::iter::from_fn(move || loop {
        if rest.is_empty() {
            return None;
        }
        let Some(t) = rest.strip_prefix('<') else {
            let n = rest.find('<').unwrap_or(rest.len());
            let (a, b) = rest.split_at(n);
            rest = b;
            return Some(Xml::Text(a));
        };
        if let Some(c) = t.strip_prefix("!--") {
            rest = &c[c.find("-->").map_or(c.len(), |i| i + 3)..];
            continue;
        }
        let n = t.find('>').unwrap_or(t.len());
        let tag = &t[..n];
        rest = t.get(n + 1..).unwrap_or("");
        let bare = |n: &'_ str| n.rsplit(':').next().map_or(0, |b| n.len() - b.len());
        if let Some(c) = tag.strip_prefix('/') {
            return Some(Xml::Close(&c[bare(c)..]));
        }
        if tag.starts_with(['?', '!']) {
            continue;
        }
        let (tag, own) = tag.strip_suffix('/').map_or((tag, false), |t| (t, true));
        let (name, attrs) = tag.split_once(char::is_whitespace).unwrap_or((tag, ""));
        return Some(Xml::Open(&name[bare(name)..], attrs, own));
    })
}

fn unxml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let Some(e) = rest.find(';').filter(|e| *e < 12) else {
            out.push('&');
            continue;
        };
        let k = &rest[..e];
        let c = match k {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => k.strip_prefix('#').and_then(|n| n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())).and_then(char::from_u32),
        };
        out.extend(c);
        rest = &rest[e + 1..];
    }
    out + rest
}

/// Il valore di un attributo, con o senza prefisso.
fn attr(a: &str, want: &str) -> Option<String> {
    let mut rest = a;
    loop {
        let (k, v) = rest.split_once('=')?;
        let v = v.trim_start();
        let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (val, next) = v[1..].split_once(q)?;
        let k = k.trim();
        if k == want || k.rsplit_once(':').is_some_and(|(_, n)| n == want && want != "id") {
            return Some(unxml(val));
        }
        rest = next;
    }
}

/// «C12» → 2.
fn column(r: &str) -> Option<usize> {
    let n = r.bytes().take_while(u8::is_ascii_alphabetic).fold(0usize, |a, b| a.saturating_mul(26).saturating_add(usize::from(b.to_ascii_uppercase() - b'A') + 1));
    n.checked_sub(1).filter(|n| *n < 200)
}

fn xlsx(b: &[u8]) -> Option<Vec<(String, Vec<Vec<Cell>>)>> {
    let book = part(b, "xl/workbook.xml")?;
    let rels: std::collections::HashMap<String, String> = xml(&part(b, "xl/_rels/workbook.xml.rels")?)
        .filter_map(|x| match x {
            Xml::Open("Relationship", a, _) => Some((attr(a, "Id")?, attr(a, "Target")?)),
            _ => None,
        })
        .collect();
    let mut shared: Vec<String> = Vec::new();
    if let Some(s) = part(b, "xl/sharedStrings.xml") {
        let (mut on, mut skip) = (false, false);
        for x in xml(&s) {
            match x {
                Xml::Open("si", _, _) => shared.push(String::new()),
                // La pronuncia (giapponese) non fa parte del testo.
                Xml::Open("rPh", _, own) => skip = !own,
                Xml::Close("rPh") => skip = false,
                Xml::Open("t", _, own) => on = !own && !skip,
                Xml::Close("t") => on = false,
                Xml::Text(t) if on => shared.last_mut()?.push_str(&unxml(t)),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    for x in xml(&book) {
        let Xml::Open("sheet", a, _) = x else { continue };
        if attr(a, "state").is_some_and(|s| s != "visible") {
            continue;
        }
        let Some(to) = attr(a, "r:id").or_else(|| a.split_whitespace().find_map(|p| p.split_once(":id=").map(|(_, v)| v.trim_matches(['"', '\'']).to_string()))).and_then(|id| rels.get(&id).cloned()) else { continue };
        let to = to.strip_prefix('/').map_or_else(|| format!("xl/{to}"), str::to_string);
        if let Some(s) = part(b, &to) {
            out.push((attr(a, "name").unwrap_or_default(), sheet(&s, &shared)));
        }
        if out.len() >= 40 {
            break;
        }
    }
    Some(out)
}

fn sheet(s: &str, shared: &[String]) -> Vec<Vec<Cell>> {
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    let (mut kind, mut at, mut val, mut on) = (String::new(), 0, String::new(), false);
    for x in xml(s) {
        match x {
            Xml::Open("row", _, own) => {
                if rows.len() >= MAX_ROWS {
                    break;
                }
                if !own {
                    rows.push(Vec::new());
                }
            }
            Xml::Open("c", a, false) => {
                kind = attr(a, "t").unwrap_or_default();
                at = attr(a, "r").and_then(|r| column(&r)).unwrap_or_else(|| rows.last().map_or(0, Vec::len));
                val.clear();
            }
            Xml::Open("v" | "t", _, own) => on = !own,
            Xml::Close("v" | "t") => on = false,
            Xml::Text(t) if on => val.push_str(&unxml(t)),
            Xml::Close("c") => {
                let v = match kind.as_str() {
                    "s" => val.trim().parse::<usize>().ok().and_then(|i| shared.get(i)).cloned().map(Cell::Text),
                    "str" | "inlineStr" => Some(Cell::Text(val.clone())),
                    "b" | "e" => None,
                    _ => val.trim().parse().ok().map(Cell::Num),
                };
                let v = v.filter(|v| !matches!(v, Cell::Text(t) if t.trim().is_empty()));
                if let (Some(v), Some(r)) = (v, rows.last_mut()) {
                    if r.len() <= at {
                        r.resize(at + 1, Cell::Empty);
                    }
                    r[at] = v;
                }
            }
            _ => {}
        }
    }
    rows
}

// ------------------------------------------------------------ scrittura .xlsx

/// I listini come file Excel: uno per foglio, da modificare e ricaricare.
pub fn write(lists: &[PriceList]) -> Vec<u8> {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut names: Vec<String> = Vec::new();
    for l in lists {
        // Excel non accetta questi segni, né nomi oltre 31 lettere o uguali.
        let base: String = l.name.chars().map(|c| if matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\' | '\'') { ' ' } else { c }).take(28).collect();
        let base = if base.trim().is_empty() { tr!("Listino", "Price list").to_string() } else { base.trim().to_string() };
        let mut n = base.clone();
        let mut k = 2;
        while names.iter().any(|x| x.to_lowercase() == n.to_lowercase()) {
            n = format!("{base} {k}");
            k += 1;
        }
        names.push(n);
    }
    let text = |c: &str, r: usize, t: &str, bold: bool| format!("<c r=\"{c}{r}\" t=\"inlineStr\"{}><is><t xml:space=\"preserve\">{}</t></is></c>", if bold { " s=\"2\"" } else { "" }, esc(t));
    let num = |r: usize, v: Option<u32>, whole: bool| v.map_or(String::new(), |v| if whole { format!("<c r=\"B{r}\"><v>{v}</v></c>") } else { format!("<c r=\"B{r}\" s=\"1\"><v>{}.{:02}</v></c>", v / 100, v % 100) });
    let sheet = |l: &PriceList| {
        let mut rows = vec![format!("{}{}", text("A", 1, tr!("Formato", "Format"), true), text("B", 1, &format!("{} ({})", tr!("Prezzo", "Price"), if l.currency.is_empty() { "€" } else { &l.currency }), true))];
        if l.quota > 0 {
            rows.push(format!("{}{}", text("A", 2, tr!("Foto comprese", "Photos included"), false), num(2, Some(l.quota), true)));
            rows.push(format!("{}{}", text("A", 3, tr!("Ogni foto in più", "Each extra photo"), false), num(3, l.extra, false)));
        }
        for f in &l.formats {
            let r = rows.len() + 1;
            rows.push(format!("{}{}", text("A", r, &f.name, false), num(r, f.price, false)));
        }
        for Combo { a, b, how, amount } in &l.combos {
            let r = rows.len() + 1;
            let a = if a.is_empty() { tr!("Qualsiasi altro", "Any other") } else { a };
            let money = format!("{}{}", amount / 100, format_args!(",{:02}", amount % 100));
            let v = match how {
                How::Total => num(r, Some(*amount), false),
                How::Off => text("B", r, &format!("-{money}"), false),
                How::Add => text("B", r, &format!("+{money}"), false),
            };
            rows.push(format!("{}{v}", text("A", r, &format!("{a} + {b}"), false)));
        }
        let rows: String = rows.iter().enumerate().map(|(i, c)| format!("<row r=\"{}\">{c}</row>", i + 1)).collect();
        format!("<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><cols><col min=\"1\" max=\"1\" width=\"34\" customWidth=\"1\"/><col min=\"2\" max=\"2\" width=\"14\" customWidth=\"1\"/></cols><sheetData>{rows}</sheetData></worksheet>")
    };
    let n = lists.len();
    let each = |f: &dyn Fn(usize) -> String| (1..=n).map(f).collect::<String>();
    const NS: &str = "http://schemas.openxmlformats.org";
    let mut files = vec![
        ("[Content_Types].xml".to_string(), format!("<Types xmlns=\"{NS}/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{}</Types>", each(&|i| format!("<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>")))),
        ("_rels/.rels".to_string(), format!("<Relationships xmlns=\"{NS}/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"{NS}/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>")),
        ("xl/workbook.xml".to_string(), format!("<workbook xmlns=\"{NS}/spreadsheetml/2006/main\" xmlns:r=\"{NS}/officeDocument/2006/relationships\"><sheets>{}</sheets></workbook>", each(&|i| format!("<sheet name=\"{}\" sheetId=\"{i}\" r:id=\"rId{i}\"/>", esc(&names[i - 1]))))),
        ("xl/_rels/workbook.xml.rels".to_string(), format!("<Relationships xmlns=\"{NS}/package/2006/relationships\">{}<Relationship Id=\"rId{}\" Type=\"{NS}/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>", each(&|i| format!("<Relationship Id=\"rId{i}\" Type=\"{NS}/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>")), n + 1)),
        ("xl/styles.xml".to_string(), format!("<styleSheet xmlns=\"{NS}/spreadsheetml/2006/main\"><fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><b/><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"3\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"4\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/><xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs></styleSheet>")),
    ];
    files.extend(lists.iter().enumerate().map(|(i, l)| (format!("xl/worksheets/sheet{}.xml", i + 1), sheet(l))));
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, body) in &files {
        let body = format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{body}");
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        let z = z.write_all(body.as_bytes()).and_then(|()| z.finish()).unwrap_or_default();
        let at = out.len() as u32;
        let mut h = Vec::new();
        h.extend([20, 0, 0, 0, 8, 0]);
        h.extend([0, 0, 0x21, 0x5A]); // 1° gennaio 2025
        h.extend(crc32fast::hash(body.as_bytes()).to_le_bytes());
        h.extend((z.len() as u32).to_le_bytes());
        h.extend((body.len() as u32).to_le_bytes());
        h.extend((name.len() as u16).to_le_bytes());
        h.extend([0, 0]);
        out.extend(b"PK\x03\x04");
        out.extend(&h);
        out.extend(name.as_bytes());
        out.extend(&z);
        dir.extend(b"PK\x01\x02\x14\x00");
        dir.extend(&h);
        dir.extend([0; 10]);
        dir.extend(at.to_le_bytes());
        dir.extend(name.as_bytes());
    }
    let (at, n) = (out.len() as u32, files.len() as u16);
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend(n.to_le_bytes());
    out.extend(n.to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(at.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formats(l: &PriceList) -> Vec<(&str, Option<u32>)> {
        l.formats.iter().map(|f| (f.name.as_str(), f.price)).collect()
    }

    #[test]
    fn prices_as_people_write_them() {
        for (t, c, cur) in [("0,30", 30, None), ("€ 1.234,50", 123_450, Some("€")), ("5 €", 500, Some("€")), ("12.5", 1250, None), ("1.500", 150_000, None), ("CHF 3", 300, Some("CHF")), ("2 zł", 200, Some("zł"))] {
            assert_eq!(price(t), Some((c, cur)), "{t}");
        }
        for t in ["", "10×15", "abc", "€", "3 pezzi", "-5", ",5"] {
            assert_eq!(price(t), None, "{t}");
        }
    }

    #[test]
    fn a_csv_from_excel_in_italy() {
        let raw: Vec<u8> = "Listino 2027\r\nFormato;Carta;Prezzo\r\n10x15;lucida;0,30\r\n20x30;opaca;\"€ 6,00\"\r\nAlbum;;\r\nFoto comprese;;40\r\nFoto in pi\u{f9};;5,00\r\n".chars().map(|c| if c == '€' { 0x80 } else { c as u8 }).collect();
        let l = &lists(&raw, "Cresime.csv").unwrap()[0];
        assert_eq!(l.name, "Cresime");
        assert_eq!(formats(l), [("10x15 lucida", Some(30)), ("20x30 opaca", Some(600)), ("Album", None)]);
        assert_eq!((l.quota, l.extra, l.currency.as_str()), (40, Some(500), "€"));
        // Due colonne e basta, separate da un tabulatore.
        assert_eq!(formats(&lists(b"Stampe\n10x15\t0.30\n13x18\t0.60\n", "a.txt").unwrap()[0]), [("10x15", Some(30)), ("13x18", Some(60))]);
        assert!(lists(b"solo parole", "a.csv").is_err());
        assert!(lists(&[0xD0, 0xCF, 0x11, 0xE0, 0, 0], "a.xls").unwrap_err().contains(".xlsx"));
    }

    #[test]
    fn a_print_with_its_file_in_a_sheet() {
        let l = &lists("Prodotto;Prezzo\n15x20;5,00\nSolo file digitale;5,00\n15 × 20 + solo file digitale;7,00\n".as_bytes(), "a.csv").unwrap()[0];
        assert_eq!(formats(l), [("15x20", Some(500)), ("Solo file digitale", Some(500))]);
        let c = |a: &str, how, amount| Combo { a: a.into(), b: "Solo file digitale".into(), how, amount };
        assert_eq!(l.combos, [c("15x20", How::Total, 700)]);
        for (t, want) in [("-3,00", How::Off), ("+3", How::Add), ("€ 3", How::Add)] {
            let l = &lists(format!("15x20;5,00\n15x20 + solo file digitale;{t}\nSolo file digitale;5,00\n").as_bytes(), "a.csv").unwrap()[0];
            assert_eq!(l.combos, [c("15x20", want, 300)], "{t}");
        }
    }

    #[test]
    fn what_we_write_we_read_back() {
        let c = |a: &str, how, amount| Combo { a: a.into(), b: "File".into(), how, amount };
        let a = PriceList { id: String::new(), name: "Cresima <2027> & co".into(), currency: String::new(), quota: 40, extra: Some(500), formats: vec![Format { name: "10×15".into(), price: Some(30), ..Default::default() }, Format { name: "Album \"grande\"".into(), ..Default::default() }, Format { name: "20×30".into(), price: Some(605), ..Default::default() }, Format { name: "File".into(), price: Some(500), digital: true }], combos: vec![c("10×15", How::Total, 505), c("20×30", How::Off, 300), c("", How::Add, 200)] };
        let b = PriceList { name: "Cresima <2027> & co".into(), quota: 0, extra: None, formats: vec![Format { name: "Tela".into(), price: Some(9000), ..Default::default() }], combos: vec![], ..a.clone() };
        let r = lists(&write(&[a.clone(), b.clone()]), "x.xlsx").unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].name.as_str(), r[0].quota, r[0].extra), (a.name.as_str(), 40, Some(500)));
        assert_eq!(r[0].formats, a.formats);
        assert!(r[0].combos.len() == 3 && a.combos.iter().all(|c| r[0].combos.contains(c)), "{:?}", r[0].combos);
        assert_eq!(r[1].formats, b.formats);
        assert_eq!(r[1].name, "Cresima <2027> & co 2");
    }

    #[test]
    fn broken_files_do_not_hurt() {
        let good = write(&[PriceList { name: "A".into(), formats: vec![Format { name: "a".into(), price: Some(1), ..Default::default() }], ..Default::default() }]);
        for n in 0..good.len() {
            let _ = lists(&good[..n], "x.xlsx");
        }
        for i in (0..good.len()).step_by(3) {
            let mut b = good.clone();
            b[i] ^= 0x5A;
            let _ = lists(&b, "x.xlsx");
        }
        assert!(lists(b"PK\x03\x04", "x.xlsx").is_err());
    }
}
