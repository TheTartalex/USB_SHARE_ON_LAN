//! Reti Wi‑Fi del server: elenco, scelta e disconnessione. Windows usa le
//! API WLAN (indipendenti dalla lingua), Linux NetworkManager (`nmcli`).
//!
//! Le password non passano mai dal registro: i comandi che le contengono
//! non usano le funzioni che annotano i comandi eseguiti.

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Interface {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub ssid: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Network {
    pub ssid: String,
    /// 0–100.
    pub signal: u32,
    pub secure: bool,
    pub connected: bool,
    /// Il server la conosce già (password salvata).
    pub known: bool,
    pub interface: String,
}

pub fn interfaces() -> Result<Vec<Interface>, String> {
    imp::interfaces()
}

/// Reti visibili (con `rescan` le cerca di nuovo, qualche secondo).
pub fn networks(rescan: bool) -> Result<Vec<Network>, String> {
    let mut v = imp::networks(rescan)?;
    // Una voce per rete (la più forte), quella collegata prima.
    v.sort_by_key(|a| (!a.connected, std::cmp::Reverse(a.signal)));
    let mut seen = std::collections::HashSet::new();
    v.retain(|n| !n.ssid.is_empty() && seen.insert(n.ssid.clone()));
    Ok(v)
}

pub fn connect(ssid: &str, password: Option<&str>, interface: Option<&str>) -> Result<(), String> {
    if ssid.trim().is_empty() || ssid.len() > 32 {
        return Err(lanusb_core::tr!("nome della rete non valido", "invalid network name").into());
    }
    if let Some(p) = password {
        if !p.is_empty() && !(8..=63).contains(&p.len()) {
            return Err(lanusb_core::tr!("la password Wi‑Fi va da 8 a 63 caratteri", "the Wi‑Fi password is 8 to 63 characters").into());
        }
    }
    tracing::info!("Wi‑Fi: collegamento a «{ssid}» richiesto");
    imp::connect(ssid, password.filter(|p| !p.is_empty()), interface)
}

pub fn disconnect(interface: Option<&str>) -> Result<(), String> {
    tracing::info!("Wi‑Fi: disconnessione richiesta");
    imp::disconnect(interface)
}

/// Campi di `nmcli -t` (separati da ':', con '\:' e '\\' come escape).
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut esc = false;
    for c in line.chars() {
        if esc {
            if let Some(l) = out.last_mut() {
                l.push(c);
            }
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ':' {
            out.push(String::new());
        } else if let Some(l) = out.last_mut() {
            l.push(c);
        }
    }
    out
}

/// Profilo WLAN di Windows per una rete con password (o aperta).
pub fn windows_profile(ssid: &str, password: Option<&str>, auth: &str, cipher: &str) -> String {
    let x = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;");
    let key = match password {
        Some(p) => format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", x(p)),
        None => String::new(),
    };
    format!(
        "<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{n}</name><SSIDConfig><SSID><name>{n}</name></SSID></SSIDConfig>\
         <connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{cipher}</encryption><useOneX>false</useOneX></authEncryption>{key}</security></MSM></WLANProfile>",
        n = x(ssid)
    )
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    fn nmcli(args: &[&str], secs: u64) -> Result<String, String> {
        lanusb_core::backend::run_limited("nmcli", args, secs).map_err(|e| {
            let e = e.to_string();
            if e.contains("non trovato") || e.contains("not found") {
                lanusb_core::tr!("serve NetworkManager (nmcli) per gestire il Wi‑Fi del server", "NetworkManager (nmcli) is needed to manage the server's Wi‑Fi").to_string()
            } else {
                e
            }
        })
    }

    pub fn interfaces() -> Result<Vec<Interface>, String> {
        let out = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"], 10)?;
        Ok(out
            .lines()
            .map(split_terse)
            .filter(|f| f.len() >= 4 && f[1] == "wifi")
            .map(|f| Interface { id: f[0].clone(), name: f[0].clone(), connected: f[2].starts_with("connected") || f[2].starts_with("connesso"), ssid: Some(f[3].clone()).filter(|s| !s.is_empty() && s != "--") })
            .collect())
    }

    pub fn networks(rescan: bool) -> Result<Vec<Network>, String> {
        let known = nmcli(&["-t", "-f", "NAME,TYPE", "connection", "show"], 10).unwrap_or_default();
        let known: Vec<String> = known.lines().map(split_terse).filter(|f| f.len() >= 2 && f[1].contains("wireless")).map(|f| f[0].clone()).collect();
        let out = nmcli(&["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY,DEVICE", "device", "wifi", "list", "--rescan", if rescan { "yes" } else { "auto" }], 30)?;
        Ok(out
            .lines()
            .map(split_terse)
            .filter(|f| f.len() >= 5)
            .map(|f| Network {
                connected: f[0].trim() == "*",
                ssid: f[1].clone(),
                signal: f[2].parse().unwrap_or(0),
                secure: !f[3].trim().is_empty() && f[3].trim() != "--",
                known: known.contains(&f[1]),
                interface: f[4].clone(),
            })
            .collect())
    }

    pub fn connect(ssid: &str, password: Option<&str>, interface: Option<&str>) -> Result<(), String> {
        // Rete già nota senza password nuova: si riattiva il profilo.
        let mut args: Vec<&str> = vec!["--wait", "30", "device", "wifi", "connect", ssid];
        if let Some(p) = password {
            args.extend(["password", p]);
        }
        if let Some(i) = interface {
            args.extend(["ifname", i]);
        }
        // Comando diretto: la password non deve finire nel registro.
        let out = std::process::Command::new("nmcli").args(&args).stdin(std::process::Stdio::null()).output().map_err(|e| e.to_string())?;
        if out.status.success() {
            tracing::info!("Wi‑Fi: collegato a «{ssid}»");
            Ok(())
        } else {
            let err = lanusb_core::text::decode(&out.stderr).trim().to_string();
            let err = if err.is_empty() { lanusb_core::text::decode(&out.stdout).trim().to_string() } else { err };
            tracing::warn!("Wi‑Fi: collegamento a «{ssid}» non riuscito: {err}");
            Err(if err.to_lowercase().contains("secrets were required") || err.to_lowercase().contains("password") {
                lanusb_core::tr!("password sbagliata o mancante", "wrong or missing password").to_string()
            } else {
                err
            })
        }
    }

    pub fn disconnect(interface: Option<&str>) -> Result<(), String> {
        let ifs = interfaces()?;
        let list: Vec<String> = match interface {
            Some(i) => vec![i.to_string()],
            None => ifs.into_iter().filter(|i| i.connected).map(|i| i.id).collect(),
        };
        for i in list {
            nmcli(&["device", "disconnect", &i], 15)?;
        }
        Ok(())
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::NetworkManagement::WiFi::*;

    struct Wlan(HANDLE);

    impl Wlan {
        fn open() -> Result<Wlan, String> {
            let mut ver = 0u32;
            let mut h: HANDLE = std::ptr::null_mut();
            // SAFETY: uscite locali.
            let r = unsafe { WlanOpenHandle(2, std::ptr::null(), &mut ver, &mut h) };
            if r != 0 {
                return Err(lanusb_core::tr!(format!("servizio WLAN non disponibile (errore {r}): il server ha una scheda Wi‑Fi?"), format!("WLAN service not available (error {r}): does the server have a Wi‑Fi adapter?")));
            }
            Ok(Wlan(h))
        }

        fn interfaces(&self) -> Result<Vec<(GUID, String, bool)>, String> {
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            // SAFETY: memoria data da WLAN e liberata sotto.
            unsafe {
                let r = WlanEnumInterfaces(self.0, std::ptr::null(), &mut list);
                if r != 0 {
                    return Err(format!("WlanEnumInterfaces: {r}"));
                }
                let n = (*list).dwNumberOfItems as usize;
                let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), n);
                let out = items.iter().map(|i| (i.InterfaceGuid, wide(&i.strInterfaceDescription), i.isState == wlan_interface_state_connected)).collect();
                WlanFreeMemory(list as *const _);
                Ok(out)
            }
        }

        fn available(&self, g: &GUID) -> Result<Vec<WLAN_AVAILABLE_NETWORK>, String> {
            let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            // SAFETY: memoria data da WLAN e liberata sotto.
            unsafe {
                let r = WlanGetAvailableNetworkList(self.0, g, 0, std::ptr::null(), &mut nl);
                if r != 0 {
                    return Err(if r == 5 {
                        lanusb_core::tr!("Windows nega l'elenco delle reti: attiva «Posizione» nelle impostazioni di privacy del server", "Windows denies the network list: turn on «Location» in the server's privacy settings").into()
                    } else {
                        format!("WlanGetAvailableNetworkList: {r}")
                    });
                }
                let n = (*nl).dwNumberOfItems as usize;
                let v = std::slice::from_raw_parts((*nl).Network.as_ptr(), n).to_vec();
                WlanFreeMemory(nl as *const _);
                Ok(v)
            }
        }
    }

    impl Drop for Wlan {
        fn drop(&mut self) {
            // SAFETY: maniglia aperta da WlanOpenHandle.
            unsafe { WlanCloseHandle(self.0, std::ptr::null()) };
        }
    }

    fn wide(s: &[u16]) -> String {
        String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
    }

    fn ssid_of(n: &WLAN_AVAILABLE_NETWORK) -> String {
        let l = (n.dot11Ssid.uSSIDLength as usize).min(32);
        String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..l]).into_owned()
    }

    fn guid_str(g: &GUID) -> String {
        format!("{:08x}-{:04x}-{:04x}-{}", g.data1, g.data2, g.data3, g.data4.iter().map(|b| format!("{b:02x}")).collect::<String>())
    }

    fn pick(w: &Wlan, interface: Option<&str>) -> Result<GUID, String> {
        let ifs = w.interfaces()?;
        ifs.iter()
            .find(|(g, name, _)| interface.is_none_or(|i| guid_str(g) == i || name == i))
            .map(|(g, _, _)| *g)
            .ok_or_else(|| lanusb_core::tr!("nessuna scheda Wi‑Fi sul server", "no Wi‑Fi adapter on the server").to_string())
    }

    pub fn interfaces() -> Result<Vec<Interface>, String> {
        let w = Wlan::open()?;
        let mut out = Vec::new();
        for (g, name, connected) in w.interfaces()? {
            let ssid = w.available(&g).ok().and_then(|v| v.iter().find(|n| n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0).map(ssid_of));
            out.push(Interface { id: guid_str(&g), name, connected, ssid });
        }
        Ok(out)
    }

    pub fn networks(rescan: bool) -> Result<Vec<Network>, String> {
        let w = Wlan::open()?;
        let ifs = w.interfaces()?;
        if rescan {
            for (g, _, _) in &ifs {
                // SAFETY: interfaccia valida; nessun SSID specifico.
                unsafe { WlanScan(w.0, g, std::ptr::null(), std::ptr::null(), std::ptr::null()) };
            }
            std::thread::sleep(std::time::Duration::from_secs(4));
        }
        let mut out = Vec::new();
        for (g, _, _) in &ifs {
            for n in w.available(g)? {
                out.push(Network {
                    ssid: ssid_of(&n),
                    signal: n.wlanSignalQuality.min(100),
                    secure: n.bSecurityEnabled != 0,
                    connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                    known: n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0,
                    interface: guid_str(g),
                });
            }
        }
        Ok(out)
    }

    pub fn connect(ssid: &str, password: Option<&str>, interface: Option<&str>) -> Result<(), String> {
        let w = Wlan::open()?;
        let g = pick(&w, interface)?;
        let nets = w.available(&g)?;
        let net = nets.iter().find(|n| ssid_of(n) == ssid).ok_or_else(|| lanusb_core::tr!(format!("la rete «{ssid}» non è visibile dal server"), format!("network «{ssid}» is not visible from the server")))?;
        let has_profile = net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0 && password.is_none();
        let profile_name: Vec<u16> = if has_profile { wide(&net.strProfileName) } else { ssid.to_string() }.encode_utf16().chain(std::iter::once(0)).collect();
        if !has_profile {
            let (auth, cipher) = match (net.dot11DefaultAuthAlgorithm, net.dot11DefaultCipherAlgorithm) {
                (DOT11_AUTH_ALGO_80211_OPEN, DOT11_CIPHER_ALGO_NONE) => ("open", "none"),
                (DOT11_AUTH_ALGO_RSNA_PSK, c) => ("WPA2PSK", if c == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" }),
                (DOT11_AUTH_ALGO_WPA_PSK, c) => ("WPAPSK", if c == DOT11_CIPHER_ALGO_TKIP { "TKIP" } else { "AES" }),
                (DOT11_AUTH_ALGO_WPA3_SAE, _) => ("WPA3SAE", "AES"),
                _ => return Err(lanusb_core::tr!("tipo di protezione della rete non gestito (aziendale o WEP): collegala una volta dal server", "network security type not handled (enterprise or WEP): connect to it once from the server").into()),
            };
            if auth != "open" && password.is_none() {
                return Err(lanusb_core::tr!("questa rete chiede la password", "this network needs a password").into());
            }
            let xml: Vec<u16> = super::windows_profile(ssid, if auth == "open" { None } else { password }, auth, cipher).encode_utf16().chain(std::iter::once(0)).collect();
            let mut reason = 0u32;
            // SAFETY: stringhe terminate e valide per la chiamata.
            let r = unsafe { WlanSetProfile(w.0, &g, 0, xml.as_ptr(), std::ptr::null(), 1, std::ptr::null(), &mut reason) };
            if r != 0 {
                return Err(lanusb_core::tr!(format!("profilo Wi‑Fi non accettato da Windows (errore {r}, motivo {reason})"), format!("Wi‑Fi profile refused by Windows (error {r}, reason {reason})")));
            }
        }
        let p = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: profile_name.as_ptr(),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: dot11_BSS_type_infrastructure,
            dwFlags: 0,
        };
        // SAFETY: parametri validi per la durata della chiamata.
        let r = unsafe { WlanConnect(w.0, &g, &p, std::ptr::null()) };
        if r != 0 {
            return Err(format!("WlanConnect: {r}"));
        }
        // Si aspetta che il collegamento riesca davvero (o no).
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            if w.available(&g).ok().is_some_and(|v| v.iter().any(|n| ssid_of(n) == ssid && n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0)) {
                tracing::info!("Wi‑Fi: collegato a «{ssid}»");
                return Ok(());
            }
        }
        Err(lanusb_core::tr!("collegamento non riuscito: password sbagliata o rete troppo lontana?", "connection failed: wrong password or network too far?").into())
    }

    pub fn disconnect(interface: Option<&str>) -> Result<(), String> {
        let w = Wlan::open()?;
        let g = pick(&w, interface)?;
        // SAFETY: interfaccia valida.
        let r = unsafe { WlanDisconnect(w.0, &g, std::ptr::null()) };
        if r != 0 {
            return Err(format!("WlanDisconnect: {r}"));
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod imp {
    use super::*;
    fn no() -> String {
        lanusb_core::tr!("gestione del Wi‑Fi non ancora disponibile su questo sistema", "Wi‑Fi management not yet available on this system").into()
    }
    pub fn interfaces() -> Result<Vec<Interface>, String> {
        Err(no())
    }
    pub fn networks(_: bool) -> Result<Vec<Network>, String> {
        Err(no())
    }
    pub fn connect(_: &str, _: Option<&str>, _: Option<&str>) -> Result<(), String> {
        Err(no())
    }
    pub fn disconnect(_: Option<&str>) -> Result<(), String> {
        Err(no())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terse_fields() {
        assert_eq!(split_terse("*:Casa\\: 5G:80:WPA2:wlan0"), vec!["*", "Casa: 5G", "80", "WPA2", "wlan0"]);
        assert_eq!(split_terse(":Bar:40::wlp2s0"), vec!["", "Bar", "40", "", "wlp2s0"]);
    }

    #[test]
    fn profile_is_escaped() {
        let x = windows_profile("A&B", Some("p<ss>word"), "WPA2PSK", "AES");
        assert!(x.contains("<name>A&amp;B</name>"));
        assert!(x.contains("<keyMaterial>p&lt;ss&gt;word</keyMaterial>"));
        assert!(!windows_profile("Open", None, "open", "none").contains("sharedKey"));
    }
}
