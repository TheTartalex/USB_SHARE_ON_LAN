//! **Chiavette e dischi USB.**
//!
//! * **USB fisico**: il disco passa alla postazione come se fosse collegato
//!   lì. Prima di passarlo il principale scrive i dati in sospeso e lo
//!   smonta; prima di scollegarlo la postazione fa lo stesso (rimozione
//!   sicura), così nessun file resta a metà.
//! * **AutoShare**: il disco resta montato sul principale e tutte le
//!   postazioni ammesse ne vedono i file insieme (elenco, scarica, carica,
//!   nuova cartella, rinomina, elimina), anche in sola lettura; dalla
//!   finestra di LanUSB si può chiedere la rimozione sicura.
//!
//! Il disco si riconosce dal dispositivo USB: sul principale dalla porta
//! (busid), sulla postazione da VID:PID e numero di serie.

use lanusb_core::model::UsbDeviceInfo;
use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

/// Un volume (partizione montata) del disco.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Volume {
    /// Dove è montato (Windows: `E:\`).
    pub mount: PathBuf,
    /// Etichetta (es. "CHIAVETTA"), vuota se non ce l'ha.
    pub label: String,
    /// File system (FAT32, exFAT, NTFS, ext4...).
    pub fs: String,
    pub total: u64,
    pub free: u64,
}

/// Stato del disco per le postazioni.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct StorageInfo {
    pub volumes: Vec<Volume>,
    /// Le postazioni possono solo leggere (impostazione del dispositivo).
    pub read_only: bool,
}

/// Elemento di una cartella.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
    /// Secondi dal 1970.
    pub modified: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Listing {
    /// Percorso dentro il volume, con `/` (radice: "").
    pub path: String,
    pub entries: Vec<Entry>,
}

/// Come riconoscere il dispositivo USB.
#[derive(Debug, Clone, Default)]
pub struct Ident {
    /// Porta sul bus (solo sul PC dove il dispositivo è collegato davvero).
    pub busid: Option<String>,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub serial: Option<String>,
}

impl Ident {
    pub fn host(info: &UsbDeviceInfo) -> Self {
        Self { busid: Some(info.busid.clone()), vid: info.vid, pid: info.pid, serial: info.serial.clone() }
    }
}

// ------------------------------------------------------------ percorsi

/// Percorso relativo dentro il volume: niente `..`, niente percorsi
/// assoluti o unità. Restituisce i componenti.
pub fn clean_rel(rel: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    for c in Path::new(&rel.replace('\\', "/")).components() {
        match c {
            Component::Normal(s) => {
                let s = s.to_str()?;
                // Nomi che Windows non accetta o che ingannano.
                if s.contains(':') || s.trim().is_empty() {
                    return None;
                }
                parts.push(s.to_string());
            }
            Component::CurDir | Component::RootDir => {}
            Component::ParentDir | Component::Prefix(_) => return None,
        }
    }
    Some(parts)
}

/// Percorso sul disco per `rel`, che deve restare dentro `root` anche
/// seguendo i collegamenti simbolici. `must_exist = false` per un file o
/// una cartella da creare (deve esistere la cartella che lo contiene).
pub fn resolve(root: &Path, rel: &str, must_exist: bool) -> Option<PathBuf> {
    let parts = clean_rel(rel)?;
    let base = std::fs::canonicalize(root).ok()?;
    let mut p = base.clone();
    for s in &parts {
        p.push(s);
    }
    // Se il nome c'è già (anche come collegamento simbolico) si controlla lui:
    // scrivere su un collegamento che punta fuori dal volume non si deve.
    let exists = std::fs::symlink_metadata(&p).is_ok();
    let check = if must_exist || exists || parts.is_empty() { p.clone() } else { p.parent()?.to_path_buf() };
    let real = std::fs::canonicalize(&check).ok()?;
    real.starts_with(&base).then_some(p)
}

fn modified(m: &std::fs::Metadata) -> u64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

/// File e cartelle (prima le cartelle, poi in ordine alfabetico), senza
/// i file di sistema nascosti dei vari sistemi.
pub fn list(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if hidden(&name) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        v.push(Entry { dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, modified: modified(&m), name });
    }
    v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(v)
}

fn hidden(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with('.') || ["system volume information", "$recycle.bin", "recycler", "lost+found"].contains(&n.as_str()) || n.ends_with(".lanusb-part")
}

/// Spazio del volume che contiene `p`: (totale, libero).
pub fn space(p: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
            return None;
        }
        let f = s.f_frsize as u64;
        return Some((s.f_blocks as u64 * f, s.f_bavail as u64 * f));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let (mut free, mut total, mut all_free) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), &mut free, &mut total, &mut all_free) } == 0 {
            return None;
        }
        return Some((total, free));
    }
    #[allow(unreachable_code)]
    None
}

fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
    let mut c = std::process::Command::new(cmd);
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let o = c.output().map_err(|e| format!("{cmd}: {e}"))?;
    let out = lanusb_core::text::decode(&o.stdout).into_owned();
    if o.status.success() {
        Ok(out)
    } else {
        Err(format!("{cmd}: {}", lanusb_core::text::decode(&o.stderr).trim().lines().last().unwrap_or_default()))
    }
}

// ------------------------------------------------------------ prove

/// Disco finto del principale di prova (`--backend mock`): una cartella
/// con qualche file.
pub fn mock_volume(data_dir: &Path, busid: &str) -> Volume {
    let root = data_dir.join("mock-usb").join(busid.replace(['/', '\\', ':'], "_"));
    if !root.exists() {
        let _ = std::fs::create_dir_all(root.join("Foto"));
        let _ = std::fs::write(root.join("LEGGIMI.txt"), "Chiavetta di prova di LanUSB.\n");
        let _ = std::fs::write(root.join("Foto").join("esempio.jpg"), crate::video::test_jpeg(1));
    }
    let (total, free) = space(&root).unwrap_or((0, 0));
    Volume { mount: root, label: "LANUSB-PROVA".into(), fs: "mock".into(), total, free }
}

// ------------------------------------------------------------ volumi

/// Volumi montati del disco. Sul principale (Linux) monta le partizioni
/// che non lo sono ancora quando `mount_missing` è vero.
pub fn volumes(id: &Ident, mount_missing: bool) -> Vec<Volume> {
    #[cfg(target_os = "linux")]
    return linux::volumes(id, mount_missing);
    #[cfg(windows)]
    {
        let _ = mount_missing;
        return win::volumes(id);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = mount_missing;
        return mac::volumes(id);
    }
    #[allow(unreachable_code)]
    {
        let _ = (id, mount_missing);
        Vec::new()
    }
}

/// Scrive i dati in sospeso e smonta i volumi del disco: dopo si può
/// staccare il disco (o passarlo a un altro PC). `power_off`: sul
/// principale lo spegne anche (rimozione sicura vera e propria).
pub fn eject(id: &Ident, power_off: bool) -> Result<String, String> {
    #[cfg(target_os = "linux")]
    return linux::eject(id, power_off);
    #[cfg(windows)]
    return win::eject(id, power_off);
    #[cfg(target_os = "macos")]
    {
        let _ = power_off;
        return mac::eject(id);
    }
    #[allow(unreachable_code)]
    {
        let _ = (id, power_off);
        Err(tr!("non disponibile su questo sistema", "not available on this system").into())
    }
}

/// Istanze di Windows del dispositivo USB (di solito una).
#[cfg(windows)]
pub fn instances(id: &Ident) -> Vec<String> {
    win::find(id).into_iter().map(|f| f.usb).collect()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;

    /// Cartella del dispositivo USB in /sys.
    fn usb_dir(id: &Ident) -> Option<PathBuf> {
        let base = Path::new("/sys/bus/usb/devices");
        if let Some(b) = &id.busid {
            let p = base.join(b);
            if p.exists() {
                return std::fs::canonicalize(p).ok();
            }
        }
        let hex = |p: &Path, f: &str| std::fs::read_to_string(p.join(f)).ok().and_then(|s| u16::from_str_radix(s.trim(), 16).ok());
        for e in std::fs::read_dir(base).ok()?.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().contains(':') {
                continue;
            }
            if hex(&p, "idVendor") != id.vid || hex(&p, "idProduct") != id.pid || id.vid.is_none() {
                continue;
            }
            let serial = std::fs::read_to_string(p.join("serial")).ok().map(|s| s.trim().to_string());
            if id.serial.is_some() && serial != id.serial {
                continue;
            }
            return std::fs::canonicalize(p).ok();
        }
        None
    }

    /// Dischi (sdX) del dispositivo e le loro partizioni (o il disco intero).
    pub fn block_devices(id: &Ident) -> Vec<(String, Vec<String>)> {
        let Some(usb) = usb_dir(id) else { return Vec::new() };
        let mut out = Vec::new();
        for e in std::fs::read_dir("/sys/block").into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(real) = std::fs::canonicalize(e.path()) else { continue };
            if !real.starts_with(&usb) {
                continue;
            }
            let mut parts: Vec<String> = std::fs::read_dir(e.path())
                .into_iter()
                .flatten()
                .flatten()
                .map(|p| p.file_name().to_string_lossy().into_owned())
                .filter(|p| p.starts_with(&name) && p != &name)
                .collect();
            parts.sort();
            if parts.is_empty() {
                parts.push(name.clone());
            }
            out.push((name, parts));
        }
        out.sort();
        out
    }

    /// Punti di montaggio da /proc/self/mounts: dispositivo → (cartella, fs).
    fn mounts() -> Vec<(String, PathBuf, String)> {
        let unescape = |s: &str| s.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\");
        std::fs::read_to_string("/proc/self/mounts")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut f = l.split(' ');
                let dev = f.next()?;
                let dir = f.next()?;
                let fs = f.next()?;
                Some((unescape(dev), PathBuf::from(unescape(dir)), fs.to_string()))
            })
            .collect()
    }

    fn label_of(dev: &str) -> String {
        for e in std::fs::read_dir("/dev/disk/by-label").into_iter().flatten().flatten() {
            if std::fs::canonicalize(e.path()).ok().is_some_and(|p| p == Path::new("/dev").join(dev)) {
                return e.file_name().to_string_lossy().replace("\\x20", " ");
            }
        }
        String::new()
    }

    fn mount(dev: &str) -> Result<(), String> {
        let path = format!("/dev/{dev}");
        if run("udisksctl", &["mount", "-b", &path, "--no-user-interaction"]).is_ok() {
            return Ok(());
        }
        let label = label_of(dev);
        let dir = Path::new("/media/lanusb").join(if label.is_empty() { dev.to_string() } else { label.replace('/', "_") });
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        run("mount", &[&path, &dir.to_string_lossy()]).map(|_| ())
    }

    pub fn volumes(id: &Ident, mount_missing: bool) -> Vec<Volume> {
        let disks = block_devices(id);
        let mut out = Vec::new();
        for (_, parts) in &disks {
            for p in parts {
                let dev = format!("/dev/{p}");
                let find = || mounts().into_iter().find(|(d, _, _)| d == &dev || std::fs::canonicalize(d).ok().is_some_and(|c| c == Path::new(&dev)));
                let mut m = find();
                if m.is_none() && mount_missing && mount(p).is_ok() {
                    m = find();
                }
                if let Some((_, dir, fs)) = m {
                    let (total, free) = space(&dir).unwrap_or((0, 0));
                    out.push(Volume { label: label_of(p), mount: dir, fs, total, free });
                }
            }
        }
        out
    }

    pub fn eject(id: &Ident, power_off: bool) -> Result<String, String> {
        let disks = block_devices(id);
        if disks.is_empty() {
            return Err(tr!("disco non trovato su questo PC", "disk not found on this PC").into());
        }
        let _ = run("sync", &[]);
        let mut done = Vec::new();
        for (disk, parts) in &disks {
            for p in parts {
                let dev = format!("/dev/{p}");
                for (d, dir, _) in mounts() {
                    if d == dev {
                        run("udisksctl", &["unmount", "-b", &dev, "--no-user-interaction"]).or_else(|_| run("umount", &[&dir.to_string_lossy()])).map_err(|e| {
                            tr!(format!("{} è in uso: chiudi i file aperti e riprova ({e})", dir.display()), format!("{} is in use: close the open files and try again ({e})", dir.display()))
                        })?;
                        done.push(dir.display().to_string());
                    }
                }
            }
            if power_off {
                let _ = run("udisksctl", &["power-off", "-b", &format!("/dev/{disk}"), "--no-user-interaction"]);
            }
        }
        Ok(if done.is_empty() { tr!("nessun volume montato", "no mounted volume").into() } else { done.join(", ") })
    }
}

#[cfg(windows)]
mod win {
    use super::*;

    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    pub(super) struct Found {
        pub(super) usb: String,
        #[serde(default)]
        letters: Vec<String>,
    }

    /// Dispositivo USB (istanza) e lettere di unità dei suoi dischi.
    pub(super) fn find(id: &Ident) -> Vec<Found> {
        let (Some(vid), Some(pid)) = (id.vid, id.pid) else { return Vec::new() };
        // Il numero di serie lo scrive il dispositivo: dentro la stringa e senza
        // caratteri jolly di -like.
        let serial = lanusb_core::text::ps_escape(&id.serial.clone().unwrap_or_default().replace(['*', '?', '[', ']', '`'], ""));
        // Dischi figli (anche attraverso un'interfaccia composita) del
        // dispositivo USB, abbinati ai dischi di Windows dal percorso.
        let script = format!(
            r#"$ErrorActionPreference='SilentlyContinue'
$disks = Get-Disk
$out = @()
foreach ($u in Get-PnpDevice -PresentOnly | Where-Object {{ $_.InstanceId -like 'USB\VID_{vid:04X}&PID_{pid:04X}\*' }}) {{
  if ('{serial}' -ne '' -and $u.InstanceId -notlike '*\{serial}') {{ continue }}
  $ids = @(); $todo = @($u.InstanceId)
  for ($i = 0; $i -lt 3 -and $todo.Count; $i++) {{
    $next = @()
    foreach ($t in $todo) {{ $k = (Get-PnpDeviceProperty -InstanceId $t -KeyName DEVPKEY_Device_Children).Data; if ($k) {{ $next += $k }} }}
    $ids += $next; $todo = $next
  }}
  $letters = @()
  foreach ($d in $disks) {{
    $p = ($d.Path -replace '^\\\\\?\\','' -replace '#\{{[^}}]*\}}$','' -replace '#','\')
    if ($ids -contains $p) {{ $letters += @(Get-Partition -DiskNumber $d.Number | Where-Object DriveLetter | ForEach-Object {{ [string]$_.DriveLetter }}) }}
  }}
  $out += [pscustomobject]@{{ Usb = $u.InstanceId; Letters = @($letters) }}
}}
ConvertTo-Json -Depth 3 -InputObject @($out)"#
        );
        let Ok(o) = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &script]) else { return Vec::new() };
        serde_json::from_str(o.trim()).unwrap_or_default()
    }

    fn volume_info(root: &Path) -> (String, String) {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
        let w: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        let mut label = [0u16; 261];
        let mut fs = [0u16; 261];
        let ok = unsafe { GetVolumeInformationW(w.as_ptr(), label.as_mut_ptr(), 261, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 261) };
        if ok == 0 {
            return (String::new(), String::new());
        }
        let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
        (s(&label), s(&fs))
    }

    pub fn volumes(id: &Ident) -> Vec<Volume> {
        let mut out = Vec::new();
        for f in find(id) {
            for l in f.letters {
                let mount = PathBuf::from(format!("{l}:\\"));
                let (label, fs) = volume_info(&mount);
                let (total, free) = space(&mount).unwrap_or((0, 0));
                out.push(Volume { mount, label, fs, total, free });
            }
        }
        out
    }

    /// Richiesta di espulsione al gestore dei dispositivi (come «Rimozione
    /// sicura dell'hardware»): Windows scrive i dati in sospeso e rifiuta
    /// se un programma ha file aperti.
    fn request_eject(instance: &str) -> Result<(), String> {
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{CM_Locate_DevNodeW, CM_Request_Device_EjectW, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS, PNP_VETO_TYPE};
        let w: Vec<u16> = instance.encode_utf16().chain([0]).collect();
        let mut dn = 0u32;
        if unsafe { CM_Locate_DevNodeW(&mut dn, w.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
            return Err(tr!("dispositivo non trovato", "device not found").into());
        }
        let mut veto: PNP_VETO_TYPE = 0;
        let mut name = [0u16; 512];
        let r = unsafe { CM_Request_Device_EjectW(dn, &mut veto, name.as_mut_ptr(), name.len() as u32, 0) };
        if r != CR_SUCCESS || veto != 0 {
            return Err(tr!(
                "Windows non può espellerlo ora: un programma sta usando dei file del disco. Chiudili e riprova",
                "Windows cannot eject it now: a program is using files on the disk. Close them and try again"
            )
            .into());
        }
        Ok(())
    }

    pub fn eject(id: &Ident, power_off: bool) -> Result<String, String> {
        let found = find(id);
        if found.is_empty() {
            return Err(tr!("disco non trovato su questo PC", "disk not found on this PC").into());
        }
        let mut done = Vec::new();
        for f in &found {
            for l in &f.letters {
                // Dati in sospeso sul disco.
                let _ = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &format!("Write-VolumeCache -DriveLetter {l}")]);
                done.push(format!("{l}:"));
            }
            if power_off {
                request_eject(&f.usb)?;
            }
        }
        Ok(if done.is_empty() { tr!("nessun volume", "no volume").into() } else { done.join(", ") })
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    /// Dischi (diskN) del dispositivo secondo system_profiler.
    fn disks(id: &Ident) -> Vec<String> {
        let Ok(o) = run("system_profiler", &["SPUSBDataType", "-json"]) else { return Vec::new() };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&o) else { return Vec::new() };
        let mut out = Vec::new();
        fn walk(v: &serde_json::Value, id: &Ident, out: &mut Vec<String>) {
            if let Some(items) = v.get("_items").and_then(|i| i.as_array()) {
                for it in items {
                    let hex = |k: &str| it.get(k).and_then(|s| s.as_str()).and_then(|s| u16::from_str_radix(s.trim_start_matches("0x").split_whitespace().next().unwrap_or(""), 16).ok());
                    let serial = it.get("serial_num").and_then(|s| s.as_str()).map(String::from);
                    if hex("vendor_id") == id.vid && hex("product_id") == id.pid && (id.serial.is_none() || serial == id.serial) {
                        for m in it.get("Media").and_then(|m| m.as_array()).into_iter().flatten() {
                            if let Some(b) = m.get("bsd_name").and_then(|b| b.as_str()) {
                                out.push(b.to_string());
                            }
                        }
                    }
                    walk(it, id, out);
                }
            }
        }
        for bus in v.get("SPUSBDataType").and_then(|b| b.as_array()).into_iter().flatten() {
            walk(&serde_json::json!({ "_items": [bus] }), id, &mut out);
        }
        out
    }

    pub fn volumes(id: &Ident) -> Vec<Volume> {
        let disks = disks(id);
        let Ok(m) = run("mount", &[]) else { return Vec::new() };
        let mut out = Vec::new();
        for l in m.lines() {
            // /dev/disk4s1 on /Volumes/USB (msdos, local, nodev, ...)
            let Some((dev, rest)) = l.split_once(" on ") else { continue };
            let Some(name) = dev.strip_prefix("/dev/") else { continue };
            if !disks.iter().any(|d| name == d || name.strip_prefix(d.as_str()).is_some_and(|r| r.starts_with('s'))) {
                continue;
            }
            let Some((dir, opts)) = rest.rsplit_once(" (") else { continue };
            let mount = PathBuf::from(dir);
            let (total, free) = space(&mount).unwrap_or((0, 0));
            let label = mount.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(Volume { mount, label, fs: opts.split(',').next().unwrap_or("").to_string(), total, free });
        }
        out
    }

    pub fn eject(id: &Ident) -> Result<String, String> {
        let disks = disks(id);
        if disks.is_empty() {
            return Err(tr!("disco non trovato su questo PC", "disk not found on this PC").into());
        }
        for d in &disks {
            run("diskutil", &["eject", d])?;
        }
        Ok(disks.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_escaping_paths() {
        assert_eq!(clean_rel("Foto/2024").unwrap(), vec!["Foto", "2024"]);
        assert_eq!(clean_rel("/Foto/./a.jpg").unwrap(), vec!["Foto", "a.jpg"]);
        assert_eq!(clean_rel("").unwrap(), Vec::<String>::new());
        assert!(clean_rel("../etc").is_none());
        assert!(clean_rel("Foto/../../x").is_none());
        assert!(clean_rel("C:/Windows").is_none());
        assert!(clean_rel("a\\..\\..\\b").is_none());
    }

    #[test]
    fn resolves_inside_root_only() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("vol");
        std::fs::create_dir_all(root.join("Foto")).unwrap();
        std::fs::write(root.join("Foto/a.jpg"), b"x").unwrap();
        assert!(resolve(&root, "Foto/a.jpg", true).is_some());
        assert!(resolve(&root, "Foto/nuovo.jpg", false).is_some());
        assert!(resolve(&root, "Foto/nuovo.jpg", true).is_none());
        assert!(resolve(&root, "Manca/nuovo.jpg", false).is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(t.path(), root.join("fuori")).unwrap();
            assert!(resolve(&root, "fuori", true).is_none());
            // Scrittura su un collegamento a un file fuori dal volume.
            std::fs::write(t.path().join("segreto"), b"s").unwrap();
            std::os::unix::fs::symlink(t.path().join("segreto"), root.join("Foto/link.txt")).unwrap();
            assert!(resolve(&root, "Foto/link.txt", false).is_none());
            std::os::unix::fs::symlink(t.path().join("manca"), root.join("Foto/rotto.txt")).unwrap();
            assert!(resolve(&root, "Foto/rotto.txt", false).is_none());
        }
        let l = list(&root).unwrap();
        assert_eq!(l[0].name, "Foto");
        assert!(l[0].dir);
    }

    #[test]
    fn mock_volume_has_files() {
        let t = tempfile::tempdir().unwrap();
        let v = mock_volume(t.path(), "1-6");
        let names: Vec<String> = list(&v.mount).unwrap().into_iter().map(|e| e.name).collect();
        assert_eq!(names, vec!["Foto", "LEGGIMI.txt"]);
        assert!(v.total > 0);
    }
}
