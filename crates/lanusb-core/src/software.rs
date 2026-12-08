//! Programmi installati sul PC: servono a proporre le App remote e a sapere
//! con quale eseguibile un programma compare tra i processi (il catalogo
//! conosce i nomi, il sistema conosce i percorsi veri).
//!
//! * Windows: chiavi "Uninstall" del registro (64 e 32 bit, macchina e
//!   utente), con `DisplayIcon` che di solito indica l'eseguibile principale.
//! * Debian: `dpkg-query`.
//! * macOS: cartelle `.app` in /Applications.

use crate::backend::{run, Result};
use crate::catalog::{KnownApp, APPS};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledApp {
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    /// Eseguibile principale, se noto (percorso completo).
    pub exe: Option<String>,
}

impl InstalledApp {
    /// Nome del processo dell'eseguibile principale ("EpsonScan2").
    pub fn process_name(&self) -> Option<String> {
        let exe = self.exe.as_deref()?;
        let file = exe.rsplit(['\\', '/']).next()?;
        let file = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
        Some(file.to_string()).filter(|s| !s.is_empty())
    }
}

pub const WINDOWS_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$keys = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*','HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
Get-ItemProperty $keys | Where-Object { $_.DisplayName } | Select-Object DisplayName,DisplayVersion,Publisher,DisplayIcon,InstallLocation | ConvertTo-Json -Compress"#;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WinEntry {
    display_name: Option<String>,
    display_version: Option<String>,
    publisher: Option<String>,
    display_icon: Option<String>,
}

/// Interpreta l'uscita JSON di [`WINDOWS_SCRIPT`] (oggetto singolo o lista).
pub fn parse_windows(json: &str) -> Vec<InstalledApp> {
    let json = json.trim();
    if json.is_empty() {
        return vec![];
    }
    let entries: Vec<WinEntry> = if json.starts_with('[') {
        serde_json::from_str(json).unwrap_or_default()
    } else {
        serde_json::from_str::<WinEntry>(json).map(|e| vec![e]).unwrap_or_default()
    };
    let mut out: Vec<InstalledApp> = entries
        .into_iter()
        .filter_map(|e| {
            let exe = e.display_icon.as_deref().and_then(|i| {
                // "C:\...\app.exe,0" oppure "\"C:\...\app.exe\"".
                let p = i.split(',').next()?.trim().trim_matches('"');
                p.to_lowercase().ends_with(".exe").then(|| p.to_string())
            });
            Some(InstalledApp { name: e.display_name?.trim().to_string(), version: e.display_version, publisher: e.publisher, exe })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// `dpkg-query -W -f '${Package}\t${Version}\n'`.
pub fn parse_dpkg(out: &str) -> Vec<InstalledApp> {
    out.lines()
        .filter_map(|l| {
            let (n, v) = l.split_once('\t')?;
            Some(InstalledApp { name: n.trim().to_string(), version: Some(v.trim().to_string()), publisher: None, exe: Some(n.trim().to_string()) })
        })
        .collect()
}

pub fn installed() -> Result<Vec<InstalledApp>> {
    if cfg!(windows) {
        Ok(parse_windows(&run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", WINDOWS_SCRIPT])?))
    } else if cfg!(target_os = "macos") {
        let mut v = Vec::new();
        for dir in ["/Applications", "/Applications/Utilities"] {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().into_owned();
                    if let Some(name) = n.strip_suffix(".app") {
                        v.push(InstalledApp { name: name.to_string(), version: None, publisher: None, exe: Some(name.to_string()) });
                    }
                }
            }
        }
        Ok(v)
    } else {
        Ok(parse_dpkg(&run("dpkg-query", &["-W", "-f", "${Package}\t${Version}\n"])?))
    }
}

/// Programma del catalogo trovato installato.
#[derive(Debug, Clone, Serialize)]
pub struct CatalogMatch {
    pub app: &'static KnownApp,
    pub installed: InstalledApp,
}

impl CatalogMatch {
    /// Nomi di processo da osservare: quelli del catalogo più l'eseguibile vero.
    pub fn process_patterns(&self) -> Vec<String> {
        let mut v: Vec<String> = self.app.processes.iter().map(|s| s.to_string()).collect();
        if let Some(p) = self.installed.process_name() {
            if !v.iter().any(|x| crate::catalog::glob_match(x, &p)) {
                v.push(p);
            }
        }
        v
    }
}

pub fn match_catalog(installed: &[InstalledApp]) -> Vec<CatalogMatch> {
    let mut out = Vec::new();
    for app in APPS {
        let found = installed.iter().find(|i| {
            let n = i.name.to_lowercase();
            app.installed_as.iter().any(|w| n.contains(w))
                // "Epson Scan" non deve prendere "Epson Scan 2".
                && !(app.id == "epson-scan" && n.contains("scan 2"))
        });
        if let Some(i) = found {
            out.push(CatalogMatch { app, installed: i.clone() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_registry_listing() {
        let json = r#"[{"DisplayName":"EPSON Scan","DisplayVersion":"3.9.4.0","Publisher":"Seiko Epson Corporation","DisplayIcon":"C:\\Windows\\escndv\\escndv.exe,0"},
            {"DisplayName":"Epson Scan 2","DisplayVersion":"6.5","Publisher":"Seiko Epson Corporation","DisplayIcon":"\"C:\\Program Files (x86)\\epson\\Epson Scan 2\\Core\\EpsonScan2.exe\""},
            {"DisplayName":"OBS Studio","DisplayIcon":"C:\\Program Files\\obs-studio\\bin\\64bit\\obs64.exe"},
            {"DisplayName":"Driver senza icona"}, {"DisplayVersion":"1"}]"#;
        let apps = parse_windows(json);
        assert_eq!(apps.len(), 4);
        let m = match_catalog(&apps);
        let ids: Vec<&str> = m.iter().map(|m| m.app.id).collect();
        assert_eq!(ids, vec!["epson-scan", "epson-scan-2", "obs"]);
        assert_eq!(m[0].installed.name, "EPSON Scan");
        assert!(m[1].process_patterns().contains(&"epsonscan2*".to_string()));
        assert_eq!(m[2].installed.process_name().as_deref(), Some("obs64"));
        // Un oggetto solo (PowerShell non mette la lista).
        assert_eq!(parse_windows(r#"{"DisplayName":"VueScan x64","DisplayIcon":"C:\\VueScan\\vuescan.exe"}"#)[0].process_name().as_deref(), Some("vuescan"));
    }

    #[test]
    fn dpkg_listing() {
        let apps = parse_dpkg("xsane\t0.999-12\nsane-utils\t1.2.1-7\n");
        assert_eq!(match_catalog(&apps).iter().map(|m| m.app.id).collect::<Vec<_>>(), vec!["xsane"]);
    }
}
