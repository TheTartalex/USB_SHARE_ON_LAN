//! Prova di una chiavetta o di un disco (dalla 0.4.4): velocità vera e
//! capacità vera. Scrive nello spazio libero dati riconoscibili, li rilegge
//! dal disco (non dalla memoria del PC) e cancella tutto. I file che ci sono
//! non si toccano. Le chiavette false accettano ogni scrittura ma oltre la
//! loro misura vera ridanno altro: qui si vede da dove.

use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const BLOCK: usize = 1 << 20;
/// FAT32 arriva a 4 GB per file: 1 GB sta ovunque.
const PER_FILE: u64 = 1024;
const DIR: &str = "lanusb-prova-disco";
/// Punti del grafico per fase.
const POINTS: u64 = 100;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    /// "write", "read" o "" quando è finita.
    pub phase: String,
    /// Tutto in MB (2^20).
    pub total: u64,
    pub done: u64,
    /// MB al secondo, un punto ogni centesimo del percorso.
    pub write: Vec<f32>,
    pub read: Vec<f32>,
    /// Secondi per fase, per la media.
    pub write_secs: f64,
    pub read_secs: f64,
    /// MB riletti diversi (o illeggibili) e il primo.
    pub bad: u64,
    pub first_bad: Option<u64>,
    /// Controllato tutto lo spazio libero.
    pub full: bool,
    pub stopped: bool,
    pub error: Option<String>,
    /// Occupato prima della prova, MB.
    pub used: u64,
    pub size: u64,
}

impl Status {
    /// Velocità media di una fase, MB/s.
    fn mean(v: &[f32]) -> f64 {
        if v.is_empty() { 0.0 } else { v.len() as f64 / v.iter().map(|x| 1.0 / f64::from(x.max(0.01))).sum::<f64>() }
    }

    /// Il resoconto per il terminale.
    pub fn report(&self) -> String {
        let speed = |v: &[f32]| format!("{:.0} MB/s (min {:.0})", Self::mean(v), v.iter().copied().fold(f32::INFINITY, f32::min));
        let mut t = String::new();
        if !self.write.is_empty() {
            t += &format!("{}: {}\n", lanusb_core::tr!("Scrittura", "Writing"), speed(&self.write));
        }
        if !self.read.is_empty() {
            t += &format!("{}: {}\n", lanusb_core::tr!("Lettura  ", "Reading"), speed(&self.read));
        }
        t += &match (&self.error, self.stopped, self.first_bad) {
            (Some(e), ..) => lanusb_core::tr!(format!("✗ Prova interrotta: {e}"), format!("✗ Test interrupted: {e}")),
            (_, true, _) => lanusb_core::tr!("Prova fermata.", "Test stopped.").to_string(),
            (_, _, Some(f)) => lanusb_core::tr!(
                format!("✗ Non fidarti di questo disco: {} MB su {} riletti diversi, a partire da {f} MB.", self.bad, self.total),
                format!("✗ Do not trust this disk: {} MB out of {} read back different, starting at {f} MB.", self.bad, self.total)
            ),
            _ if self.full => lanusb_core::tr!("✓ Lo spazio libero è tutto vero e buono.", "✓ All the free space is real and good.").to_string(),
            _ => lanusb_core::tr!("✓ Riletto tutto uguale. Per scoprire una chiavetta falsa: --all", "✓ Everything read back identical. To find a fake drive: --all").to_string(),
        };
        t
    }
}

struct Run {
    busid: String,
    stop: std::sync::atomic::AtomicBool,
    st: Mutex<Status>,
}

impl Run {
    fn st(&self) -> MutexGuard<'_, Status> {
        self.st.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn stopping(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Default)]
pub struct Tests(Mutex<std::collections::HashMap<String, Arc<Run>>>);

/// Cosa provare.
pub struct Plan {
    pub mount: PathBuf,
    /// MB da provare; `None` = tutto lo spazio libero.
    pub mb: Option<u64>,
    /// È stato chiesto tutto lo spazio.
    pub full: bool,
    /// Solo per le prove: da questo MB in poi il disco «perde» i dati.
    pub fake: Option<u64>,
}

impl Tests {
    fn all(&self) -> MutexGuard<'_, std::collections::HashMap<String, Arc<Run>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn status(&self, key: &str) -> Status {
        self.all().get(key).map(|r| r.st().clone()).unwrap_or_default()
    }

    pub fn start(&self, key: &str, busid: &str, plan: Plan) -> Result<Status, String> {
        let mut g = self.all();
        if g.get(key).is_some_and(|r| r.st().running) {
            return Err(lanusb_core::tr!("la prova di questo disco è già in corso", "this disk is already being tested").into());
        }
        clean(&plan.mount);
        let (size, free) = crate::storage::space(&plan.mount).ok_or_else(|| lanusb_core::tr!("il disco non risponde", "the disk does not answer").to_string())?;
        // Un po' di spazio resta sempre libero.
        let room = (free >> 20).saturating_sub(((size >> 20) / 200).clamp(16, 256));
        let total = plan.mb.map_or(room, |m| m.min(room));
        if total < 32 {
            return Err(lanusb_core::tr!("non c'è abbastanza spazio libero per provarlo", "there is not enough free space to test it").into());
        }
        let st = Status { running: true, phase: "write".into(), total, full: plan.full, used: size.saturating_sub(free) >> 20, size: size >> 20, ..Default::default() };
        let run = Arc::new(Run { busid: busid.into(), stop: Default::default(), st: Mutex::new(st.clone()) });
        g.insert(key.into(), run.clone());
        std::thread::Builder::new()
            .name("prova-disco".into())
            .spawn(move || {
                let r = work(&run, &plan);
                clean(&plan.mount);
                let mut s = run.st();
                s.error = r.err().map(|e| e.to_string());
                s.stopped = run.stopping();
                s.running = false;
                s.phase = String::new();
            })
            .map_err(|e| e.to_string())?;
        Ok(st)
    }

    pub fn stop(&self, key: &str) {
        if let Some(r) = self.all().get(key) {
            r.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Il disco serve ad altro (USB fisico, rimozione): la prova si ferma e
    /// si aspetta che abbia tolto i suoi file.
    pub fn free(&self, busid: &str) {
        let Some(r) = self.all().values().find(|r| r.busid == busid && r.st().running).cloned() else { return };
        r.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for _ in 0..200 {
            if !r.st().running {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Toglie i file della prova, anche di una interrotta (solo quelli suoi).
fn clean(mount: &Path) {
    let dir = mount.join(DIR);
    // Un collegamento con quel nome non è nostro.
    if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
        return;
    }
    for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if e.file_name().to_string_lossy().ends_with(".prova") {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let _ = std::fs::remove_dir(dir);
}

/// Il contenuto del blocco `n`: diverso per ognuno, uguale ogni volta.
fn fill(buf: &mut [u8], n: u64, seed: u64) {
    let mut x = (n + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ seed;
    for w in buf.chunks_exact_mut(8) {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        w.copy_from_slice(&x.to_le_bytes());
    }
}

/// 1 MB allineato, come vuole Windows per saltare la memoria del PC.
struct Aligned(Vec<u8>, usize);

impl Aligned {
    fn new() -> Self {
        let v = vec![0u8; BLOCK + 4096];
        let at = v.as_ptr().align_offset(4096).min(4096);
        Self(v, at)
    }
    fn get(&mut self) -> &mut [u8] {
        &mut self.0[self.1..self.1 + BLOCK]
    }
}

fn open(p: &Path, write: bool) -> std::io::Result<File> {
    let mut o = std::fs::OpenOptions::new();
    if write {
        o.write(true).create_new(true);
    } else {
        o.read(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_NO_BUFFERING, e in scrittura anche FILE_FLAG_WRITE_THROUGH.
        o.custom_flags(0x2000_0000 | if write { 0x8000_0000 } else { 0 });
    }
    let f = o.open(p)?;
    #[cfg(target_os = "macos")]
    // SAFETY: fcntl su un descrittore aperto qui sopra.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::fcntl(f.as_raw_fd(), libc::F_NOCACHE, 1);
    }
    if !write {
        forget(&f);
    }
    Ok(f)
}

/// Linux: via dalla memoria quello che è già sul disco.
fn forget(f: &File) {
    #[cfg(target_os = "linux")]
    // SAFETY: descrittore valido, nessuna memoria nostra coinvolta.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::posix_fadvise(f.as_raw_fd(), 0, 0, libc::POSIX_FADV_DONTNEED);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = f;
}

/// Conta i MB e ne ricava un punto ogni centesimo.
struct Meter {
    t0: Instant,
    last: Instant,
    from: u64,
    step: u64,
}

impl Meter {
    fn new(total: u64) -> Self {
        let now = Instant::now();
        Self { t0: now, last: now, from: 0, step: total.div_ceil(POINTS).max(8) }
    }
    fn at(&mut self, run: &Run, done: u64, flush: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        let mut s = run.st();
        s.done = done;
        if done < self.from + self.step && done < s.total {
            return Ok(());
        }
        drop(s);
        // La velocità vale quando i dati sono davvero sul disco.
        flush()?;
        let secs = self.last.elapsed().as_secs_f64().max(1e-6);
        let v = ((done - self.from) as f64 / secs) as f32;
        let mut s = run.st();
        let total = self.t0.elapsed().as_secs_f64();
        if s.phase == "write" {
            s.write.push(v);
            s.write_secs = total;
        } else {
            s.read.push(v);
            s.read_secs = total;
        }
        (self.last, self.from) = (Instant::now(), done);
        Ok(())
    }
}

fn work(run: &Run, plan: &Plan) -> std::io::Result<()> {
    let dir = plan.mount.join(DIR);
    std::fs::create_dir(&dir)?;
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    let path = |i: u64| dir.join(format!("{i:04}.prova"));
    let (mut buf, mut want) = (Aligned::new(), Aligned::new());
    let mut total = run.st().total;

    let mut m = Meter::new(total);
    let mut n = 0;
    'write: while n < total {
        let mut f = open(&path(n / PER_FILE), true)?;
        for _ in 0..PER_FILE.min(total - n) {
            if run.stopping() {
                return Ok(());
            }
            if plan.fake.is_some_and(|k| n >= k) {
                buf.get().fill(0);
            } else {
                fill(buf.get(), n, seed);
            }
            if let Err(e) = f.write_all(buf.get()) {
                // Pieno prima del previsto (qualcun altro ci scrive): basta quello che c'è.
                if e.kind() == std::io::ErrorKind::StorageFull && n >= 32 {
                    total = n;
                    let mut s = run.st();
                    s.total = n;
                    drop(s);
                    break 'write;
                }
                return Err(e);
            }
            n += 1;
            m.at(run, n, || f.sync_data())?;
        }
        f.sync_all()?;
        forget(&f);
    }

    {
        let mut s = run.st();
        s.phase = "read".into();
        s.done = 0;
    }
    let mut m = Meter::new(total);
    let (mut n, mut errors) = (0, 0);
    while n < total {
        let mut f = open(&path(n / PER_FILE), false)?;
        for i in 0..PER_FILE.min(total - n) {
            if run.stopping() {
                return Ok(());
            }
            fill(want.get(), n, seed);
            let ok = match f.read_exact(buf.get()) {
                Ok(()) => buf.get() == want.get(),
                Err(e) => {
                    errors += 1;
                    // Tolto dal server, o rovinato del tutto: inutile insistere.
                    if errors > 8 || !plan.mount.join(DIR).exists() {
                        return Err(e);
                    }
                    f.seek(SeekFrom::Start((i + 1) * BLOCK as u64))?;
                    false
                }
            };
            if !ok {
                let mut s = run.st();
                s.bad += 1;
                s.first_bad.get_or_insert(n);
            }
            n += 1;
            m.at(run, n, || Ok(()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(t: &Tests) -> Status {
        for _ in 0..600 {
            let s = t.status("k");
            if !s.running {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("la prova non finisce");
    }

    #[test]
    fn finds_a_fake_disk_and_cleans_up() {
        let root = std::env::temp_dir().join(format!("lanusb-disktest-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("foto.jpg"), b"mia").unwrap();
        assert!(Status { bad: 3, total: 9, first_bad: Some(6), ..Default::default() }.report().starts_with('✗'));
        let t = Tests::default();
        t.start("k", "1-1", Plan { mount: root.clone(), mb: Some(40), full: false, fake: None }).unwrap();
        assert!(t.start("k", "1-1", Plan { mount: root.clone(), mb: Some(40), full: false, fake: None }).is_err());
        let s = wait(&t);
        assert_eq!((s.error.clone(), s.bad, s.done, s.total), (None, 0, 40, 40), "{s:?}");
        assert!(!s.write.is_empty() && !s.read.is_empty());

        t.start("k", "1-1", Plan { mount: root.clone(), mb: Some(48), full: false, fake: Some(35) }).unwrap();
        let s = wait(&t);
        assert_eq!((s.bad, s.first_bad), (13, Some(35)));

        // Fermata per lasciare il disco: niente resta indietro.
        t.start("k", "1-1", Plan { mount: root.clone(), mb: Some(400), full: false, fake: None }).unwrap();
        t.free("1-1");
        let s = t.status("k");
        assert!(!s.running && s.stopped);
        let left: Vec<_> = std::fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left, ["foto.jpg"]);
        let _ = std::fs::remove_dir_all(root);
    }
}
