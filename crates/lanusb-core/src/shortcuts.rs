//! Icone delle **App remote** sulle postazioni.
//!
//! Il principale offre a ogni postazione i programmi configurati (solo
//! quelli a cui la postazione è ammessa); la postazione crea da sola le
//! icone nel menu Start / applicazioni / Launchpad e, se scelto, sul
//! desktop, con l'icona vera del programma. Le icone si tengono aggiornate
//! da sole: programma nuovo → icona nuova; tolto, rinominato o postazione
//! esclusa → icona tolta o rinominata.
//!
//! Regole di sicurezza:
//! * LanUSB tocca **solo i file che ha creato lui**, elencati nel suo
//!   manifesto (`shortcuts.json`), mai le icone dell'utente;
//! * se l'utente cancella o sposta un'icona dal desktop, LanUSB non la
//!   ricrea (quella nel menu sì: il menu è di LanUSB).
//!
//! Qui c'è la parte indipendente dal sistema (che cosa scrivere e dove),
//! con i formati: `.lnk` di Windows (creato con WScript.Shell), `.desktop`
//! di Debian, piccola app `.app` per macOS. Vedi docs/APP-REMOTA.md.

use crate::autoshare::remoteapp::RemoteAppConfig;
use crate::model::Mode;
use crate::settings::DeviceSettings;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

// ------------------------------------------------------------ offerte

/// Un programma offerto dal principale a una postazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAppOffer {
    /// Identificativo stabile sul principale (dispositivo + programma).
    pub id: String,
    /// Nome del collegamento ("Epson Scan").
    pub name: String,
    pub device_key: String,
    /// Nome del dispositivo ("Perfection V700").
    pub device_name: String,
    /// Icona anche sul desktop (nel menu c'è sempre).
    pub desktop: bool,
    /// Il principale ha l'icona del programma (`/api/v1/apps/{id}/icon`).
    pub has_icon: bool,
    /// Cambia quando cambia l'icona o il programma (per riscriverla).
    pub tag: String,
}

/// Identificativo stabile di un programma offerto.
pub fn offer_id(device_key: &str, app_name: &str) -> String {
    format!("{}--{}", slug(device_key), slug(app_name))
}

pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

/// Programmi offerti a `client` (lato principale). I dispositivi
/// disattivati non offrono nulla.
pub fn offers_for<'a>(devices: impl IntoIterator<Item = (&'a str, &'a str, &'a DeviceSettings)>, client: &str) -> Vec<RemoteAppOffer> {
    let mut out = Vec::new();
    for (key, name, settings) in devices {
        if settings.mode == Mode::Disabled || !settings.is_allowed(client) {
            continue;
        }
        let device_name = settings.display_name.clone().unwrap_or_else(|| name.to_string());
        for app in settings.remote_apps.iter().filter(|a| a.allowed(client) && !a.name.trim().is_empty()) {
            out.push(RemoteAppOffer {
                id: offer_id(key, &app.name),
                name: app.name.clone(),
                device_key: key.to_string(),
                device_name: device_name.clone(),
                desktop: app.desktop_shortcut,
                has_icon: !app.exe.is_empty(),
                tag: app_tag(app),
            });
        }
    }
    out
}

pub fn app_tag(app: &RemoteAppConfig) -> String {
    // Basta che cambi quando cambia l'eseguibile (quindi l'icona).
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in app.exe.bytes().chain(app.args.join(" ").bytes()) {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Trova un programma offerto per id (o per parte del nome, dalla riga di
/// comando).
pub fn find_offer<'a>(offers: &'a [RemoteAppOffer], query: &str) -> Option<&'a RemoteAppOffer> {
    let q = query.to_lowercase();
    offers.iter().find(|o| o.id == query).or_else(|| {
        let hits: Vec<_> = offers.iter().filter(|o| format!("{} {}", o.name, o.device_name).to_lowercase().contains(&q)).collect();
        (hits.len() == 1).then(|| hits[0])
    })
}

// ------------------------------------------------------------ icone

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    Linux,
    MacOs,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(windows) {
            Platform::Windows
        } else if cfg!(target_os = "macos") {
            Platform::MacOs
        } else {
            Platform::Linux
        }
    }

    /// Estensione del file icona per questo sistema.
    pub fn icon_ext(&self) -> &'static str {
        match self {
            Platform::Windows => "ico",
            Platform::Linux => "png",
            Platform::MacOs => "icns",
        }
    }
}

/// Cartelle in cui LanUSB mette le icone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// Menu Start (cartella "LanUSB") / applicazioni / ~/Applications/LanUSB.
    pub menu_dir: PathBuf,
    /// Desktop dell'utente, se c'è.
    pub desktop_dir: Option<PathBuf>,
    /// Dove salvare le icone scaricate dal principale.
    pub icon_dir: PathBuf,
    /// Manifesto dei file creati da LanUSB.
    pub manifest: PathBuf,
}

/// Un collegamento da creare sulla postazione.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutSpec {
    /// Unico sulla postazione: principale + programma.
    pub key: String,
    /// "Epson Scan · V700 (PC-Lab)".
    pub title: String,
    /// Indirizzo del principale.
    pub server: String,
    pub app_id: String,
    /// Icona nel menu Start / applicazioni.
    pub menu: bool,
    pub desktop: bool,
    /// File icona già pronto per questo sistema (None = icona di LanUSB).
    pub icon: Option<PathBuf>,
    pub tag: String,
    /// Argomenti di `lanusb` (vuoto = apre il programma remoto `app_id`).
    pub launch: Vec<String>,
}

/// Chiave del manifesto dell'icona di LanUSB stessa (non è di nessun
/// principale: la sincronizzazione dei programmi remoti non la tocca).
pub const APP_KEY: &str = "~lanusb";

impl ShortcutSpec {
    pub fn new(server: &str, server_label: &str, offer: &RemoteAppOffer, icon: Option<PathBuf>) -> Self {
        Self {
            key: format!("{}/{}", slug(server), offer.id),
            title: format!("{} · {} ({})", offer.name, offer.device_name, server_label),
            server: server.to_string(),
            app_id: offer.id.clone(),
            menu: true,
            desktop: offer.desktop,
            icon,
            tag: offer.tag.clone(),
            launch: Vec::new(),
        }
    }

    /// Icona della finestra di LanUSB (menu e/o desktop).
    pub fn lanusb(menu: bool, desktop: bool, icon: Option<PathBuf>) -> Self {
        Self { key: APP_KEY.into(), title: "LanUSB".into(), server: String::new(), app_id: String::new(), menu, desktop, icon, tag: String::new(), launch: vec!["gui".into()] }
    }

    /// Argomenti per aprire il programma con `lanusb`.
    pub fn args(&self) -> Vec<String> {
        if !self.launch.is_empty() {
            return self.launch.clone();
        }
        vec!["open-app".into(), self.app_id.clone(), "--server".into(), self.server.clone()]
    }

    fn fingerprint(&self) -> String {
        let base = format!("{}|{}|{}|{:?}", self.title, self.server, self.tag, self.icon);
        // Icona di LanUSB stessa: "2" = finestra normale (dalla 0.3.12), così
        // i collegamenti creati prima si riscrivono.
        if self.launch.is_empty() {
            base
        } else {
            format!("{base}|{}|2", self.launch.join(" "))
        }
    }
}

/// Contenuto di un collegamento.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutFile {
    /// File di testo (`.desktop` di Debian), eseguibile.
    Desktop(String),
    /// Collegamento di Windows (`.lnk`), creato con WScript.Shell.
    WindowsLnk { target: PathBuf, args: String, icon: Option<PathBuf>, description: String, minimized: bool },
    /// Piccola app macOS: `Info.plist` + script di avvio + icona.
    MacApp { info_plist: String, launcher: String, icon: Option<PathBuf> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub path: PathBuf,
    pub file: ShortcutFile,
}

/// Nome di file valido su tutti i sistemi.
fn file_name(title: &str) -> String {
    title.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect::<String>().trim_end_matches(['.', ' ']).to_string()
}

/// Valore su una sola riga per un file `.desktop`: un a capo (anche `\r`)
/// nel nome offerto dal principale non deve poter aggiungere righe `Exec=`.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// Argomento per la riga `Exec=` dei file `.desktop` (specifica XDG).
fn xdg_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c)) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        // Un a capo spezzerebbe la riga Exec=.
        out.push(if c.is_control() { ' ' } else { c });
    }
    out.push('"');
    // Nei file .desktop la barra rovescia va a sua volta raddoppiata.
    out.replace('\\', "\\\\")
}

/// Argomento per `sh` tra apici singoli.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Argomento per la riga di comando di Windows (regole di CommandLineToArgvW).
fn win_arg(s: &str) -> String {
    if !s.is_empty() && !s.contains([' ', '\t', '"']) {
        return s.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0;
    for c in s.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(backslashes * 2));
    out.push('"');
    out
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// File da scrivere per un collegamento: nel menu e/o sul desktop.
pub fn render(spec: &ShortcutSpec, platform: Platform, launcher: &Path, places: &Places) -> Vec<Planned> {
    let mut dirs = Vec::new();
    if spec.menu {
        dirs.push(places.menu_dir.clone());
    }
    if spec.desktop {
        if let Some(d) = &places.desktop_dir {
            dirs.push(d.clone());
        }
    }
    let description = if spec.launch.is_empty() {
        crate::tr!(format!("{} sul PC {} (aperto con LanUSB)", spec.title, spec.server), format!("{} on PC {} (opened with LanUSB)", spec.title, spec.server))
    } else {
        crate::tr!("Dispositivi USB condivisi in rete", "USB devices shared over the network").to_string()
    };
    let categories = if spec.launch.is_empty() { "Graphics;" } else { "Utility;System;" };
    let (name, file) = match platform {
        Platform::Windows => (
            format!("{}.lnk", file_name(&spec.title)),
            ShortcutFile::WindowsLnk {
                target: launcher.to_path_buf(),
                args: spec.args().iter().map(|a| win_arg(a)).collect::<Vec<_>>().join(" "),
                icon: spec.icon.clone(),
                description,
                // I programmi remoti aprono la loro finestra flottante;
                // LanUSB stessa si apre normale.
                minimized: spec.launch.is_empty(),
            },
        ),
        Platform::Linux => {
            let mut exec = xdg_quote(&launcher.to_string_lossy());
            for a in spec.args() {
                exec.push(' ');
                exec.push_str(&xdg_quote(&a));
            }
            let icon = one_line(&spec.icon.as_ref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "lanusb".into()));
            let text = format!(
                "[Desktop Entry]\nType=Application\nVersion=1.0\nName={}\nComment={}\nExec={exec}\nIcon={icon}\nTerminal=false\nCategories={categories}\nX-LanUSB-Key={}\n",
                one_line(&spec.title),
                one_line(&description),
                one_line(&spec.key)
            );
            (format!("lanusb-{}.desktop", slug(&spec.key)), ShortcutFile::Desktop(text))
        }
        Platform::MacOs => {
            let mut cmd = format!("exec {}", sh_quote(&launcher.to_string_lossy()));
            for a in spec.args() {
                cmd.push(' ');
                cmd.push_str(&sh_quote(&a));
            }
            let plist = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>CFBundleExecutable</key><string>launcher</string>\n\t<key>CFBundleIdentifier</key><string>local.lanusb.app.{}</string>\n\t<key>CFBundleName</key><string>{}</string>\n\t<key>CFBundleDisplayName</key><string>{}</string>\n\t<key>CFBundlePackageType</key><string>APPL</string>\n\t<key>CFBundleIconFile</key><string>icon</string>\n\t<key>LSUIElement</key><true/>\n</dict>\n</plist>\n",
                slug(&spec.key),
                xml_escape(&spec.title),
                xml_escape(&spec.title)
            );
            (
                format!("{}.app", file_name(&spec.title)),
                ShortcutFile::MacApp { info_plist: plist, launcher: format!("#!/bin/sh\n{cmd}\n"), icon: spec.icon.clone() },
            )
        }
    };
    dirs.into_iter().map(|d| Planned { path: d.join(&name), file: file.clone() }).collect()
}

// ------------------------------------------------------------ manifesto

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ManifestEntry {
    pub title: String,
    pub fingerprint: String,
    /// File creati da LanUSB.
    pub files: Vec<PathBuf>,
    /// Icone del desktop che l'utente ha cancellato o spostato: non si ricreano.
    pub dismissed: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Manifest {
    pub entries: BTreeMap<String, ManifestEntry>,
    /// Principali da cui si prendono i programmi.
    pub servers: Vec<String>,
}

impl Manifest {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(io::Error::other)?)?;
        std::fs::rename(tmp, path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Write(Planned),
    Remove(PathBuf),
}

/// Che cosa cambiare per avere esattamente le icone di `specs`.
/// `specs` deve contenere tutti i programmi offerti da tutti i principali
/// sincronizzati: quello che manca viene tolto. Per sincronizzare un solo
/// principale si usa [`plan_for_server`].
pub fn plan(specs: &[ShortcutSpec], old: &Manifest, platform: Platform, launcher: &Path, places: &Places, exists: &dyn Fn(&Path) -> bool) -> (Vec<Step>, Manifest) {
    plan_scoped(specs, old, platform, launcher, places, exists, &|_| true)
}

/// Come [`plan`], ma tocca solo le icone del principale `server` (le altre
/// restano com'erano, ad esempio se un altro principale è spento).
pub fn plan_for_server(server: &str, specs: &[ShortcutSpec], old: &Manifest, platform: Platform, launcher: &Path, places: &Places, exists: &dyn Fn(&Path) -> bool) -> (Vec<Step>, Manifest) {
    let prefix = format!("{}/", slug(server));
    plan_scoped(specs, old, platform, launcher, places, exists, &|k| k.starts_with(&prefix))
}

/// Come [`plan`], ma tocca solo la voce `key` del manifesto (l'icona di
/// LanUSB stessa, [`APP_KEY`]).
pub fn plan_for_key(key: &str, specs: &[ShortcutSpec], old: &Manifest, platform: Platform, launcher: &Path, places: &Places, exists: &dyn Fn(&Path) -> bool) -> (Vec<Step>, Manifest) {
    plan_scoped(specs, old, platform, launcher, places, exists, &|k| k == key)
}

fn plan_scoped(
    specs: &[ShortcutSpec],
    old: &Manifest,
    platform: Platform,
    launcher: &Path,
    places: &Places,
    exists: &dyn Fn(&Path) -> bool,
    in_scope: &dyn Fn(&str) -> bool,
) -> (Vec<Step>, Manifest) {
    let mut steps = Vec::new();
    let mut new = Manifest { servers: old.servers.clone(), ..Default::default() };
    let on_desktop = |p: &Path| places.desktop_dir.as_deref().is_some_and(|d| p.starts_with(d));

    for spec in specs {
        let planned = render(spec, platform, launcher, places);
        let prev = old.entries.get(&spec.key);
        let fp = spec.fingerprint();
        let changed = prev.is_none_or(|p| p.fingerprint != fp);
        let mut dismissed: Vec<PathBuf> = prev.map(|p| p.dismissed.clone()).unwrap_or_default();
        if let Some(p) = prev {
            // Icona del desktop sparita: l'ha cancellata o spostata l'utente.
            for f in &p.files {
                if on_desktop(f) && !exists(f) && !dismissed.contains(f) && planned.iter().any(|x| &x.path == f) {
                    dismissed.push(f.clone());
                }
            }
        }
        let mut files = Vec::new();
        for item in planned {
            if dismissed.contains(&item.path) {
                continue;
            }
            files.push(item.path.clone());
            if changed || !exists(&item.path) {
                steps.push(Step::Write(item));
            }
        }
        if let Some(p) = prev {
            for f in &p.files {
                if !files.contains(f) && !dismissed.contains(f) && exists(f) {
                    steps.push(Step::Remove(f.clone()));
                }
            }
        }
        dismissed.retain(|d| render(spec, platform, launcher, places).iter().any(|x| &x.path == d));
        new.entries.insert(spec.key.clone(), ManifestEntry { title: spec.title.clone(), fingerprint: fp, files, dismissed });
    }

    for (key, entry) in &old.entries {
        if new.entries.contains_key(key) {
            continue;
        }
        if !in_scope(key) {
            new.entries.insert(key.clone(), entry.clone());
            continue;
        }
        for f in &entry.files {
            if exists(f) {
                steps.push(Step::Remove(f.clone()));
            }
        }
    }
    (steps, new)
}

// ------------------------------------------------------------ esecuzione

/// Stringa PowerShell tra apici singoli.
fn ps_quote(s: &str) -> String {
    crate::text::ps_quote(s)
}

/// Script PowerShell che crea i collegamenti `.lnk` (un solo avvio di
/// PowerShell per tutti).
pub fn windows_lnk_script(items: &[&Planned]) -> String {
    let mut s = String::from("$ErrorActionPreference = 'Stop'\n$sh = New-Object -ComObject WScript.Shell\n");
    for p in items {
        let ShortcutFile::WindowsLnk { target, args, icon, description, minimized } = &p.file else { continue };
        if let Some(dir) = p.path.parent() {
            s.push_str(&format!("New-Item -ItemType Directory -Force -Path {} | Out-Null\n", ps_quote(&dir.to_string_lossy())));
        }
        s.push_str(&format!("$l = $sh.CreateShortcut({})\n", ps_quote(&p.path.to_string_lossy())));
        s.push_str(&format!("$l.TargetPath = {}\n", ps_quote(&target.to_string_lossy())));
        s.push_str(&format!("$l.Arguments = {}\n", ps_quote(args)));
        if let Some(dir) = target.parent() {
            s.push_str(&format!("$l.WorkingDirectory = {}\n", ps_quote(&dir.to_string_lossy())));
        }
        let icon = icon.as_ref().unwrap_or(target);
        s.push_str(&format!("$l.IconLocation = {}\n", ps_quote(&format!("{},0", icon.to_string_lossy()))));
        s.push_str(&format!("$l.Description = {}\n", ps_quote(description)));
        s.push_str(if *minimized { "$l.WindowStyle = 7\n$l.Save()\n" } else { "$l.WindowStyle = 1\n$l.Save()\n" });
    }
    s
}

/// Applica i passi. Restituisce gli errori (un'icona che non si riesce a
/// scrivere non blocca le altre).
pub fn apply(steps: &[Step]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut lnk = Vec::new();
    for step in steps {
        match step {
            Step::Remove(p) => {
                let r = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) };
                if let Err(e) = r {
                    if e.kind() != io::ErrorKind::NotFound {
                        errors.push(format!("{}: {e}", p.display()));
                    }
                }
            }
            Step::Write(item) => match &item.file {
                ShortcutFile::WindowsLnk { .. } => lnk.push(item),
                ShortcutFile::Desktop(text) => {
                    if let Err(e) = write_desktop(&item.path, text) {
                        errors.push(format!("{}: {e}", item.path.display()));
                    }
                }
                ShortcutFile::MacApp { info_plist, launcher, icon } => {
                    if let Err(e) = write_mac_app(&item.path, info_plist, launcher, icon.as_deref()) {
                        errors.push(format!("{}: {e}", item.path.display()));
                    }
                }
            },
        }
    }
    if !lnk.is_empty() {
        let script = windows_lnk_script(&lnk);
        if let Err(e) = crate::backend::run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &script]) {
            errors.push(crate::tr!(format!("collegamenti di Windows: {e}"), format!("Windows shortcuts: {e}")));
        }
    }
    errors
}

fn write_desktop(path: &Path, text: &str) -> io::Result<()> {
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, text)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
        // GNOME chiede "Consenti avvio" per i lanciatori sul desktop: li
        // segniamo come fidati (se `gio` non c'è, pazienza).
        let _ = std::process::Command::new("gio").args(["set", &path.to_string_lossy(), "metadata::trusted", "true"]).output();
    }
    Ok(())
}

fn write_mac_app(path: &Path, plist: &str, launcher: &str, icon: Option<&Path>) -> io::Result<()> {
    let contents = path.join("Contents");
    std::fs::create_dir_all(contents.join("MacOS"))?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    std::fs::write(contents.join("Info.plist"), plist)?;
    let exe = contents.join("MacOS").join("launcher");
    std::fs::write(&exe, launcher)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755))?;
    }
    if let Some(i) = icon {
        std::fs::copy(i, contents.join("Resources").join("icon.icns"))?;
    }
    Ok(())
}

// ------------------------------------------------------------ formati icona

/// Dimensioni di un'immagine PNG (dall'intestazione).
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((w, h))
}

/// File `.ico` con dentro il PNG (supportato da Windows Vista in poi).
pub fn png_to_ico(png: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = png_size(png)?;
    let dim = |v: u32| if v >= 256 { 0u8 } else { v as u8 };
    let mut out = Vec::with_capacity(22 + png.len());
    out.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    out.extend_from_slice(&[dim(w), dim(h), 0, 0]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(png.len() as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    out.extend_from_slice(png);
    Some(out)
}

/// File `.icns` con dentro il PNG (macOS 10.7 in poi). Servono icone
/// quadrate di una delle misure standard.
pub fn png_to_icns(png: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = png_size(png)?;
    if w != h {
        return None;
    }
    let kind: &[u8; 4] = match w {
        16 => b"icp4",
        32 => b"icp5",
        64 => b"icp6",
        128 => b"ic07",
        256 => b"ic08",
        512 => b"ic09",
        1024 => b"ic10",
        _ => return None,
    };
    let total = 8 + 8 + png.len() as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(&(8 + png.len() as u32).to_be_bytes());
    out.extend_from_slice(png);
    Some(out)
}

/// Icona pronta per il sistema, a partire dal PNG del principale.
pub fn icon_for_platform(png: &[u8], platform: Platform) -> Option<Vec<u8>> {
    match platform {
        Platform::Windows => png_to_ico(png),
        Platform::Linux => png_size(png).map(|_| png.to_vec()),
        Platform::MacOs => png_to_icns(png),
    }
}

/// Il desktop dell'utente, dove l'ha messo Windows.
#[cfg(windows)]
fn windows_desktop() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath};
    let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: `p` è una stringa terminata da zero, allocata da Windows solo
    // se la chiamata riesce; si libera sempre, come chiede la funzione.
    unsafe {
        let ok = SHGetKnownFolderPath(&FOLDERID_Desktop, 0, std::ptr::null_mut(), &mut p) == 0;
        let out = (ok && !p.is_null()).then(|| {
            let n = (0..).take_while(|&i| *p.add(i) != 0).count();
            PathBuf::from(std::ffi::OsString::from_wide(std::slice::from_raw_parts(p, n)))
        });
        CoTaskMemFree(p as _);
        out.filter(|d| !d.as_os_str().is_empty())
    }
}

/// Cartelle predefinite dell'utente corrente.
pub fn default_places(platform: Platform) -> Option<Places> {
    // Vuote o relative (XDG: da ignorare) valgono come assenti.
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from).filter(|p| p.is_absolute());
    match platform {
        Platform::Windows => {
            let appdata = env("APPDATA")?;
            let local = env("LOCALAPPDATA").unwrap_or_else(|| appdata.clone());
            // Il desktop può essere spostato (OneDrive): lo chiediamo a Windows.
            // Direttamente: con PowerShell, all'accesso, ci volevano anche
            // dieci secondi.
            #[cfg(windows)]
            let desktop = windows_desktop();
            #[cfg(not(windows))]
            let desktop: Option<PathBuf> = None;
            let desktop = desktop
                .or_else(|| env("USERPROFILE").map(|u| u.join("Desktop")));
            Some(Places {
                menu_dir: appdata.join(r"Microsoft\Windows\Start Menu\Programs\LanUSB"),
                desktop_dir: desktop,
                icon_dir: local.join(r"LanUSB\icons"),
                manifest: local.join(r"LanUSB\shortcuts.json"),
            })
        }
        Platform::Linux => {
            let home = env("HOME")?;
            let data = env("XDG_DATA_HOME").unwrap_or_else(|| home.join(".local/share"));
            // Desktop localizzato ("Scrivania"): lo chiediamo a xdg-user-dir.
            let desktop = std::process::Command::new("xdg-user-dir")
                .arg("DESKTOP")
                .output()
                .ok()
                .map(|o| PathBuf::from(crate::text::decode(&o.stdout).trim()))
                .filter(|p| !p.as_os_str().is_empty() && *p != home)
                .or_else(|| Some(home.join("Desktop")))
                .filter(|p| p.is_dir());
            Some(Places {
                menu_dir: data.join("applications"),
                desktop_dir: desktop,
                icon_dir: data.join("lanusb/icons"),
                manifest: data.join("lanusb/shortcuts.json"),
            })
        }
        Platform::MacOs => {
            let home = env("HOME")?;
            let support = home.join("Library/Application Support/LanUSB");
            Some(Places {
                menu_dir: home.join("Applications/LanUSB"),
                desktop_dir: Some(home.join("Desktop")),
                icon_dir: support.join("icons"),
                manifest: support.join("shortcuts.json"),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    fn places() -> Places {
        Places {
            menu_dir: PathBuf::from("/home/lab/.local/share/applications"),
            desktop_dir: Some(PathBuf::from("/home/lab/Scrivania")),
            icon_dir: PathBuf::from("/home/lab/.local/share/lanusb/icons"),
            manifest: PathBuf::from("/home/lab/.local/share/lanusb/shortcuts.json"),
        }
    }

    fn offer(name: &str, desktop: bool) -> RemoteAppOffer {
        RemoteAppOffer {
            id: offer_id("04b8:012c:SN1", name),
            name: name.into(),
            device_key: "04b8:012c:SN1".into(),
            device_name: "V700".into(),
            desktop,
            has_icon: true,
            tag: "t1".into(),
        }
    }

    #[test]
    fn offers_follow_settings() {
        let mut s = DeviceSettings { mode: Mode::AutoShare, ..Default::default() };
        s.remote_apps = vec![
            RemoteAppConfig { name: "Epson Scan".into(), exe: r"C:\Epson\escndv.exe".into(), ..Default::default() },
            RemoteAppConfig { name: "SilverFast".into(), exe: "sf9.exe".into(), allowed_clients: vec!["Banco-2".into()], desktop_shortcut: false, ..Default::default() },
        ];
        let o = offers_for([("04b8:012c:SN1", "Perfection V700", &s)], "Banco-1");
        assert_eq!(o.len(), 1);
        assert_eq!(o[0].id, "04b8-012c-sn1--epson-scan");
        assert_eq!(o[0].device_name, "Perfection V700");
        let o2 = offers_for([("04b8:012c:SN1", "Perfection V700", &s)], "banco-2");
        assert_eq!(o2.len(), 2);
        assert!(!o2[1].desktop);
        assert_eq!(find_offer(&o2, "silver").unwrap().name, "SilverFast");
        assert!(find_offer(&o2, "V700").is_none(), "ambiguo");
        s.mode = Mode::Disabled;
        assert!(offers_for([("k", "n", &s)], "Banco-1").is_empty());
        s.mode = Mode::Physical;
        s.allowed_clients = vec!["Banco-3".into()];
        assert!(offers_for([("k", "n", &s)], "Banco-1").is_empty());
    }

    #[test]
    fn file_formats() {
        let spec = ShortcutSpec::new("pc-lab", "PC-Lab", &offer("Epson Scan", true), Some(PathBuf::from(r"C:\Users\Lab\AppData\Local\LanUSB\icons\x.ico")));
        assert_eq!(spec.title, "Epson Scan · V700 (PC-Lab)");
        let win = render(&spec, Platform::Windows, Path::new(r"C:\Program Files\LanUSB\lanusb.exe"), &Places {
            menu_dir: PathBuf::from(r"C:\Users\Lab\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\LanUSB"),
            desktop_dir: Some(PathBuf::from(r"C:\Users\Lab\Desktop")),
            ..places()
        });
        assert_eq!(win.len(), 2);
        let script = windows_lnk_script(&win.iter().collect::<Vec<_>>());
        assert!(script.contains("Epson Scan · V700 (PC-Lab).lnk'"));
        assert!(script.contains("$l.Arguments = 'open-app 04b8-012c-sn1--epson-scan --server pc-lab'"));
        assert!(script.contains(r"$l.TargetPath = 'C:\Program Files\LanUSB\lanusb.exe'"));
        assert!(script.contains(r"x.ico,0'"));

        let lin = render(&spec, Platform::Linux, Path::new("/usr/bin/lanusb"), &places());
        let ShortcutFile::Desktop(text) = &lin[0].file else { panic!() };
        assert!(text.contains("Exec=/usr/bin/lanusb open-app 04b8-012c-sn1--epson-scan --server pc-lab\n"));
        assert!(text.contains("Name=Epson Scan · V700 (PC-Lab)\n"));
        assert_eq!(lin[1].path, PathBuf::from("/home/lab/Scrivania/lanusb-pc-lab-04b8-012c-sn1-epson-scan.desktop"));
        // Un nome con a capo non aggiunge righe al file.
        let mut evil = spec.clone();
        evil.title = "Scan\rExec=sh -c boom\nX".into();
        evil.key = "k\nExec=sh".into();
        let ShortcutFile::Desktop(text) = &render(&evil, Platform::Linux, Path::new("/usr/bin/lanusb"), &places())[0].file else { panic!() };
        assert_eq!(text.lines().filter(|l| l.starts_with("Exec=")).count(), 1, "{text}");
        assert!(!text.contains('\r'));

        let mac = render(&spec, Platform::MacOs, Path::new("/Applications/LanUSB.app/Contents/MacOS/lanusb"), &places());
        let ShortcutFile::MacApp { info_plist, launcher, .. } = &mac[0].file else { panic!() };
        assert!(mac[0].path.ends_with("Epson Scan · V700 (PC-Lab).app"));
        assert!(launcher.contains("exec '/Applications/LanUSB.app/Contents/MacOS/lanusb' 'open-app' '04b8-012c-sn1--epson-scan'"));
        assert!(info_plist.contains("<string>Epson Scan · V700 (PC-Lab)</string>"));

        // Quoting.
        assert_eq!(xdg_quote("/opt/Lan USB/lanusb"), "\"/opt/Lan USB/lanusb\"");
        assert_eq!(win_arg(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(sh_quote("it's"), r"'it'\''s'");
        assert_eq!(file_name("A/B: c?"), "A_B_ c_");
    }

    /// File system finto per provare la sincronizzazione.
    struct Fs(RefCell<BTreeSet<PathBuf>>);
    impl Fs {
        fn apply(&self, steps: &[Step]) {
            let mut f = self.0.borrow_mut();
            for s in steps {
                match s {
                    Step::Write(p) => {
                        f.insert(p.path.clone());
                    }
                    Step::Remove(p) => {
                        f.remove(p);
                    }
                }
            }
        }
        fn has(&self, p: &Path) -> bool {
            self.0.borrow().contains(p)
        }
    }

    #[test]
    fn sync_keeps_icons_in_step() {
        let fs = Fs(RefCell::new(BTreeSet::new()));
        let exists = |p: &Path| fs.has(p);
        let pl = places();
        let lan = Path::new("/usr/bin/lanusb");
        let spec = |o: &RemoteAppOffer| ShortcutSpec::new("pc-lab", "PC-Lab", o, None);
        let scan = spec(&offer("Epson Scan", true));
        let sf = spec(&offer("SilverFast", false));

        // Prima volta: Epson Scan nel menu e sul desktop, SilverFast solo nel menu.
        let (steps, m) = plan(&[scan.clone(), sf.clone()], &Manifest::default(), Platform::Linux, lan, &pl, &exists);
        assert_eq!(steps.len(), 3);
        fs.apply(&steps);
        // Di nuovo: niente da fare.
        let (steps, m) = plan(&[scan.clone(), sf.clone()], &m, Platform::Linux, lan, &pl, &exists);
        assert!(steps.is_empty());

        // L'utente cancella l'icona dal desktop: non si ricrea.
        let desk = pl.desktop_dir.as_ref().unwrap().join("lanusb-pc-lab-04b8-012c-sn1-epson-scan.desktop");
        assert!(fs.has(&desk));
        fs.0.borrow_mut().remove(&desk);
        let (steps, m) = plan(&[scan.clone(), sf.clone()], &m, Platform::Linux, lan, &pl, &exists);
        assert!(steps.is_empty(), "{steps:?}");
        assert_eq!(m.entries[&scan.key].dismissed, vec![desk.clone()]);
        // Ma se cancella quella del menu, si ricrea.
        let menu = pl.menu_dir.join("lanusb-pc-lab-04b8-012c-sn1-silverfast.desktop");
        fs.0.borrow_mut().remove(&menu);
        let (steps, m) = plan(&[scan.clone(), sf.clone()], &m, Platform::Linux, lan, &pl, &exists);
        assert_eq!(steps.len(), 1);
        fs.apply(&steps);

        // Programma rinominato sul principale (es. nuovo dispositivo): nuova icona, vecchia tolta.
        let mut renamed = sf.clone();
        renamed.title = "SilverFast · V750 (PC-Lab)".into();
        let (steps, m) = plan(&[scan.clone(), renamed], &m, Platform::Linux, lan, &pl, &exists);
        assert_eq!(steps.len(), 1, "stesso file .desktop, contenuto riscritto");
        fs.apply(&steps);

        // Programma tolto sul principale: icona tolta. Un file dell'utente
        // nella stessa cartella non viene toccato.
        let user_file = pl.menu_dir.join("gimp.desktop");
        fs.0.borrow_mut().insert(user_file.clone());
        let (steps, m) = plan(std::slice::from_ref(&scan), &m, Platform::Linux, lan, &pl, &exists);
        assert_eq!(steps, vec![Step::Remove(menu.clone())]);
        fs.apply(&steps);
        assert!(fs.has(&user_file));

        // Un altro principale spento: le sue icone restano.
        let other = ShortcutSpec::new("pc-stampa", "PC-Stampa", &offer("Hot Folder", true), None);
        let (steps, m) = plan(&[scan.clone(), other.clone()], &m, Platform::Linux, lan, &pl, &exists);
        fs.apply(&steps);
        let (steps, m2) = plan_for_server("pc-lab", std::slice::from_ref(&scan), &m, Platform::Linux, lan, &pl, &exists);
        assert!(steps.is_empty());
        assert!(m2.entries.contains_key(&other.key));
    }

    #[test]
    fn icon_containers() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&256u32.to_be_bytes());
        png.extend_from_slice(&256u32.to_be_bytes());
        png.extend_from_slice(&[8, 6, 0, 0, 0]);
        assert_eq!(png_size(&png), Some((256, 256)));
        let ico = png_to_ico(&png).unwrap();
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 1, 0]);
        assert_eq!(ico[6], 0, "256 si scrive 0");
        assert_eq!(&ico[22..], &png[..]);
        let icns = png_to_icns(&png).unwrap();
        assert_eq!(&icns[..4], b"icns");
        assert_eq!(&icns[8..12], b"ic08");
        assert_eq!(u32::from_be_bytes(icns[4..8].try_into().unwrap()) as usize, icns.len());
        assert!(png_size(b"GIF89a").is_none());
        // La vera icona di LanUSB.
        let real = include_bytes!("../../../assets/icon/png/lanusb-256.png");
        assert_eq!(png_size(real), Some((256, 256)));
    }
}
