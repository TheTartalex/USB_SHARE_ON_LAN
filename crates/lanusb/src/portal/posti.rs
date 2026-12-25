//! Le cartelle da cui LanChoice legge le foto, anche di rete. Si leggono e
//! basta: niente copie e niente scritture. L'elenco dei file resta in memoria
//! e si aggiorna da solo in secondo piano, così un NAS lento o spento non
//! ferma né i tablet né il server.

use super::{lock, random_hex, safe_name};
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path as FsPath, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub const FILE: &str = "lanchoice.json";
/// Oltre questo tempo l'elenco si ricontrolla, usando intanto quello di prima.
const FRESH: Duration = Duration::from_secs(20);
/// Se non risponde si riprova prima: quando torna, lo si vede subito.
const RETRY: Duration = Duration::from_secs(6);
/// Quanto si aspetta una cartella mai letta, quando serve per forza.
pub const PATIENCE: Duration = Duration::from_secs(25);
const MAX_FILES: usize = 40_000;
const MAX_DEPTH: usize = 5;
/// Una connessione di rete riuscita si riprova dopo.
const LINK_OK: Duration = Duration::from_secs(300);

/// Una cartella che il negozio ha aperto a LanChoice.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Place {
    pub id: String,
    pub name: String,
    /// `\\nas\foto`, `D:\Foto`, `/srv/foto`.
    pub path: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub places: Vec<Place>,
    /// Gli eventi nell'ordine deciso dal negozio.
    pub order: Vec<String>,
    /// Spazio massimo per le anteprime.
    pub cache_mb: u64,
}

impl Default for State {
    fn default() -> Self {
        Self { places: vec![], order: vec![], cache_mb: 500 }
    }
}

/// Una foto dentro una cartella: percorso relativo, con `/`.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub rel: String,
    pub size: u64,
}

/// Quello che si sa di una cartella.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub list: Arc<Vec<Entry>>,
    /// Cresce quando cambia qualcosa.
    pub version: u64,
    /// L'ultima lettura non è riuscita: `list` è quella di prima.
    pub error: Option<String>,
    /// Letta almeno una volta.
    pub known: bool,
}

#[derive(Default)]
struct Shelf {
    look: Mutex<(Look, Option<Instant>, bool)>,
    done: Condvar,
}

pub struct Places {
    file: PathBuf,
    /// Dove si montano i percorsi di rete su Linux.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    mounts: PathBuf,
    state: Mutex<State>,
    shelves: Mutex<HashMap<PathBuf, Arc<Shelf>>>,
    linked: Arc<Mutex<HashMap<String, Instant>>>,
}

impl Places {
    pub fn new(data_dir: &FsPath) -> Self {
        let state = std::fs::read(data_dir.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Self { file: data_dir.join(FILE), mounts: data_dir.join("rete"), state: Mutex::new(state), shelves: Mutex::default(), linked: Arc::default() }
    }

    pub fn get(&self) -> State {
        lock(&self.state).clone()
    }

    pub fn set(&self, f: impl FnOnce(&mut State)) -> Result<State, String> {
        let mut s = lock(&self.state);
        let mut n = s.clone();
        f(&mut n);
        let b = serde_json::to_vec_pretty(&n).map_err(|e| e.to_string())?;
        // Può contenere la password di una cartella di rete.
        crate::updater::save_secret(&self.file, &b).map_err(|e| e.to_string())?;
        *s = n.clone();
        Ok(n)
    }

    pub fn place(&self, id: &str) -> Option<Place> {
        lock(&self.state).places.iter().find(|p| p.id == id).cloned()
    }

    /// Dopo aver cambiato una cartella: si dimentica tutto e si rilegge.
    pub fn forget(&self, id: &str) {
        lock(&self.linked).remove(id);
        lock(&self.shelves).clear();
    }

    /// La cartella non serve più: se era montata si smonta.
    pub fn release(&self, id: &str) {
        self.forget(id);
        #[cfg(target_os = "linux")]
        if posti_id(id) {
            let at = self.mounts.join(id);
            let _ = std::process::Command::new("umount").arg("-l").arg(&at).output();
            // Solo se è vuota: se è ancora montata non si tocca niente.
            let _ = std::fs::remove_dir(at);
        }
    }

    /// La cartella vera di `rel` dentro `place`.
    pub fn root(&self, place: &Place, rel: &str) -> Option<PathBuf> {
        let base = self.base(place);
        inside(&base, rel)
    }

    fn base(&self, p: &Place) -> PathBuf {
        #[cfg(target_os = "linux")]
        if unc(&p.path).is_some() {
            return self.mounts.join(&p.id);
        }
        PathBuf::from(&p.path)
    }

    /// Apre il percorso di rete, se serve. Può metterci parecchio.
    pub fn connect(&self, p: &Place) -> Result<PathBuf, String> {
        let base = self.base(p);
        let fresh = lock(&self.linked).get(&p.id).is_some_and(|t| t.elapsed() < LINK_OK);
        if !fresh {
            net::open(p, &base)?;
            lock(&self.linked).insert(p.id.clone(), Instant::now());
        }
        Ok(base)
    }

    /// Prova una cartella prima di salvarla.
    pub fn test(&self, p: &Place) -> Result<usize, String> {
        lock(&self.linked).remove(&p.id);
        let base = self.connect(p)?;
        std::fs::read_dir(&base).map(|d| d.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).count()).map_err(|e| why(&e))
    }

    /// Le cartelle e quante foto ci sono dentro, per sceglierle.
    pub fn browse(&self, p: &Place, rel: &str) -> Result<(Vec<Folder>, usize), String> {
        let dir = inside(&self.connect(p)?, rel).ok_or_else(|| tr!("percorso non valido", "invalid path").to_string())?;
        let (dirs, photos) = level(&dir).map_err(|e| {
            lock(&self.linked).remove(&p.id);
            why(&e)
        })?;
        let v = dirs
            .into_iter()
            .take(2000)
            .enumerate()
            .map(|(i, name)| {
                // Oltre le prime si dice solo il nome: su un NAS costa.
                let (d, n) = if i < 300 { level(&dir.join(&name)).map(|(d, n)| (d.len(), n)).unwrap_or_default() } else { (0, 0) };
                Folder { name, dirs: d, photos: n }
            })
            .collect();
        Ok((v, photos))
    }

    /// Quello che si sa adesso di `rel`; se è vecchio si rilegge in secondo piano.
    pub fn look(&self, p: &Place, rel: &str) -> Look {
        self.shelf(p, rel).map(|s| lock(&s.look).0.clone()).unwrap_or_default()
    }

    /// Come [`Places::look`], aspettando la prima lettura.
    pub fn wait(&self, p: &Place, rel: &str) -> Look {
        let Some(s) = self.shelf(p, rel) else { return Look::default() };
        let g = lock(&s.look);
        let (g, _) = s.done.wait_timeout_while(g, PATIENCE, |g| !g.0.known && g.0.error.is_none()).unwrap_or_else(std::sync::PoisonError::into_inner);
        g.0.clone()
    }

    fn shelf(&self, p: &Place, rel: &str) -> Option<Arc<Shelf>> {
        let dir = self.root(p, rel)?;
        let s = lock(&self.shelves).entry(dir.clone()).or_default().clone();
        {
            let mut g = lock(&s.look);
            if g.2 || g.1.is_some_and(|t| t.elapsed() < if g.0.error.is_some() { RETRY } else { FRESH }) {
                return Some(s.clone());
            }
            g.2 = true;
        }
        let (s2, p, linked, base) = (s.clone(), p.clone(), self.linked.clone(), self.base(p));
        let started = std::thread::Builder::new().name("lanchoice".into()).spawn(move || {
            let fresh = lock(&linked).get(&p.id).is_some_and(|t| t.elapsed() < LINK_OK);
            let r = if fresh { Ok(()) } else { net::open(&p, &base) }.and_then(|()| scan(&dir).map_err(|e| why(&e)));
            match r {
                Ok(_) => lock(&linked).insert(p.id.clone(), Instant::now()),
                Err(_) => lock(&linked).remove(&p.id),
            };
            let mut g = lock(&s2.look);
            match r {
                Ok(v) => {
                    if !g.0.known || *g.0.list != v {
                        g.0.list = Arc::new(v);
                        g.0.version += 1;
                    }
                    (g.0.known, g.0.error) = (true, None);
                }
                Err(e) => {
                    if g.0.error.is_none() {
                        tracing::warn!("LanChoice: «{}» non si legge: {e}", p.name);
                        g.0.version += 1;
                    }
                    g.0.error = Some(e);
                }
            }
            (g.1, g.2) = (Some(Instant::now()), false);
            s2.done.notify_all();
        });
        if started.is_err() {
            lock(&s.look).2 = false;
        }
        Some(s)
    }
}

#[derive(Debug, Serialize)]
pub struct Folder {
    pub name: String,
    pub dirs: usize,
    pub photos: usize,
}

/// `rel` dentro `base`, senza poterne uscire.
pub fn inside(base: &FsPath, rel: &str) -> Option<PathBuf> {
    let mut p = base.to_path_buf();
    for c in rel.split('/').filter(|c| !c.is_empty()) {
        p.push(plain(c)?);
    }
    Some(p)
}

/// Un pezzo di percorso normale, scritto com'è sul disco.
fn plain(c: &str) -> Option<&str> {
    safe_name(c).is_some_and(|n| n == c).then_some(c)
}

/// Cartelle di servizio di NAS e sistemi.
fn hidden(name: &str) -> bool {
    name.starts_with(['.', '@', '#', '$']) || name.eq_ignore_ascii_case("System Volume Information") || name.eq_ignore_ascii_case("Thumbs.db")
}

/// Cartelle e numero di foto direttamente dentro `dir`.
fn level(dir: &FsPath) -> std::io::Result<(Vec<String>, usize)> {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if hidden(&name) || plain(&name).is_none() {
            continue;
        }
        match kind(&e) {
            Some(true) => dirs.push(name),
            Some(false) if crate::thumb::can(FsPath::new(&name)) => files.push(Entry { rel: name, size: 0 }),
            _ => {}
        }
    }
    dirs.sort_by_key(|d| natural(d));
    Ok((dirs, pairs(files).len()))
}

/// Cartella? I collegamenti contano per quello a cui portano.
fn kind(e: &std::fs::DirEntry) -> Option<bool> {
    let t = e.file_type().ok()?;
    if t.is_symlink() { std::fs::metadata(e.path()).ok().map(|m| m.is_dir()) } else { Some(t.is_dir()) }
}

/// Tutte le foto sotto `dir`.
fn scan(dir: &FsPath) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    let mut todo = vec![(String::new(), 0)];
    while let Some((rel, depth)) = todo.pop() {
        let rd = match std::fs::read_dir(if rel.is_empty() { dir.to_path_buf() } else { dir.join(&rel) }) {
            Ok(d) => d,
            // Una sottocartella vietata non nasconde le altre.
            Err(e) if !rel.is_empty() && e.kind() == std::io::ErrorKind::PermissionDenied => continue,
            Err(e) => return Err(e),
        };
        for e in rd {
            let e = e?;
            let name = e.file_name().to_string_lossy().into_owned();
            if hidden(&name) || plain(&name).is_none() {
                continue;
            }
            let path = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match kind(&e) {
                Some(true) if depth < MAX_DEPTH => todo.push((path, depth + 1)),
                Some(false) if crate::thumb::can(FsPath::new(&path)) && out.len() < MAX_FILES => {
                    let size = if e.file_type().is_ok_and(|t| t.is_symlink()) { std::fs::metadata(e.path()) } else { e.metadata() }.map_or(0, |m| m.len());
                    out.push(Entry { rel: path, size });
                }
                _ => {}
            }
        }
    }
    let mut out = pairs(out);
    // Prima le foto sciolte, poi cartella per cartella.
    out.sort_by_cached_key(|x| x.rel.rsplit_once('/').map_or_else(|| (vec![], natural(&x.rel)), |(d, f)| (natural(d), natural(f))));
    Ok(out)
}

/// Negativo e JPEG dello stesso scatto sono una foto sola: resta il JPEG.
fn pairs(v: Vec<Entry>) -> Vec<Entry> {
    let stem = |r: &str| r.rsplit_once('.').map_or(r, |x| x.0).to_lowercase();
    let jpg: std::collections::HashSet<String> = v.iter().filter(|x| !crate::thumb::raw(FsPath::new(&x.rel))).map(|x| stem(&x.rel)).collect();
    v.into_iter().filter(|x| !crate::thumb::raw(FsPath::new(&x.rel)) || !jpg.contains(&stem(&x.rel))).collect()
}

/// «Foto 2» prima di «Foto 10».
pub fn natural(s: &str) -> Vec<(u8, u64, String)> {
    let mut out: Vec<(u8, u64, String)> = Vec::new();
    for c in s.to_lowercase().chars() {
        let last = out.last_mut();
        match (c.to_digit(10), last) {
            (Some(d), Some((0, n, _))) if *n < u64::MAX / 100 => *n = *n * 10 + u64::from(d),
            (Some(d), _) => out.push((0, u64::from(d), String::new())),
            // La fine di una cartella viene prima di ogni lettera.
            (None, Some((1, _, t))) if c != '/' && !t.is_empty() => t.push(c),
            (None, _) => out.push((1, 0, if c == '/' { String::new() } else { c.to_string() })),
        }
    }
    out
}

fn why(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => tr!("la cartella non c'è, o il computer che la tiene è spento", "the folder is not there, or the computer holding it is off").into(),
        std::io::ErrorKind::PermissionDenied => tr!("il server LanUSB non ha il permesso di leggerla: controlla nome utente e password", "the LanUSB server is not allowed to read it: check user name and password").into(),
        _ => e.to_string(),
    }
}

/// `(computer, resto)` di un percorso di rete.
pub fn unc(p: &str) -> Option<(String, String)> {
    let p = p.trim().replace('\\', "/");
    let r = p.strip_prefix("smb:").unwrap_or(&p).strip_prefix("//")?;
    let (host, rest) = r.split_once('/')?;
    let rest = rest.trim_matches('/');
    (!host.is_empty() && !rest.is_empty()).then(|| (host.to_string(), rest.to_string()))
}

/// Il percorso come lo deve usare il server, o perché non va bene.
pub fn clean(path: &str) -> Result<String, String> {
    let p = path.trim().trim_matches('"').trim();
    if p.chars().any(char::is_control) || p.len() > 500 {
        return Err(tr!("percorso non valido", "invalid path").into());
    }
    if let Some((h, r)) = unc(p) {
        if r.split('/').any(|c| c == ".." || c == ".") || h.contains(['"', ',']) {
            return Err(tr!("percorso non valido", "invalid path").into());
        }
        return Ok(format!(r"\\{h}\{}", r.replace('/', "\\")));
    }
    // Una lettera di rete esiste solo per chi è entrato in Windows: al
    // servizio serve il percorso vero.
    #[cfg(windows)]
    if let Some(real) = net::mapped(p) {
        return Ok(real);
    }
    if !FsPath::new(p).is_absolute() || p.split(['/', '\\']).any(|c| c == "..") {
        return Err(tr!("scrivi il percorso completo, per esempio \\\\NAS\\Foto oppure D:\\Foto", "write the full path, such as \\\\NAS\\Photos or D:\\Photos").into());
    }
    Ok(p.to_string())
}

#[cfg(target_os = "linux")]
fn posti_id(id: &str) -> bool {
    id.len() == 8 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn new_id() -> String {
    random_hex(4)
}

#[cfg(windows)]
mod net {
    use super::{tr, unc, FsPath, Place};
    use windows_sys::Win32::NetworkManagement::WNet::{WNetAddConnection2W, WNetCancelConnection2W, CONNECT_TEMPORARY, NETRESOURCEW, RESOURCETYPE_DISK};

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Entra nella cartella di rete con il suo nome utente. Senza, vale
    /// l'accesso che il server ha già.
    pub fn open(p: &Place, _: &FsPath) -> Result<(), String> {
        let Some((host, rest)) = unc(&p.path) else { return Ok(()) };
        if p.user.is_empty() {
            return Ok(());
        }
        let share = format!(r"\\{host}\{}", rest.split('/').next().unwrap_or_default());
        let (mut remote, user, pass) = (w(&share), w(&p.user), w(&p.password));
        // SAFETY: le stringhe finiscono con zero e vivono fino alla fine.
        let go = |remote: &mut Vec<u16>| unsafe {
            let mut r: NETRESOURCEW = std::mem::zeroed();
            r.dwType = RESOURCETYPE_DISK;
            r.lpRemoteName = remote.as_mut_ptr();
            WNetAddConnection2W(&r, pass.as_ptr(), user.as_ptr(), CONNECT_TEMPORARY)
        };
        let mut e = go(&mut remote);
        // Già aperta con un altro nome: si chiude e si riprova.
        if e == 1219 {
            // SAFETY: come sopra.
            unsafe { WNetCancelConnection2W(remote.as_ptr(), 0, 1) };
            e = go(&mut remote);
        }
        match e {
            // 85 e 1219: c'è già una connessione; dirà la lettura se basta.
            0 | 85 | 1219 => Ok(()),
            5 | 86 | 1326 | 1327 | 1331 | 2202 => Err(tr!("nome utente o password della cartella di rete non validi", "wrong user name or password for the network folder").into()),
            53 | 51 | 64 | 121 | 1231 | 1203 => Err(tr!(format!("il computer o NAS «{host}» non risponde: è acceso e in rete?"), format!("the computer or NAS “{host}” is not answering: is it on and connected?"))),
            67 => Err(tr!(format!("su «{host}» non c'è una cartella condivisa con questo nome"), format!("there is no shared folder with this name on “{host}”"))),
            n => Err(std::io::Error::from_raw_os_error(n as i32).to_string()),
        }
    }

    /// `Z:\Foto` → `\\nas\condivisa\Foto`, se Z: è un'unità di rete di
    /// qualcuno che usa questo PC.
    pub fn mapped(p: &str) -> Option<String> {
        let mut c = p.chars();
        let l = c.next().filter(char::is_ascii_alphabetic)?;
        if c.next() != Some(':') {
            return None;
        }
        let root = lanusb_core::system_changes::mapped_drive(l)?;
        Some(format!("{}{}", root.trim_end_matches('\\'), c.as_str().replace('/', "\\").trim_end_matches('\\')))
    }
}

#[cfg(target_os = "linux")]
mod net {
    use super::{tr, unc, FsPath, Place};
    use std::process::Command;

    /// Monta in sola lettura il percorso di rete.
    pub fn open(p: &Place, at: &FsPath) -> Result<(), String> {
        let Some((host, rest)) = unc(&p.path) else { return Ok(()) };
        let from = format!("//{host}/{rest}");
        let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
        let me = at.to_string_lossy().replace(' ', "\\040");
        if let Some(l) = mounts.lines().find(|l| l.split(' ').nth(1) == Some(&me)) {
            if l.split(' ').next().is_some_and(|x| x.replace("\\040", " ").eq_ignore_ascii_case(&from)) && std::fs::read_dir(at).is_ok() {
                return Ok(());
            }
            let _ = Command::new("umount").arg("-l").arg(at).output();
        }
        std::fs::create_dir_all(at).map_err(|e| e.to_string())?;
        // La password non passa dalla riga di comando.
        let cred = at.with_extension("credenziali");
        let (domain, user) = p.user.split_once('\\').unwrap_or(("", &p.user));
        let text = format!("username={user}\npassword={}\n{}", p.password, if domain.is_empty() { String::new() } else { format!("domain={domain}\n") });
        crate::updater::save_secret(&cred, text.as_bytes()).map_err(|e| e.to_string())?;
        let who = if p.user.is_empty() { "guest".to_string() } else { format!("credentials={}", cred.display()) };
        let r = Command::new("mount").args(["-t", "cifs", &from]).arg(at).args(["-o", &format!("ro,soft,nosuid,nodev,noexec,iocharset=utf8,{who}")]).output();
        let _ = std::fs::remove_file(&cred);
        match r {
            Ok(o) if o.status.success() => Ok(()),
            Ok(o) => {
                let t = String::from_utf8_lossy(&o.stderr).trim().to_string();
                Err(if t.contains("error(13)") {
                    tr!("nome utente o password della cartella di rete non validi", "wrong user name or password for the network folder").into()
                } else if t.contains("error(2)") {
                    tr!(format!("su «{host}» non c'è una cartella condivisa con questo nome"), format!("there is no shared folder with this name on “{host}”"))
                } else if t.contains("helper program") || t.contains("unknown filesystem") || t.contains("bad option") {
                    tr!("manca il supporto alle cartelle di Windows: sudo apt install cifs-utils", "support for Windows folders is missing: sudo apt install cifs-utils").into()
                } else {
                    t.lines().next().unwrap_or_default().to_string()
                })
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod net {
    use super::{tr, unc, FsPath, Place};

    pub fn open(p: &Place, _: &FsPath) -> Result<(), String> {
        if unc(&p.path).is_some() {
            return Err(tr!("sul Mac collega prima la cartella dal Finder, poi scrivi /Volumes/ e il suo nome", "on a Mac connect the folder in Finder first, then write /Volumes/ and its name").into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_paths() {
        assert_eq!(unc(r"\\NAS\Foto\2026"), Some(("NAS".into(), "Foto/2026".into())));
        assert_eq!(unc("smb://nas/foto/"), Some(("nas".into(), "foto".into())));
        for bad in ["/srv/foto", r"D:\Foto", r"\\NAS", r"\\", "smb://nas/"] {
            assert_eq!(unc(bad), None, "{bad}");
        }
        assert_eq!(clean(" \"//NAS/Foto/2026/\" ").as_deref(), Ok(r"\\NAS\Foto\2026"));
        for bad in ["", "Foto", r"\\NAS\Foto\..\Altro", "a\nb"] {
            assert!(clean(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn nobody_leaves_the_folder() {
        let b = FsPath::new("base");
        assert_eq!(inside(b, "Cresima/Rossi Anna"), Some(b.join("Cresima").join("Rossi Anna")));
        for bad in ["..", "a/../..", r"a\..", "C:/x", "a/ b", ".git"] {
            assert_eq!(inside(b, bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_sort_like_people_do() {
        let mut v = ["Foto 10/a", "foto 2/b", "Foto 2/a", "Foto", "Foto 2b"];
        v.sort_by_key(|x| natural(x));
        assert_eq!(v, ["Foto", "Foto 2/a", "foto 2/b", "Foto 2b", "Foto 10/a"]);
    }

    #[test]
    fn a_folder_is_read_in_place() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("nas");
        for f in ["Chiesa/DSC_2.JPG", "Chiesa/DSC_10.jpg", "Chiesa/DSC_2.NEF", "Chiesa/solo.nef", "Chiesa/@eaDir/x.jpg", "Chiesa/._DSC_2.JPG", "Chiesa/note.txt", "Individuali/Rossi/a.png"] {
            let p = src.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"12345").unwrap();
        }
        let s = Places::new(d.path());
        let p = Place { id: "a1".into(), name: "NAS".into(), path: src.to_string_lossy().into(), ..Default::default() };
        assert_eq!(s.test(&p), Ok(2));
        let l = s.wait(&p, "Chiesa");
        // Il negativo c'è solo se manca il suo JPEG.
        assert_eq!(l.list.iter().map(|e| e.rel.as_str()).collect::<Vec<_>>(), ["DSC_2.JPG", "DSC_10.jpg", "solo.nef"]);
        assert!(l.known && l.error.is_none() && l.list[0].size == 5);
        let (dirs, n) = s.browse(&p, "").unwrap();
        assert_eq!((dirs.iter().map(|d| (d.name.as_str(), d.dirs, d.photos)).collect::<Vec<_>>(), n), (vec![("Chiesa", 0, 3), ("Individuali", 1, 0)], 0));
        // Il NAS si spegne: l'elenco di prima resta, e si dice perché.
        std::fs::rename(&src, d.path().join("spento")).unwrap();
        let shelf = s.shelf(&p, "Chiesa").unwrap();
        lock(&shelf.look).1 = None;
        s.shelf(&p, "Chiesa");
        for _ in 0..200 {
            if s.look(&p, "Chiesa").error.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let l = s.look(&p, "Chiesa");
        assert!(l.known && l.list.len() == 3 && l.error.is_some());
        assert!(s.wait(&p, "Mai vista").error.is_some());
    }

    #[test]
    fn settings_survive() {
        let d = tempfile::tempdir().unwrap();
        let s = Places::new(d.path());
        assert_eq!(s.get().cache_mb, 500);
        s.set(|x| x.places.push(Place { id: "a".into(), path: r"\\NAS\Foto".into(), ..Default::default() })).unwrap();
        assert_eq!(Places::new(d.path()).get().places.len(), 1);
    }
}
