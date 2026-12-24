//! **Ristampa** (0.4.4): le ultime stampe mandate con LanUSB restano sul
//! server per qualche giorno, con anteprima, e si ristampano senza cercare
//! di nuovo il file. Spento finché qualcuno non lo accende: sul server
//! restano foto e documenti altrui.

use lanusb_core::autoshare::print::PrintSettings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use uuid::Uuid;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Spazio massimo, e mai oltre un quinto di quello libero.
const MAX_BYTES: u64 = 4 << 30;
const MAX_PRINTS: usize = 2000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Conf {
    /// Giorni da tenere le stampe; 0 = spento.
    pub days: u32,
    /// Ogni PC vede e ristampa anche quelle degli altri.
    pub everyone: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Print {
    pub id: Uuid,
    /// Ultima stampa (ms dal 1970).
    pub at: u64,
    pub device: String,
    pub device_name: String,
    pub client: String,
    pub name: String,
    pub settings: PrintSettings,
    pub size: u64,
    pub ok: bool,
    /// Quante volte è stata stampata.
    #[serde(default)]
    pub times: u32,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Book {
    conf: Conf,
    prints: Vec<Print>,
}

pub struct Reprints {
    dir: PathBuf,
    book: Mutex<Book>,
}

fn same_content(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(a), Ok(b)) = (std::fs::File::open(a), std::fs::File::open(b)) else { return false };
    let (mut a, mut b) = (std::io::BufReader::new(a).bytes(), std::io::BufReader::new(b).bytes());
    loop {
        match (a.next(), b.next()) {
            (None, None) => return true,
            (Some(Ok(x)), Some(Ok(y))) if x == y => {}
            _ => return false,
        }
    }
}

impl Reprints {
    pub fn open(data_dir: &Path) -> Self {
        let dir = data_dir.join("prints");
        let mut book: Book = std::fs::read(dir.join("index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        book.prints.retain(|p| Self::path_in(&dir, p).is_file());
        Self { dir, book: Mutex::new(book) }
    }

    fn book(&self) -> std::sync::MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn path_in(dir: &Path, p: &Print) -> PathBuf {
        let ext: String = Path::new(&p.name).extension().map(|e| e.to_string_lossy().chars().filter(char::is_ascii_alphanumeric).take(5).collect::<String>().to_ascii_lowercase()).unwrap_or_default();
        dir.join(format!("{}.{}", p.id.simple(), if ext.is_empty() { "bin" } else { &ext }))
    }

    fn save(&self, b: &Book) {
        let r = std::fs::create_dir_all(&self.dir).and_then(|()| lanusb_core::fsutil::write_atomic(&self.dir.join("index.json"), &serde_json::to_vec(b).unwrap_or_default()));
        if let Err(e) = r {
            tracing::warn!("ristampa: elenco non salvato ({e})");
        }
    }

    pub fn conf(&self) -> Conf {
        self.book().conf
    }

    /// Spegnerlo cancella subito quello che c'è.
    pub fn set_conf(&self, c: Conf) {
        let mut b = self.book();
        b.conf = Conf { days: c.days.min(90), ..c };
        self.trim(&mut b);
        self.save(&b);
    }

    /// Prende il file di una stampa finita; `false` se non va tenuto (lo
    /// toglie chi chiama).
    pub fn keep(&self, file: &Path, mut p: Print) -> bool {
        let mut b = self.book();
        if b.conf.days == 0 {
            return false;
        }
        p.size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        if p.size == 0 || p.size > MAX_BYTES / 4 {
            return false;
        }
        // La stessa, stampata di nuovo: resta una voce sola.
        if let Some(i) = b.prints.iter().position(|x| x.size == p.size && x.name == p.name && x.client == p.client && x.device == p.device && same_content(&Self::path_in(&self.dir, x), file)) {
            let mut old = b.prints.remove(i);
            old.times += 1;
            (old.at, old.ok, old.settings, old.device_name) = (p.at, p.ok, p.settings, p.device_name);
            b.prints.push(old);
            self.save(&b);
            return false;
        }
        p.times = 1;
        let to = Self::path_in(&self.dir, &p);
        if let Err(e) = std::fs::create_dir_all(&self.dir).and_then(|()| std::fs::rename(file, &to)) {
            tracing::warn!("ristampa: «{}» non tenuta ({e})", p.name);
            return false;
        }
        b.prints.push(p);
        self.trim(&mut b);
        self.save(&b);
        true
    }

    fn trim(&self, b: &mut Book) {
        let oldest = now_ms().saturating_sub(u64::from(b.conf.days) * 86_400_000);
        let mut used: u64 = b.prints.iter().map(|p| p.size).sum();
        let room = crate::storage::space(&self.dir).map_or(MAX_BYTES, |(_, free)| MAX_BYTES.min((free + used) / 5));
        let mut n = b.prints.len();
        b.prints.retain(|p| {
            let keep = p.at >= oldest && b.conf.days > 0 && used <= room && n <= MAX_PRINTS;
            if !keep {
                let _ = std::fs::remove_file(Self::path_in(&self.dir, p));
                used -= p.size;
                n -= 1;
            }
            keep
        });
    }

    /// Toglie quelle scadute.
    pub fn sweep(&self) {
        let mut b = self.book();
        let n = b.prints.len();
        self.trim(&mut b);
        if b.prints.len() != n {
            self.save(&b);
        }
    }

    /// `by = None`: chi è davanti al server vede tutto.
    fn may(b: &Book, p: &Print, by: Option<&str>) -> bool {
        by.is_none_or(|c| b.conf.everyone || c == p.client)
    }

    /// Dalla più recente.
    pub fn list(&self, by: Option<&str>) -> Vec<Print> {
        let b = self.book();
        b.prints.iter().rev().filter(|p| Self::may(&b, p, by)).cloned().collect()
    }

    pub fn get(&self, id: Uuid, by: Option<&str>) -> Option<(Print, PathBuf)> {
        let b = self.book();
        b.prints.iter().find(|p| p.id == id && Self::may(&b, p, by)).map(|p| (p.clone(), Self::path_in(&self.dir, p)))
    }

    pub fn remove(&self, id: Uuid, by: Option<&str>) -> bool {
        let mut b = self.book();
        let Some(i) = b.prints.iter().position(|p| p.id == id && Self::may(&b, p, by)) else { return false };
        let p = b.prints.remove(i);
        let _ = std::fs::remove_file(Self::path_in(&self.dir, &p));
        self.save(&b);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(client: &str, name: &str) -> Print {
        Print { id: Uuid::new_v4(), at: now_ms(), device: "d".into(), device_name: "DNP".into(), client: client.into(), name: name.into(), settings: PrintSettings::default(), size: 0, ok: true, times: 0 }
    }

    #[test]
    fn keeps_shows_and_forgets() {
        let d = tempfile::tempdir().unwrap();
        let r = Reprints::open(d.path());
        let file = |t: &str| {
            let p = d.path().join("lavoro.tmp");
            std::fs::write(&p, t).unwrap();
            p
        };
        assert!(!r.keep(&file("a"), print("A", "a.jpg")), "spento: non tiene niente");
        r.set_conf(Conf { days: 7, everyone: false });
        assert!(r.keep(&file("aa"), print("A", "a.jpg")));
        assert!(r.keep(&file("bb"), print("B", "../b.JPG")));
        // La stessa foto un'altra volta: una voce, due stampe.
        assert!(!r.keep(&file("aa"), print("A", "a.jpg")));
        let mine = r.list(Some("A"));
        assert_eq!((mine.len(), mine[0].times), (1, 2));
        assert_eq!(r.list(None).len(), 2);
        assert_eq!(r.list(None)[0].name, "a.jpg", "l'ultima stampata è la prima");
        let b = r.list(Some("B"))[0].id;
        assert!(r.get(b, Some("A")).is_none());
        assert!(!r.remove(b, Some("A")));
        // Dopo un riavvio c'è ancora; ognuno vede quelle di tutti se scelto.
        drop(r);
        let r = Reprints::open(d.path());
        r.set_conf(Conf { days: 7, everyone: true });
        let (p, path) = r.get(b, Some("A")).unwrap();
        assert_eq!((p.client.as_str(), std::fs::read(&path).unwrap()), ("B", b"bb".to_vec()));
        assert!(path.starts_with(d.path().join("prints")) && path.extension().unwrap() == "jpg");
        // Scaduta, poi spento.
        r.book().prints[0].at = now_ms() - 8 * 86_400_000;
        r.sweep();
        assert_eq!(r.list(None).len(), 1);
        r.set_conf(Conf::default());
        assert!(r.list(None).is_empty());
        assert_eq!(std::fs::read_dir(d.path().join("prints")).unwrap().count(), 1, "resta solo l'elenco");
    }
}
