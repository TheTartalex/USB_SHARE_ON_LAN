//! Lato principale delle **App remote**: icona del programma e avvio (o
//! collegamento al programma già aperto).
//!
//! L'avvio deve avvenire nella sessione dell'utente collegato al
//! principale (i programmi con finestre non partono dal servizio di
//! sistema): su Windows lo fa la app LanUSB che gira nella sessione
//! dell'utente, a cui il servizio passa la richiesta.

use crate::autoshare::remoteapp::RemoteAppConfig;
use crate::catalog::glob_match;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum LaunchOutcome {
    /// Il programma era già aperto: ci si collega a quello.
    Attached { pid: u32 },
    Started { pid: u32 },
}

impl LaunchOutcome {
    pub fn pid(&self) -> u32 {
        match self {
            LaunchOutcome::Attached { pid } | LaunchOutcome::Started { pid } => *pid,
        }
    }
}

/// Processi del programma: quello aperto, i suoi figli e quelli con lo
/// stesso eseguibile (molti programmi passano a un secondo processo).
pub fn related_pids(exe: &str, pid: Option<u32>) -> Vec<u32> {
    let name = process_name(exe);
    let mut sys = sysinfo::System::new();
    sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
    sys.processes()
        .iter()
        .filter(|(p, pr)| {
            let child_of = pid.is_some() && pr.parent().map(|q| q.as_u32()) == pid;
            Some(p.as_u32()) == pid || child_of || glob_match(&name, &pr.name().to_string_lossy())
        })
        .map(|(p, _)| p.as_u32())
        .collect()
}

/// Nome del processo di un eseguibile ("escndv.exe" da "C:\...\escndv.exe").
pub fn process_name(exe: &str) -> String {
    exe.rsplit(['\\', '/']).next().unwrap_or(exe).to_string()
}

/// Apre il programma, o si collega a quello già aperto se configurato così.
pub fn launch(app: &RemoteAppConfig) -> std::io::Result<LaunchOutcome> {
    if app.exe.trim().is_empty() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, crate::tr!("programma senza eseguibile", "program without an executable")));
    }
    if app.attach_if_running {
        let name = process_name(&app.exe);
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        if let Some((pid, _)) = sys.processes().iter().find(|(_, p)| glob_match(&name, &p.name().to_string_lossy())) {
            return Ok(LaunchOutcome::Attached { pid: pid.as_u32() });
        }
    }
    let mut cmd = std::process::Command::new(&app.exe);
    cmd.args(&app.args);
    if let Some(dir) = Path::new(&app.exe).parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let child = cmd.spawn()?;
    Ok(LaunchOutcome::Started { pid: child.id() })
}

/// Icona del programma in PNG (la più grande disponibile, fino a 256 px).
pub fn icon_png(exe: &str) -> Option<Vec<u8>> {
    if cfg!(windows) {
        windows_icon(exe)
    } else {
        linux_icon(exe)
    }
}

/// Windows: icona dell'eseguibile a 256 px (PrivateExtractIcons), con
/// ripiego sull'icona associata.
pub const WINDOWS_ICON_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class LanUsbIcon {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern uint PrivateExtractIcons(string file, int index, int cx, int cy, IntPtr[] icons, uint[] ids, uint count, uint flags);
  [DllImport("user32.dll")] public static extern bool DestroyIcon(IntPtr h);
}
'@
$exe = $env:LANUSB_EXE
$h = New-Object IntPtr[] 1; $ids = New-Object UInt32[] 1
$bmp = $null
foreach ($size in 256, 128, 64, 48) {
  $n = [LanUsbIcon]::PrivateExtractIcons($exe, 0, $size, $size, $h, $ids, 1, 0)
  if ($n -ge 1 -and $h[0] -ne [IntPtr]::Zero) { $bmp = [System.Drawing.Icon]::FromHandle($h[0]).ToBitmap(); break }
}
if ($bmp -eq $null) { $bmp = [System.Drawing.Icon]::ExtractAssociatedIcon($exe).ToBitmap() }
$ms = New-Object IO.MemoryStream
$bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
[Convert]::ToBase64String($ms.ToArray())
"#;

fn windows_icon(exe: &str) -> Option<Vec<u8>> {
    let mut c = std::process::Command::new("powershell.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Senza la finestra nera del terminale.
        c.creation_flags(0x0800_0000);
    }
    let out = c
        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", WINDOWS_ICON_SCRIPT])
        .env("LANUSB_EXE", exe)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    base64_decode(crate::text::decode(&out.stdout).trim())
}

/// Debian: icona dal file `.desktop` del programma, cercata nel tema
/// `hicolor` e in `/usr/share/pixmaps`.
fn linux_icon(exe: &str) -> Option<Vec<u8>> {
    let name = process_name(exe);
    let icon = desktop_icon_name(Path::new("/usr/share/applications"), &name).unwrap_or(name);
    if icon.starts_with('/') {
        return std::fs::read(&icon).ok().filter(|b| crate::shortcuts::png_size(b).is_some());
    }
    for p in icon_candidates(&icon) {
        if let Ok(b) = std::fs::read(&p) {
            if crate::shortcuts::png_size(&b).is_some() {
                return Some(b);
            }
        }
    }
    None
}

fn icon_candidates(icon: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["512x512", "256x256", "128x128", "96x96", "64x64", "48x48"]
        .iter()
        .map(|s| PathBuf::from(format!("/usr/share/icons/hicolor/{s}/apps/{icon}.png")))
        .collect();
    v.push(PathBuf::from(format!("/usr/share/pixmaps/{icon}.png")));
    v
}

/// Nome dell'icona nel file `.desktop` che avvia `exe_name`.
pub fn desktop_icon_name(dir: &Path, exe_name: &str) -> Option<String> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        if let Some(icon) = parse_desktop_icon(&text, exe_name) {
            return Some(icon);
        }
    }
    None
}

fn parse_desktop_icon(text: &str, exe_name: &str) -> Option<String> {
    let mut exec_ok = false;
    let mut icon = None;
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Exec=") {
            let first = v.split_whitespace().next().unwrap_or("").trim_matches('"');
            exec_ok = process_name(first) == exe_name;
        } else if let Some(v) = line.strip_prefix("Icon=") {
            icon = Some(v.trim().to_string());
        }
    }
    exec_ok.then_some(icon).flatten()
}

/// Decodifica base64 (standard, con `=` finale).
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
    if !bytes.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().rev().take_while(|c| **c == b'=').count();
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n <<= 6;
            if i < 4 - pad {
                n |= val(*c)?;
            }
        }
        out.push((n >> 16) as u8);
        if pad < 2 {
            out.push((n >> 8) as u8);
        }
        if pad < 1 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(process_name(r"C:\Program Files\EPSON\escndv.exe"), "escndv.exe");
        assert_eq!(process_name("/usr/bin/vuescan"), "vuescan");
        assert_eq!(base64_decode("TGFuVVNC").unwrap(), b"LanUSB");
        assert_eq!(base64_decode("TGFuVQ==").unwrap(), b"LanU");
        assert_eq!(base64_decode("TGFuVVM=").unwrap(), b"LanUS");
        assert!(base64_decode("abc").is_none());
        let d = "[Desktop Entry]\nName=VueScan\nExec=\"/opt/VueScan/vuescan\" %F\nIcon=vuescan\n";
        assert_eq!(parse_desktop_icon(d, "vuescan").as_deref(), Some("vuescan"));
        assert_eq!(parse_desktop_icon(d, "xsane"), None);
    }

    #[test]
    fn launch_and_attach() {
        let err = launch(&RemoteAppConfig::default()).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
        if cfg!(unix) {
            let app = RemoteAppConfig { exe: "/bin/sleep".into(), args: vec!["2".into()], attach_if_running: false, ..Default::default() };
            let LaunchOutcome::Started { pid } = launch(&app).unwrap() else { panic!() };
            // Ora è aperto: con "collegati se già aperto" non se ne apre un altro.
            let again = RemoteAppConfig { attach_if_running: true, ..app };
            assert!(matches!(launch(&again).unwrap(), LaunchOutcome::Attached { .. }));
            let _ = pid;
        }
    }
}
