//! Sincronizzazione delle icone delle App remote su questa postazione.
//!
//! Chiede a ogni principale i programmi offerti a questa postazione e
//! crea, aggiorna o toglie le icone nel menu e sul desktop. Un principale
//! spento non fa sparire le sue icone (si riprova al giro dopo).

use lanusb_core::shortcuts::{self, Manifest, Places, Platform, ShortcutSpec, Step};
use std::path::{Path, PathBuf};

/// Icona di LanUSB, usata quando il principale non ha quella del programma.
pub const LANUSB_ICON_PNG: &[u8] = include_bytes!("../../../assets/icon/png/lanusb-256.png");

#[derive(Debug, Default)]
pub struct SyncReport {
    pub written: usize,
    pub removed: usize,
    pub offered: usize,
    pub unreachable: Vec<(String, String)>,
    pub errors: Vec<String>,
}

fn save_icon(dir: &Path, name: &str, png: &[u8], platform: Platform) -> Option<PathBuf> {
    let path = dir.join(format!("{name}.{}", platform.icon_ext()));
    if path.exists() {
        return Some(path);
    }
    let bytes = shortcuts::icon_for_platform(png, platform)?;
    std::fs::create_dir_all(dir).ok()?;
    std::fs::write(&path, bytes).ok()?;
    Some(path)
}

/// Sincronizza le icone. `servers` vuoto = quelli già noti (dal manifesto).
/// Menu e desktop seguono le scelte delle Impostazioni di questo client
/// (di default nessuna icona: quelle già fatte si tolgono).
pub async fn sync(servers: &[String], client_name: &str, places: &Places, platform: Platform, launcher: &Path) -> SyncReport {
    sync_with(&crate::client_shortcuts::load(), servers, client_name, places, platform, launcher).await
}

/// Come [`sync`], con le scelte date (prove).
pub async fn sync_with(prefs: &crate::client_shortcuts::ShortcutPrefs, servers: &[String], client_name: &str, places: &Places, platform: Platform, launcher: &Path) -> SyncReport {
    let mut report = SyncReport::default();
    let mut manifest = Manifest::load(&places.manifest);
    let wanted: Vec<String> = if servers.is_empty() { manifest.servers.clone() } else { servers.to_vec() };
    let default_icon = save_icon(&places.icon_dir, "lanusb", LANUSB_ICON_PNG, platform);
    let exists = |p: &Path| p.exists();
    let mut steps: Vec<Step> = Vec::new();

    for server in &wanted {
        let api = match crate::net::Connector::system().connect(Some(server)).await {
            Ok(a) => a,
            Err(e) => {
                report.unreachable.push((server.clone(), e.to_string()));
                continue;
            }
        };
        let (info, offers) = match tokio::try_join!(api.info(), api.apps(client_name)) {
            Ok(x) => x,
            Err(e) => {
                report.unreachable.push((server.clone(), e.to_string()));
                continue;
            }
        };
        report.offered += offers.len();
        let mut specs = Vec::new();
        for o in &offers {
            let key_slug = shortcuts::slug(&format!("{server}-{}", o.id));
            let mut icon = None;
            // Icone vere scaricate solo se servono.
            if o.has_icon && (prefs.remote_apps_menu || prefs.remote_apps_desktop) {
                let cached = places.icon_dir.join(format!("{key_slug}-{}.{}", o.tag, platform.icon_ext()));
                icon = if cached.exists() {
                    Some(cached)
                } else if let Ok(Some(png)) = api.app_icon(&o.id).await {
                    save_icon(&places.icon_dir, &format!("{key_slug}-{}", o.tag), &png, platform)
                } else {
                    None
                };
            }
            if let Some(spec) = crate::client_shortcuts::remote_app_spec(ShortcutSpec::new(server, &info.name, o, icon.or_else(|| default_icon.clone())), prefs) {
                specs.push(spec);
            }
        }
        let (s, m) = shortcuts::plan_for_server(server, &specs, &manifest, platform, launcher, places, &exists);
        steps.extend(s);
        manifest = m;
    }

    // Principali tolti dall'elenco: via le loro icone.
    if !servers.is_empty() {
        for old in manifest.servers.clone() {
            if !wanted.iter().any(|w| shortcuts::slug(w) == shortcuts::slug(&old)) {
                let (s, m) = shortcuts::plan_for_server(&old, &[], &manifest, platform, launcher, places, &exists);
                steps.extend(s);
                manifest = m;
            }
        }
        manifest.servers = wanted.clone();
    }

    for s in &steps {
        match s {
            Step::Write(_) => report.written += 1,
            Step::Remove(_) => report.removed += 1,
        }
    }
    report.errors = shortcuts::apply(&steps);
    // L'icona di LanUSB stessa (chiavi "~…") la gestisce chi salva le
    // Impostazioni, magari mentre qui si parlava con i principali: si tiene
    // quella sul disco invece di riscrivere la copia letta all'inizio.
    let disk = Manifest::load(&places.manifest);
    manifest.entries.retain(|k, _| !k.starts_with('~'));
    manifest.entries.extend(disk.entries.into_iter().filter(|(k, _)| k.starts_with('~')));
    if let Err(e) = manifest.save(&places.manifest) {
        report.errors.push(format!("{}: {e}", places.manifest.display()));
    }
    report
}

/// Toglie tutte le icone create da LanUSB (disinstallazione).
pub fn remove_all(places: &Places) -> Vec<String> {
    let manifest = Manifest::load(&places.manifest);
    let steps: Vec<Step> = manifest.entries.values().flat_map(|e| e.files.iter()).filter(|p| p.exists()).map(|p| Step::Remove(p.clone())).collect();
    let mut errors = shortcuts::apply(&steps);
    if let Err(e) = Manifest::default().save(&places.manifest) {
        errors.push(e.to_string());
    }
    errors
}

/// Messaggio a chi ha fatto doppio clic sull'icona (non c'è un terminale).
pub fn notify_user(title: &str, text: &str) {
    let q = lanusb_core::text::ps_escape;
    let _ = if cfg!(windows) {
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.MessageBox]::Show('{}', '{}') | Out-Null", q(text), q(title)),
            ])
            .status()
    } else if cfg!(target_os = "macos") {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        std::process::Command::new("osascript").args(["-e", &format!("display dialog \"{}\" with title \"{}\" buttons {{\"OK\"}}", esc(text), esc(title))]).status()
    } else {
        std::process::Command::new("notify-send").args([title, text]).status()
    };
}

/// Domanda Sì/No all'utente (aggiornamento in modalità "chiedi").
pub fn ask_user(title: &str, text: &str) -> bool {
    ask(title, text, "Aggiorna", lanusb_core::tr!("Più tardi", "Later")).unwrap_or(false)
}

/// Domanda Sì/No all'utente. `None` se la finestra non si può mostrare
/// (nessuna sessione grafica) o è stata chiusa senza rispondere.
pub fn ask(title: &str, text: &str, yes: &str, no: &str) -> Option<bool> {
    let q = lanusb_core::text::ps_escape;
    if cfg!(windows) {
        // MessageBox Sì/No: i pulsanti sono quelli di Windows.
        let o = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!(
                    "Add-Type -AssemblyName System.Windows.Forms; [System.Windows.Forms.MessageBox]::Show('{}', '{}', 'YesNo', 'Question')",
                    q(&text.replace("\\n", "`n")),
                    q(title)
                ),
            ])
            .output()
            .ok()?;
        return match lanusb_core::text::decode(&o.stdout).trim() {
            "Yes" => Some(true),
            "No" => Some(false),
            _ => None,
        };
    }
    if cfg!(target_os = "macos") {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let o = std::process::Command::new("osascript")
            .args(["-e", &format!("button returned of (display dialog \"{}\" with title \"{}\" buttons {{\"{}\", \"{}\"}} default button \"{}\")", esc(text), esc(title), esc(no), esc(yes), esc(yes))])
            .output()
            .ok()?;
        let b = lanusb_core::text::decode(&o.stdout).trim().to_string();
        return if b == yes { Some(true) } else if b == no { Some(false) } else { None };
    }
    let o = std::process::Command::new("zenity")
        .args(["--question", "--title", title, "--text", &text.replace("\\n", "\n"), &format!("--ok-label={yes}"), &format!("--cancel-label={no}")])
        .output()
        .ok()?;
    match o.status.code() {
        Some(0) => Some(true),
        Some(1) if o.stderr.is_empty() => Some(false),
        _ => None,
    }
}
