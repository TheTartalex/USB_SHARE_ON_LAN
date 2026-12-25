//! Proxy di sistema sulla postazione: «usa internet del server». Si salvano
//! le impostazioni di prima e si rimettono quando lo si spegne.
//!
//! Windows: impostazioni Internet dell'utente (browser, Store, gran parte
//! dei programmi). Linux: GNOME (gsettings). macOS: ogni servizio di rete
//! (networksetup, può chiedere la password di amministratore).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Indirizzi che non passano mai dal proxy (rete locale).
pub const BYPASS: &[&str] = &["localhost", "127.0.0.1", "::1", "10.*", "172.16.*", "172.17.*", "172.18.*", "172.19.*", "172.2*", "172.30.*", "172.31.*", "192.168.*", "169.254.*", "*.local"];

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    /// "host:porta" impostato da LanUSB.
    ours: String,
    /// Valori di prima (nome → valore), per rimetterli.
    previous: Vec<(String, String)>,
}

fn file() -> PathBuf {
    crate::gui::user_dir().join("proxy-precedente.json")
}

fn load() -> Option<Saved> {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Server il cui internet questa postazione sta usando ("host:porta").
pub fn current() -> Option<String> {
    load().map(|s| s.ours)
}

pub fn enable(host: &str, port: u16) -> Result<(), String> {
    let ours = if host.contains(':') { format!("[{host}]:{port}") } else { format!("{host}:{port}") };
    // Prima volta: si salvano le impostazioni dell'utente (non le nostre).
    let previous = match load() {
        Some(s) => s.previous,
        None => imp::read()?,
    };
    imp::apply(&ours, host, port)?;
    let s = Saved { ours: ours.clone(), previous };
    std::fs::create_dir_all(crate::gui::user_dir()).map_err(|e| e.to_string())?;
    std::fs::write(file(), serde_json::to_vec_pretty(&s).unwrap_or_default()).map_err(|e| e.to_string())?;
    tracing::info!("internet del server attivo su questa postazione ({ours})");
    Ok(())
}

pub fn disable() -> Result<(), String> {
    let Some(s) = load() else { return Ok(()) };
    imp::restore(&s.previous)?;
    let _ = std::fs::remove_file(file());
    tracing::info!("internet del server spento su questa postazione");
    Ok(())
}

#[cfg(windows)]
mod imp {
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
    const VALUES: [&str; 3] = ["ProxyEnable", "ProxyServer", "ProxyOverride"];

    fn reg(args: &[&str]) -> Result<String, String> {
        lanusb_core::backend::run("reg", args).map_err(|e| e.to_string())
    }

    pub fn read() -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        for v in VALUES {
            // Riga «    Nome    REG_TIPO    valore» (uguale in ogni lingua).
            let val = reg(&["query", KEY, "/v", v]).ok().and_then(|o| o.lines().find(|l| l.trim_start().starts_with(v)).map(|l| l.split_whitespace().skip(2).collect::<Vec<_>>().join(" ")));
            out.push((v.to_string(), val.unwrap_or_else(|| "-".into())));
        }
        Ok(out)
    }

    fn notify() {
        use windows_sys::Win32::Networking::WinInet::*;
        // SAFETY: opzioni senza dati.
        unsafe {
            InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null(), 0);
            InternetSetOptionW(std::ptr::null(), INTERNET_OPTION_REFRESH, std::ptr::null(), 0);
        }
    }

    pub fn apply(ours: &str, _host: &str, _port: u16) -> Result<(), String> {
        let bypass = format!("{};<local>", super::BYPASS.join(";"));
        reg(&["add", KEY, "/v", "ProxyServer", "/t", "REG_SZ", "/d", ours, "/f"])?;
        reg(&["add", KEY, "/v", "ProxyOverride", "/t", "REG_SZ", "/d", &bypass, "/f"])?;
        reg(&["add", KEY, "/v", "ProxyEnable", "/t", "REG_DWORD", "/d", "1", "/f"])?;
        notify();
        Ok(())
    }

    pub fn restore(prev: &[(String, String)]) -> Result<(), String> {
        for (name, val) in prev {
            if val == "-" {
                let _ = reg(&["delete", KEY, "/v", name, "/f"]);
            } else if name == "ProxyEnable" {
                let n = u32::from_str_radix(val.trim_start_matches("0x"), 16).unwrap_or(0);
                reg(&["add", KEY, "/v", name, "/t", "REG_DWORD", "/d", &n.to_string(), "/f"])?;
            } else {
                reg(&["add", KEY, "/v", name, "/t", "REG_SZ", "/d", val, "/f"])?;
            }
        }
        if !prev.iter().any(|(n, _)| n == "ProxyEnable") {
            reg(&["add", KEY, "/v", "ProxyEnable", "/t", "REG_DWORD", "/d", "0", "/f"])?;
        }
        notify();
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    const KEYS: [(&str, &str); 6] = [
        ("org.gnome.system.proxy", "mode"),
        ("org.gnome.system.proxy", "ignore-hosts"),
        ("org.gnome.system.proxy.http", "host"),
        ("org.gnome.system.proxy.http", "port"),
        ("org.gnome.system.proxy.https", "host"),
        ("org.gnome.system.proxy.https", "port"),
    ];

    fn gs(args: &[&str]) -> Result<String, String> {
        lanusb_core::backend::run("gsettings", args).map_err(|_| {
            lanusb_core::tr!("impostazione automatica possibile solo con GNOME (gsettings): imposta a mano il proxy indicato nella pagina", "automatic setup only works with GNOME (gsettings): set the proxy shown on the page by hand").to_string()
        })
    }

    pub fn read() -> Result<Vec<(String, String)>, String> {
        KEYS.iter().map(|(s, k)| gs(&["get", s, k]).map(|v| (format!("{s} {k}"), v.trim().to_string()))).collect()
    }

    pub fn apply(_ours: &str, host: &str, port: u16) -> Result<(), String> {
        let p = port.to_string();
        let ignore = format!("[{}]", ["localhost", "127.0.0.0/8", "::1", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "*.local"].iter().map(|h| format!("'{h}'")).collect::<Vec<_>>().join(", "));
        gs(&["set", "org.gnome.system.proxy.http", "host", host])?;
        gs(&["set", "org.gnome.system.proxy.http", "port", &p])?;
        gs(&["set", "org.gnome.system.proxy.https", "host", host])?;
        gs(&["set", "org.gnome.system.proxy.https", "port", &p])?;
        gs(&["set", "org.gnome.system.proxy", "ignore-hosts", &ignore])?;
        gs(&["set", "org.gnome.system.proxy", "mode", "manual"])?;
        Ok(())
    }

    pub fn restore(prev: &[(String, String)]) -> Result<(), String> {
        for (k, v) in prev {
            let (schema, key) = k.split_once(' ').unwrap_or((k, ""));
            gs(&["set", schema, key, v])?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    fn ns(args: &[&str]) -> Result<String, String> {
        lanusb_core::backend::run("networksetup", args).map_err(|e| e.to_string())
    }

    fn services() -> Vec<String> {
        ns(&["-listallnetworkservices"]).map(|o| o.lines().skip(1).filter(|l| !l.starts_with('*')).map(str::to_string).collect()).unwrap_or_default()
    }

    pub fn read() -> Result<Vec<(String, String)>, String> {
        Ok(services().into_iter().map(|s| (s, String::new())).collect())
    }

    pub fn apply(_ours: &str, host: &str, port: u16) -> Result<(), String> {
        let p = port.to_string();
        for s in services() {
            ns(&["-setwebproxy", &s, host, &p])?;
            ns(&["-setsecurewebproxy", &s, host, &p])?;
        }
        Ok(())
    }

    pub fn restore(prev: &[(String, String)]) -> Result<(), String> {
        for (s, _) in prev {
            let _ = ns(&["-setwebproxystate", s, "off"]);
            let _ = ns(&["-setsecurewebproxystate", s, "off"]);
        }
        Ok(())
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    pub fn read() -> Result<Vec<(String, String)>, String> {
        Err(lanusb_core::tr!("non disponibile", "not available").into())
    }
    pub fn apply(_: &str, _: &str, _: u16) -> Result<(), String> {
        Err(lanusb_core::tr!("non disponibile", "not available").into())
    }
    pub fn restore(_: &[(String, String)]) -> Result<(), String> {
        Ok(())
    }
}
