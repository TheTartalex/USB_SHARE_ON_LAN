//! **Notifiche di sistema**: "Reception chiede lo scanner", "Tocca a te",
//! "Stampa completata".
//!
//! * **Windows 10/11**: notifica del Centro notifiche (toast) con i
//!   pulsanti. I pulsanti sono indirizzi `lanusb://…`: Windows apre
//!   `lanusbw.exe` con l'indirizzo (protocollo registrato dall'installer).
//! * **macOS**: notifica del Centro notifiche; quando servono i pulsanti,
//!   una finestra di avviso che si chiude da sola.
//! * **Linux**: `notify-send` (pulsanti dove il desktop li supporta).
//!
//! Le notifiche partono in un thread a parte: non fermano mai chi le
//! manda. `LANUSB_NOTIFY_LOG=file` le scrive in un file invece di
//! mostrarle (prove automatiche).

use anyhow::{bail, Context};
use lanusb_core::tr;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoteAction {
    pub label: String,
    /// `lanusb://azione?parametri` (vedi [`handle_url`]).
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub title: String,
    pub body: String,
    pub actions: Vec<NoteAction>,
}

/// Indirizzo `lanusb://azione?k=v&…`.
pub fn url(action: &str, params: &[(&str, &str)]) -> String {
    let q: Vec<String> = params.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={}", pct(v))).collect();
    if q.is_empty() {
        format!("lanusb://{action}")
    } else {
        format!("lanusb://{action}?{}", q.join("&"))
    }
}

fn pct(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn unpct(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Azione e parametri di un indirizzo `lanusb://`.
pub fn parse_url(u: &str) -> Option<(String, Vec<(String, String)>)> {
    let rest = u.strip_prefix("lanusb://").or_else(|| u.strip_prefix("lanusb:"))?;
    let (action, query) = rest.split_once('?').unwrap_or((rest, ""));
    let action = action.trim_end_matches('/').to_ascii_lowercase();
    if action.is_empty() || !action.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    let params = query.split('&').filter(|p| !p.is_empty()).map(|p| {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        (unpct(k), unpct(v))
    });
    Some((action, params.collect()))
}

/// Notifiche spente o scritte nel file delle prove: `true` se è già fatta.
fn handled_without_showing(note: &Note) -> bool {
    if std::env::var_os("LANUSB_NO_NOTIFY").is_some() {
        return true;
    }
    if let Some(path) = std::env::var_os("LANUSB_NOTIFY_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{}", serde_json::to_string(note).unwrap_or_default());
        }
        return true;
    }
    false
}

/// Mostra la notifica e aspetta che sia partita (per chi sta per uscire).
/// Senza pulsanti.
pub fn show_now(note: Note) {
    if !handled_without_showing(&note) {
        let note = Note { actions: vec![], ..note };
        platform::show(&note);
    }
}

/// Mostra la notifica e dice se non è stato possibile (prova dalla
/// Diagnostica).
pub fn try_show(note: &Note) -> Result<(), String> {
    if handled_without_showing(note) {
        return Ok(());
    }
    #[cfg(windows)]
    {
        platform::toast(note)
    }
    #[cfg(not(windows))]
    {
        let note = Note { actions: vec![], ..note.clone() };
        platform::show(&note);
        Ok(())
    }
}

/// Mostra la notifica senza aspettare.
pub fn show(note: Note) {
    if handled_without_showing(&note) {
        return;
    }
    std::thread::spawn(move || {
        if let Some(chosen) = platform::show(&note) {
            // macOS e Linux: il pulsante scelto arriva qui.
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
            if let Ok(rt) = rt {
                if let Err(e) = rt.block_on(handle_url(&chosen)) {
                    tracing::warn!("{chosen}: {e:#}");
                }
            }
        }
    });
}

/// Esegue l'azione di un pulsante (o dell'indirizzo con cui Windows apre
/// `lanusbw.exe`).
/// * `open?page=…&server=…` apre la finestra;
/// * `release?server=…&session=…` cede subito il dispositivo;
/// * `extend?server=…&session=…` chiede altro tempo.
pub async fn handle_url(u: &str) -> anyhow::Result<()> {
    let (action, params) = parse_url(u).with_context(|| tr!(format!("indirizzo non valido: {u}"), format!("invalid address: {u}")))?;
    let get = |k: &str| params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
    let server = get("server");
    match action.as_str() {
        "open" => crate::gui::run(get("page"), server, true, crate::gui::Opened::Print(vec![])).await,
        "release" | "extend" => {
            let session = get("session").and_then(|s| uuid::Uuid::parse_str(&s).ok()).context("session")?;
            let api = crate::net::Connector::system().connect(server.as_deref()).await?;
            let session = lanusb_core::arbiter::SessionId(session);
            if action == "release" {
                api.release(session).await?;
            } else if !api.extend(session).await? {
                show(Note {
                    title: "LanUSB".into(),
                    body: tr!("Non si può avere altro tempo: il limite è già stato raggiunto.", "No more time can be granted: the limit has been reached.").into(),
                    actions: vec![],
                });
            }
            Ok(())
        }
        // Qualcosa arrivato con «Invia a un PC»: solo per identificativo, così
        // un indirizzo di una pagina web non può aprire file qualsiasi.
        "received" => {
            let (id, what) = (get("id").context("id")?, get("do").unwrap_or_default());
            if what == "page" {
                return crate::gui::run(Some("condivisi".into()), server, true, crate::gui::Opened::Print(vec![])).await;
            }
            crate::post::act(&id, &what)
        }
        other => bail!(tr!(format!("azione sconosciuta: {other}"), format!("unknown action: {other}"))),
    }
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// Il simbolo di LanUSB accanto al testo, se è installato con il programma.
fn logo() -> String {
    let Some(p) = std::env::current_exe().ok().map(|e| e.with_file_name("lanusb.png")).filter(|p| cfg!(windows) && p.is_file()) else { return String::new() };
    format!("<image placement=\"appLogoOverride\" src=\"file:///{}\"/>", xml(&p.to_string_lossy().replace('\\', "/").replace(' ', "%20")))
}

/// Contenuto della notifica di Windows (formato ToastGeneric).
pub fn toast_xml(note: &Note, with_actions: bool) -> String {
    let mut s = String::from("<toast");
    if with_actions {
        s.push_str(&format!(" activationType=\"protocol\" launch=\"{}\"", xml(&url("open", &[("page", "dispositivi")]))));
    }
    s.push_str(&format!("><visual><binding template=\"ToastGeneric\">{}<text>{}</text><text>{}</text></binding></visual>", logo(), xml(&note.title), xml(&note.body)));
    if with_actions && !note.actions.is_empty() {
        s.push_str("<actions>");
        for a in note.actions.iter().take(5) {
            s.push_str(&format!("<action content=\"{}\" activationType=\"protocol\" arguments=\"{}\"/>", xml(&a.label), xml(&a.url)));
        }
        s.push_str("</actions>");
    }
    s.push_str("</toast>");
    s
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::os::windows::process::CommandExt;
    const NO_WINDOW: u32 = 0x0800_0000;

    fn protocol_registered() -> bool {
        std::process::Command::new("reg").args(["query", r"HKCR\lanusb", "/v", "URL Protocol"]).creation_flags(NO_WINDOW).output().is_ok_and(|o| o.status.success())
    }

    fn b64(data: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for c in data.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for i in 0..4 {
                if i <= c.len() {
                    out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
                } else {
                    out.push('=');
                }
            }
        }
        out
    }

    pub fn show(note: &Note) -> Option<String> {
        if let Err(e) = toast(note) {
            tracing::warn!("notifica «{}» non mostrata: {e}", note.title);
        }
        // I pulsanti li esegue Windows aprendo lanusbw.exe con l'indirizzo.
        None
    }

    /// Notifiche spente nelle impostazioni di Windows (per tutti o per LanUSB).
    fn disabled_reason() -> Option<String> {
        let q = |key: &str, val: &str| {
            std::process::Command::new("reg")
                .args(["query", key, "/v", val])
                .creation_flags(NO_WINDOW)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .is_some_and(|o| lanusb_core::text::decode(&o.stdout).contains("0x0"))
        };
        if q(r"HKCU\Software\Microsoft\Windows\CurrentVersion\PushNotifications", "ToastEnabled") {
            return Some(tr!("le notifiche sono spente in Windows (Impostazioni › Sistema › Notifiche)", "notifications are off in Windows (Settings › System › Notifications)").into());
        }
        if q(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Notifications\Settings\LanUSB", "Enabled") {
            return Some(tr!("le notifiche di LanUSB sono spente (Impostazioni › Sistema › Notifiche › LanUSB)", "LanUSB notifications are off (Settings › System › Notifications › LanUSB)").into());
        }
        None
    }

    pub fn toast(note: &Note) -> Result<(), String> {
        if let Some(why) = disabled_reason() {
            return Err(why);
        }
        let ps = lanusb_core::text::ps_escape;
        let exe = std::env::current_exe().ok();
        let icon = exe.as_ref().map(|e| e.with_file_name("lanusb.png")).filter(|p| p.exists()).or_else(|| exe.as_ref().map(|e| e.with_file_name("lanusb.ico")));
        let xml = toast_xml(note, protocol_registered());
        // Nome "LanUSB" nel Centro notifiche: identificativo registrato
        // dall'installer (senza installazione: per l'utente). Se Windows lo
        // rifiuta si usa quello di PowerShell, che c'è sempre.
        let script = format!(
            "$ErrorActionPreference='Stop'\n\
             $null=[Windows.UI.Notifications.ToastNotificationManager,Windows.UI.Notifications,ContentType=WindowsRuntime]\n\
             $null=[Windows.Data.Xml.Dom.XmlDocument,Windows.Data.Xml.Dom.XmlDocument,ContentType=WindowsRuntime]\n\
             $x=New-Object Windows.Data.Xml.Dom.XmlDocument\n$x.LoadXml('{}')\n\
             try {{\n\
               if (-not (Test-Path 'Registry::HKEY_CLASSES_ROOT\\AppUserModelId\\LanUSB')) {{\n\
                 $k='HKCU:\\Software\\Classes\\AppUserModelId\\LanUSB'\n\
                 New-Item -Path $k -Force | Out-Null\n\
                 Set-ItemProperty -Path $k -Name DisplayName -Value 'LanUSB'\n\
                 {}\
               }}\n\
               [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('LanUSB').Show([Windows.UI.Notifications.ToastNotification]::new($x))\n\
             }} catch {{\n\
               [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show([Windows.UI.Notifications.ToastNotification]::new($x))\n\
             }}\n",
            ps(&xml),
            icon.map(|i| format!("Set-ItemProperty -Path $k -Name IconUri -Value '{}'\n", ps(&i.to_string_lossy()))).unwrap_or_default()
        );
        let utf16: Vec<u8> = script.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let r = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &b64(&utf16)])
            .creation_flags(NO_WINDOW)
            .output();
        match r {
            Ok(o) if o.status.success() => {
                tracing::info!("notifica: {} · {}", note.title, note.body);
                Ok(())
            }
            Ok(o) => Err(lanusb_core::text::decode(&o.stderr).trim().to_string()),
            Err(e) => Err(e.to_string()),
        }
    }

    #[cfg(test)]
    #[test]
    fn base64() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(b64(b"M"), "TQ==");
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;

    fn esc(s: &str) -> String {
        s.replace('\\', "\\\\").replace('"', "\\\"")
    }

    pub fn show(note: &Note) -> Option<String> {
        if note.actions.is_empty() {
            let _ = std::process::Command::new("osascript")
                .args(["-e", &format!("display notification \"{}\" with title \"LanUSB\" subtitle \"{}\"", esc(&note.body), esc(&note.title))])
                .status();
            return None;
        }
        // Con i pulsanti: finestra di avviso che si chiude da sola dopo 2 minuti.
        let mut buttons: Vec<String> = note.actions.iter().take(2).map(|a| format!("\"{}\"", esc(&a.label))).collect();
        buttons.reverse();
        let close = tr!("Chiudi", "Close");
        buttons.insert(0, format!("\"{close}\""));
        let default = note.actions.first().map(|a| esc(&a.label)).unwrap_or_default();
        let script = format!(
            "button returned of (display dialog \"{}\" with title \"LanUSB · {}\" buttons {{{}}} default button \"{}\" with icon note giving up after 120)",
            esc(&note.body),
            esc(&note.title),
            buttons.join(", "),
            default
        );
        let o = std::process::Command::new("osascript").args(["-e", &script]).output().ok()?;
        let chosen = lanusb_core::text::decode(&o.stdout).trim().to_string();
        note.actions.iter().find(|a| a.label == chosen).map(|a| a.url.clone())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod platform {
    use super::*;

    pub fn show(note: &Note) -> Option<String> {
        let icon = std::env::current_exe().ok().map(|e| e.with_file_name("lanusb.png")).filter(|p| p.exists()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "lanusb".into());
        if !note.actions.is_empty() {
            // notify-send ≥ 0.7.10: aspetta la scelta e la scrive.
            let mut cmd = std::process::Command::new("notify-send");
            cmd.args(["-a", "LanUSB", "-i", &icon, "-u", "critical", "--wait"]);
            for (i, a) in note.actions.iter().enumerate() {
                cmd.arg(format!("--action=a{i}={}", a.label));
            }
            cmd.args([&note.title, &note.body]);
            if let Ok(o) = cmd.output() {
                if o.status.success() {
                    let chosen = lanusb_core::text::decode(&o.stdout).trim().to_string();
                    return chosen.strip_prefix('a').and_then(|i| i.parse::<usize>().ok()).and_then(|i| note.actions.get(i)).map(|a| a.url.clone());
                }
            }
        }
        let ok = std::process::Command::new("notify-send").args(["-a", "LanUSB", "-i", &icon, &note.title, &note.body]).status().is_ok_and(|s| s.success());
        if !ok {
            // Senza notify-send: direttamente il servizio di notifica del desktop.
            let _ = std::process::Command::new("gdbus")
                .args([
                    "call",
                    "--session",
                    "--dest=org.freedesktop.Notifications",
                    "--object-path=/org/freedesktop/Notifications",
                    "--method=org.freedesktop.Notifications.Notify",
                    "LanUSB",
                    "0",
                    &icon,
                    &note.title,
                    &note.body,
                    "[]",
                    "{}",
                    "-1",
                ])
                .status();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_round_trip() {
        let u = url("release", &[("server", "pc-stampa:7340"), ("session", "a b&c")]);
        assert_eq!(u, "lanusb://release?server=pc-stampa%3A7340&session=a%20b%26c");
        let (a, p) = parse_url(&u).unwrap();
        assert_eq!(a, "release");
        assert_eq!(p, vec![("server".into(), "pc-stampa:7340".into()), ("session".into(), "a b&c".into())]);
        assert_eq!(parse_url("lanusb://open/").unwrap().0, "open");
        assert!(parse_url("http://x").is_none());
        assert!(parse_url("lanusb://../x").is_none());
        assert_eq!(unpct("%E2%82%AC%"), "€%");
    }

    #[test]
    fn toast_escapes_and_has_buttons() {
        let n = Note {
            title: "Reception chiede <V700>".into(),
            body: "a & b".into(),
            actions: vec![NoteAction { label: "Cedi ora".into(), url: url("release", &[("session", "1"), ("server", "h")]) }],
        };
        let x = toast_xml(&n, true);
        assert!(x.contains("&lt;V700&gt;"));
        assert!(x.contains("a &amp; b"));
        assert!(x.contains("arguments=\"lanusb://release?session=1&amp;server=h\""));
        assert!(!toast_xml(&n, false).contains("<actions>"));
    }
}
