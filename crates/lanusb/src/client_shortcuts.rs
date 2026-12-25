//! Scorciatoie di questo client, scelte nelle Impostazioni (dalla 0.3.11
//! nessuna è attiva di default):
//!
//! * combinazione di tasti per «Scollega tutto» (Windows);
//! * icona di LanUSB nel menu Start / applicazioni e sul desktop;
//! * «Stampa con LanUSB» nel menu del tasto destro sulle immagini;
//! * icone dei programmi remoti nel menu e sul desktop.
//!
//! Le scelte sono dell'utente (file nella sua cartella di LanUSB): l'agente
//! le applica all'accesso e quando cambiano, la finestra subito dopo il
//! salvataggio. LanUSB toglie solo i file e le voci che ha creato lui.

use lanusb_core::shortcuts::{self, Manifest, Places, Platform, ShortcutSpec};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutPrefs {
    /// Combinazione per «Scollega tutto» («Ctrl+Alt+Shift+U»); vuota = nessuna.
    pub disconnect_all: String,
    /// LanUSB nel menu Start / applicazioni.
    pub app_menu: bool,
    /// LanUSB sul desktop.
    pub app_desktop: bool,
    /// «Stampa con LanUSB» nel menu del tasto destro delle immagini.
    pub print_menu: bool,
    /// «Invia a → Un altro PC (LanUSB)» nel menu dei file (dalla 0.4.4).
    pub send_menu: bool,
    /// Programmi remoti nel menu Start / applicazioni.
    pub remote_apps_menu: bool,
    /// Programmi remoti anche sul desktop (quelli che il server propone sul desktop).
    pub remote_apps_desktop: bool,
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("shortcuts-prefs.json")
}

pub fn load() -> ShortcutPrefs {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save(p: &ShortcutPrefs) -> std::io::Result<()> {
    let f = file();
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = f.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(p).map_err(std::io::Error::other)?)?;
    std::fs::rename(tmp, f)
}

// ------------------------------------------------------------ tasti

/// Una combinazione di tasti globale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// Tasto: 'A'…'Z', '0'…'9' oppure F1…F24 (`Key::F(n)`).
    pub key: Key,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    F(u8),
}

impl Hotkey {
    /// «ctrl+alt+maiusc+u», «Ctrl + Shift + F9»… Serve almeno Ctrl, Alt o
    /// Win (con solo Maiusc si ruberebbero le lettere mentre si scrive).
    pub fn parse(s: &str) -> Option<Self> {
        let mut h = Hotkey { ctrl: false, alt: false, shift: false, win: false, key: Key::Char(' ') };
        let mut key = None;
        for t in s.split('+').map(|t| t.trim().to_lowercase()) {
            match t.as_str() {
                "ctrl" | "control" | "ctl" | "strg" => h.ctrl = true,
                "alt" => h.alt = true,
                "shift" | "maiusc" | "maiuscolo" | "maiuscole" => h.shift = true,
                "win" | "windows" | "super" | "meta" | "cmd" => h.win = true,
                k if key.is_none() => {
                    let up = k.to_uppercase();
                    let mut cs = up.chars();
                    key = match (cs.next(), cs.next()) {
                        (Some(c), None) if c.is_ascii_alphanumeric() => Some(Key::Char(c)),
                        (Some('F'), Some(_)) => up[1..].parse::<u8>().ok().filter(|n| (1..=24).contains(n)).map(Key::F),
                        _ => return None,
                    };
                    key?;
                }
                _ => return None,
            }
        }
        h.key = key?;
        (h.ctrl || h.alt || h.win).then_some(h)
    }

    /// Forma da salvare («Ctrl+Alt+Shift+U»).
    pub fn canonical(&self) -> String {
        self.label(false)
    }

    /// Forma da mostrare, in italiano con «Maiusc».
    pub fn label(&self, italian: bool) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push(if italian { "Maiusc" } else { "Shift" }.into());
        }
        if self.win {
            parts.push("Win".into());
        }
        parts.push(match self.key {
            Key::Char(c) => c.to_string(),
            Key::F(n) => format!("F{n}"),
        });
        parts.join("+")
    }

    /// Modificatori e tasto virtuale per `RegisterHotKey` di Windows.
    pub fn windows_codes(&self) -> (u32, u32) {
        let m = u32::from(self.alt) | (u32::from(self.ctrl) << 1) | (u32::from(self.shift) << 2) | (u32::from(self.win) << 3);
        let vk = match self.key {
            Key::Char(c) => c as u32,
            Key::F(n) => 0x70 + u32::from(n) - 1,
        };
        (m, vk)
    }
}

/// La combinazione scelta (None = nessuna o non valida).
pub fn disconnect_all_hotkey(p: &ShortcutPrefs) -> Option<Hotkey> {
    Hotkey::parse(&p.disconnect_all)
}

/// Controlla e normalizza le scelte arrivate dalla finestra.
pub fn normalize(mut p: ShortcutPrefs) -> Result<ShortcutPrefs, String> {
    let t = p.disconnect_all.trim();
    p.disconnect_all = if t.is_empty() {
        String::new()
    } else {
        match Hotkey::parse(t) {
            Some(h) => h.canonical(),
            None => {
                return Err(lanusb_core::tr!(
                    format!("combinazione non valida: «{t}» (serve Ctrl, Alt o Win più una lettera, una cifra o F1…F24)"),
                    format!("invalid key combination: “{t}” (Ctrl, Alt or Win plus a letter, a digit or F1…F24)")
                ))
            }
        }
    };
    Ok(p)
}

// ------------------------------------------------------------ applicazione

/// Icona di LanUSB nel menu e sul desktop (macOS: LanUSB è già nelle
/// Applicazioni, non si crea niente). `explicit`: scelta appena fatta
/// (Impostazioni o `lanusb shortcuts`), che ricrea anche l'icona del desktop
/// cancellata a mano; all'accesso (agente) un'icona del desktop cancellata
/// a mano vale come «non la voglio» e la casella si toglie.
pub fn apply_app_icon(p: &ShortcutPrefs, places: &Places, platform: Platform, launcher: &Path, explicit: bool) -> Vec<String> {
    let (menu, desktop) = if platform == Platform::MacOs { (false, false) } else { (p.app_menu, p.app_desktop) };
    let mut manifest = Manifest::load(&places.manifest);
    if explicit {
        // Scelta appena fatta: un'icona che manca va rifatta, non vale come
        // «cancellata dall'utente».
        if let Some(e) = manifest.entries.get_mut(shortcuts::APP_KEY) {
            e.dismissed.clear();
            e.files.retain(|f| f.exists());
        }
    }
    let icon = app_icon(launcher, places, platform);
    let specs: Vec<ShortcutSpec> = if menu || desktop { vec![ShortcutSpec::lanusb(menu, desktop, icon)] } else { Vec::new() };
    let exists = |p: &Path| p.exists();
    let (steps, m) = shortcuts::plan_for_key(shortcuts::APP_KEY, &specs, &manifest, platform, launcher, places, &exists);
    let mut errors = if steps.is_empty() { Vec::new() } else { shortcuts::apply(&steps) };
    // Le altre voci del manifesto (programmi remoti) restano com'erano.
    let before = manifest.clone();
    manifest.entries = m.entries;
    if let Some(e) = manifest.entries.get_mut(shortcuts::APP_KEY) {
        // Solo i file scritti davvero: uno non riuscito si riprova la volta
        // dopo invece di sembrare cancellato dall'utente.
        e.files.retain(|f| f.exists());
        if !explicit && desktop && !e.dismissed.is_empty() {
            let mut q = p.clone();
            q.app_desktop = false;
            if let Err(err) = save(&q) {
                errors.push(format!("{}: {err}", file().display()));
            }
        }
    }
    if manifest != before {
        if let Err(e) = manifest.save(&places.manifest) {
            errors.push(format!("{}: {e}", places.manifest.display()));
        }
    }
    errors
}

fn app_icon(launcher: &Path, places: &Places, platform: Platform) -> Option<PathBuf> {
    match platform {
        Platform::Windows => Some(launcher.with_file_name("lanusb.ico")).filter(|p| p.is_file()),
        Platform::Linux => {
            let p = places.icon_dir.join("lanusb.png");
            if !p.exists() {
                std::fs::create_dir_all(&places.icon_dir).ok()?;
                std::fs::write(&p, crate::shortcuts_sync::LANUSB_ICON_PNG).ok()?;
            }
            Some(p)
        }
        Platform::MacOs => None,
    }
}

/// Estensioni delle immagini che le stampanti AutoShare stampano da sé.
#[cfg(windows)]
const PRINT_EXTS: [&str; 7] = [".jpg", ".jpeg", ".png", ".tif", ".tiff", ".bmp", ".gif"];

/// Voce «Stampa con LanUSB» del tasto destro, per questo utente.
pub fn apply_print_menu(on: bool, launcher: &Path) -> Vec<String> {
    let mut errors = Vec::new();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let reg = |args: &[&str]| std::process::Command::new("reg.exe").args(args).creation_flags(0x0800_0000).output();
        let label = lanusb_core::tr!("Stampa con LanUSB", "Print with LanUSB");
        let ico = launcher.with_file_name("lanusb.ico");
        let cmd = format!("\"{}\" gui --print \"%1\"", launcher.display());
        // Menu di Windows 11 (pacchetto con l'estensione della shell). Se è
        // attivo, la voce del registro non serve: Windows 11 mette anche il
        // pacchetto in «Mostra altre opzioni», e la voce comparirebbe due volte.
        let sys = lanusb_core::system_changes::RealSys;
        let mut packaged = false;
        let r = if on {
            match launcher.parent() {
                Some(dir) if lanusb_core::system_changes::shell_menu_available(&sys, dir) => {
                    let r = lanusb_core::system_changes::register_shell_menu_for_user(&sys, dir);
                    packaged = r.is_ok();
                    r.map(drop)
                }
                _ => Ok(()),
            }
        } else {
            lanusb_core::system_changes::unregister_shell_menu_for_user(&sys)
        };
        if let Err(e) = r {
            errors.push(lanusb_core::tr!(format!("menu di Windows 11: {e}"), format!("Windows 11 menu: {e}")));
        }
        for ext in PRINT_EXTS {
            let key = format!(r"HKCU\Software\Classes\SystemFileAssociations\{ext}\shell\LanUSB.Print");
            let r = if on && !packaged {
                reg(&["add", &key, "/v", "MUIVerb", "/d", label, "/f"])
                    .and_then(|_| reg(&["add", &key, "/v", "Icon", "/d", &ico.to_string_lossy(), "/f"]))
                    .and_then(|_| reg(&["add", &format!(r"{key}\command"), "/ve", "/d", &cmd, "/f"]))
            } else {
                // Se la voce non c'è, «reg delete» fallisce: va bene così.
                reg(&["delete", &key, "/f"])
            };
            if let Err(e) = r {
                errors.push(format!("{key}: {e}"));
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        errors.extend(write_desktop_entry("lanusb-print.desktop", on.then(|| print_desktop_entry(launcher))));
    }
    #[cfg(target_os = "macos")]
    let _ = (on, launcher);
    errors
}

/// «Un altro PC (LanUSB)» nel menu «Invia a» di Windows, o «Invia con
/// LanUSB» nei file manager di Linux («Apri con»): un avvio solo per tutti i
/// file scelti.
pub fn apply_send_menu(on: bool, launcher: &Path) -> Vec<String> {
    #[cfg(windows)]
    {
        use lanusb_core::shortcuts::{Planned, ShortcutFile, Step};
        let Some(dir) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\SendTo")) else { return Vec::new() };
        // Il nome cambia con la lingua: si tolgono tutti e due.
        let names = ["Un altro PC (LanUSB).lnk", "Another PC (LanUSB).lnk"];
        let mine = dir.join(lanusb_core::tr!(names[0], names[1]));
        if on && mine.exists() {
            return Vec::new();
        }
        let mut steps: Vec<Step> = names.iter().map(|n| dir.join(n)).filter(|p| p.exists()).map(Step::Remove).collect();
        if on {
            let icon = Some(launcher.with_file_name("lanusb.ico")).filter(|p| p.is_file());
            let file = ShortcutFile::WindowsLnk { target: launcher.to_path_buf(), args: "gui --send".into(), icon, description: "LanUSB".into(), minimized: false };
            steps.push(Step::Write(Planned { path: mine, file }));
        }
        if steps.is_empty() {
            return Vec::new();
        }
        shortcuts::apply(&steps)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        write_desktop_entry("lanusb-send.desktop", on.then(|| send_desktop_entry(launcher)))
    }
    #[cfg(target_os = "macos")]
    {
        let _ = (on, launcher);
        Vec::new()
    }
}

/// Scrive (o toglie) un lanciatore nella cartella dell'utente.
#[cfg(all(unix, not(target_os = "macos")))]
fn write_desktop_entry(name: &str, text: Option<String>) -> Vec<String> {
    let Some(dir) = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share"))) else {
        return Vec::new();
    };
    let apps = dir.join("applications");
    let path = apps.join(name);
    let r = match text {
        Some(t) if std::fs::read_to_string(&path).ok().as_deref() != Some(t.as_str()) => std::fs::create_dir_all(&apps).and_then(|_| std::fs::write(&path, t)),
        None if path.exists() => std::fs::remove_file(&path),
        _ => return Vec::new(),
    };
    let _ = std::process::Command::new("update-desktop-database").arg(&apps).output();
    r.err().map(|e| format!("{}: {e}", path.display())).into_iter().collect()
}

/// Programma per la riga `Exec=`.
fn desktop_exe(launcher: &Path) -> String {
    let exe = launcher.to_string_lossy();
    if exe.contains([' ', '"', '\\', '$', '`']) {
        format!("\"{}\"", exe.replace('\\', "\\\\\\\\").replace('"', "\\\\\""))
    } else {
        exe.into_owned()
    }
}

pub fn send_desktop_entry(launcher: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Send with LanUSB\nName[it]=Invia con LanUSB\nComment=Send files to another PC through the LanUSB server\nComment[it]=Manda i file a un altro PC passando dal server LanUSB\nExec={} gui --send %F\nIcon=lanusb\nTerminal=false\nNoDisplay=true\nMimeType=application/octet-stream;application/pdf;application/zip;image/jpeg;image/png;image/tiff;text/plain;video/mp4;audio/mpeg;\nStartupNotify=false\n",
        desktop_exe(launcher)
    )
}

/// Lanciatore «Stampa con LanUSB» per i file manager di Linux («Apri con»).
pub fn print_desktop_entry(launcher: &Path) -> String {
    let exe = desktop_exe(launcher);
    format!(
        "[Desktop Entry]\nType=Application\nName=Print with LanUSB\nName[it]=Stampa con LanUSB\nComment=Print on an AutoShare printer of the LanUSB server\nComment[it]=Stampa su una stampante AutoShare del server LanUSB\nExec={exe} gui --print %F\nIcon=lanusb\nTerminal=false\nNoDisplay=true\nMimeType=image/jpeg;image/png;image/tiff;image/bmp;image/gif;\nStartupNotify=false\n"
    )
}

/// Applica icona di LanUSB e voce di stampa (le icone dei programmi remoti
/// le applica [`crate::shortcuts_sync::sync`], che legge le stesse scelte).
pub fn apply_local(p: &ShortcutPrefs, launcher: &Path, explicit: bool) -> Vec<String> {
    let platform = Platform::current();
    let mut errors = Vec::new();
    if let Some(places) = shortcuts::default_places(platform) {
        errors.extend(apply_app_icon(p, &places, platform, launcher, explicit));
    }
    errors.extend(apply_print_menu(p.print_menu, launcher));
    errors.extend(apply_send_menu(p.send_menu, launcher));
    errors
}

/// Programma da avviare dalle icone (`lanusbw.exe` su Windows: niente finestra nera).
pub fn launcher() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("lanusb"));
    let l = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
    if l.exists() {
        l
    } else {
        exe
    }
}

/// Un'icona del programma remoto, secondo le scelte: None = nessuna.
pub fn remote_app_spec(mut spec: ShortcutSpec, p: &ShortcutPrefs) -> Option<ShortcutSpec> {
    spec.menu = p.remote_apps_menu;
    spec.desktop = spec.desktop && p.remote_apps_desktop;
    (spec.menu || spec.desktop).then_some(spec)
}

/// Icone dei programmi remoti di tutti i principali abbinati, secondo le
/// scelte (come fa l'agente ogni minuto, ma subito).
pub async fn sync_remote_apps() -> Vec<String> {
    let platform = Platform::current();
    let Some(places) = tokio::task::spawn_blocking(move || shortcuts::default_places(platform)).await.ok().flatten() else {
        return Vec::new();
    };
    let paired: Vec<String> = crate::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
    if paired.is_empty() {
        return Vec::new();
    }
    let name = crate::client::default_client_name();
    crate::shortcuts_sync::sync(&paired, &name, &places, platform, &launcher()).await.errors
}

/// Pagina delle impostazioni: cosa c'è su questo sistema.
pub fn available() -> serde_json::Value {
    let platform = Platform::current();
    serde_json::json!({
        "hotkey": cfg!(windows),
        "app_icon": platform != Platform::MacOs,
        "print_menu": platform != Platform::MacOs,
        "send_menu": platform != Platform::MacOs,
        "remote_apps": true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        let h = Hotkey::parse("ctrl + alt + maiusc + u").unwrap();
        assert_eq!(h.canonical(), "Ctrl+Alt+Shift+U");
        assert_eq!(h.label(true), "Ctrl+Alt+Maiusc+U");
        assert_eq!(h.windows_codes(), (1 | 2 | 4, u32::from(b'U')));
        assert_eq!(Hotkey::parse("Win+F9").unwrap().windows_codes(), (8, 0x78));
        assert_eq!(Hotkey::parse("Alt+5").unwrap().canonical(), "Alt+5");
        // Solo Maiusc, due tasti, tasti strani: no.
        for bad in ["Shift+A", "Ctrl+A+B", "Ctrl+F25", "Ctrl+Tab", "Ctrl", "", "Ctrl+è"] {
            assert!(Hotkey::parse(bad).is_none(), "{bad}");
        }
        let p = normalize(ShortcutPrefs { disconnect_all: " ctrl+shift+f2 ".into(), ..Default::default() }).unwrap();
        assert_eq!(p.disconnect_all, "Ctrl+Shift+F2");
        assert!(normalize(ShortcutPrefs { disconnect_all: "Q".into(), ..Default::default() }).is_err());
        // Di default: nessuna scorciatoia.
        let d = ShortcutPrefs::default();
        assert!(disconnect_all_hotkey(&d).is_none() && !d.app_menu && !d.app_desktop && !d.print_menu && !d.remote_apps_menu && !d.remote_apps_desktop);
    }

    #[test]
    fn app_icon_and_remote_apps_follow_the_choices() {
        let t = tempfile::tempdir().unwrap();
        let places = Places {
            menu_dir: t.path().join("applications"),
            desktop_dir: Some(t.path().join("Scrivania")),
            icon_dir: t.path().join("icons"),
            manifest: t.path().join("shortcuts.json"),
        };
        std::fs::create_dir_all(t.path().join("Scrivania")).unwrap();
        let launcher = Path::new("/usr/bin/lanusb");
        // Un programma remoto già nel manifesto: l'icona di LanUSB non lo tocca.
        let mut m = Manifest::default();
        m.entries.insert("pc-lab/x".into(), Default::default());
        m.save(&places.manifest).unwrap();

        let on = ShortcutPrefs { app_menu: true, app_desktop: true, ..Default::default() };
        assert!(apply_app_icon(&on, &places, Platform::Linux, launcher, true).is_empty());
        let menu = places.menu_dir.join("lanusb-lanusb.desktop");
        let desk = t.path().join("Scrivania/lanusb-lanusb.desktop");
        let text = std::fs::read_to_string(&menu).unwrap();
        assert!(text.contains("Name=LanUSB") && text.contains("Exec=/usr/bin/lanusb gui") && text.contains("Categories=Utility;System;"), "{text}");
        assert!(desk.exists());
        assert!(Manifest::load(&places.manifest).entries.contains_key("pc-lab/x"));

        // Icona del desktop cancellata a mano e poi scelta di nuovo: torna.
        std::fs::remove_file(&desk).unwrap();
        assert!(apply_app_icon(&on, &places, Platform::Linux, launcher, true).is_empty());
        assert!(desk.exists(), "scelta di nuovo: l'icona del desktop deve tornare");

        // Solo il menu.
        let menu_only = ShortcutPrefs { app_menu: true, ..Default::default() };
        apply_app_icon(&menu_only, &places, Platform::Linux, launcher, true);
        assert!(menu.exists() && !desk.exists());
        // Niente: tolta anche dal menu; il programma remoto resta nel manifesto.
        apply_app_icon(&ShortcutPrefs::default(), &places, Platform::Linux, launcher, true);
        assert!(!menu.exists());
        let m = Manifest::load(&places.manifest);
        assert!(m.entries.contains_key("pc-lab/x") && !m.entries.contains_key(shortcuts::APP_KEY));

        // Programmi remoti.
        let offer = shortcuts::RemoteAppOffer { id: "a".into(), name: "Epson Scan".into(), device_key: "k".into(), device_name: "V700".into(), desktop: true, has_icon: false, tag: "t".into() };
        let spec = ShortcutSpec::new("pc-lab", "PC-Lab", &offer, None);
        assert!(remote_app_spec(spec.clone(), &ShortcutPrefs::default()).is_none());
        let s = remote_app_spec(spec.clone(), &ShortcutPrefs { remote_apps_menu: true, ..Default::default() }).unwrap();
        assert!(s.menu && !s.desktop);
        let s = remote_app_spec(spec, &ShortcutPrefs { remote_apps_desktop: true, ..Default::default() }).unwrap();
        assert!(!s.menu && s.desktop);
    }

    #[test]
    fn print_entry_for_linux() {
        let t = print_desktop_entry(Path::new("/opt/Lan USB/lanusb"));
        assert!(t.contains("MimeType=image/jpeg;") && t.contains("--print %F") && t.contains("NoDisplay=true"));
        assert!(t.lines().any(|l| l.starts_with("Exec=\"") && l.contains("Lan USB")), "{t}");
    }
}
