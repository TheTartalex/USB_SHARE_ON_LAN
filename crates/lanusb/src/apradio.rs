//! La **rete Wi‑Fi dei clienti**: accende una scheda Wi‑Fi del server (interna
//! o USB) come punto di accesso e la spegne quando non serve più.
//!
//! * **Windows**: Wi‑Fi Direct in modalità compatibile, che non condivide la
//!   connessione a internet. La tiene accesa un piccolo processo di LanUSB: se
//!   il servizio di sistema non ci riesce, parte nella sessione dell'utente
//!   ([`crate::usersession`]). La password è obbligatoria.
//! * **Linux**: NetworkManager in modalità «ap», anche senza password. Quello
//!   che i telefoni mandano verso altre reti si scarta: senza quella regola la
//!   rete non si accende.

use lanusb_core::tr;
use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

/// Comando nascosto che tiene accesa la rete (solo Windows).
pub const HELPER: &str = "wifi-clienti";
/// Indirizzo del server sulla rete dei clienti (Linux).
#[cfg(target_os = "linux")]
const LINUX_IP: Ipv4Addr = Ipv4Addr::new(10, 77, 0, 1);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Network {
    pub ssid: String,
    /// Vuota = aperta a tutti (non su Windows).
    pub password: String,
    /// Scheda da usare; vuota = la sceglie il sistema.
    pub iface: String,
}

/// Su Windows la password è obbligatoria.
pub const NEEDS_PASSWORD: bool = cfg!(windows);
/// Si può scegliere la scheda.
pub const CAN_PICK: bool = cfg!(target_os = "linux");

pub fn supported() -> bool {
    cfg!(any(windows, target_os = "linux"))
}

/// Nome e password come li accettano tutti i telefoni.
pub fn check(n: &Network) -> Result<(), String> {
    if n.ssid.trim().is_empty() || n.ssid.len() > 32 || n.ssid.chars().any(char::is_control) {
        return Err(tr!("il nome della rete va da 1 a 32 caratteri", "the network name is 1 to 32 characters").into());
    }
    let p = &n.password;
    if p.is_empty() && NEEDS_PASSWORD {
        return Err(tr!("su Windows la rete deve avere una password: la mette da solo il QR", "on Windows the network needs a password: the QR code fills it in").into());
    }
    if !p.is_empty() && (!(8..=63).contains(&p.len()) || !p.bytes().all(|b| (0x20..0x7f).contains(&b))) {
        return Err(tr!("la password va da 8 a 63 caratteri, senza accenti", "the password is 8 to 63 characters, without accents").into());
    }
    Ok(())
}

/// La rete accesa: si spegne quando si lascia.
pub struct Radio(imp::Radio);

impl Radio {
    /// Accende la rete. Può volerci qualche secondo.
    pub fn start(n: &Network) -> Result<Self, String> {
        check(n)?;
        #[cfg(debug_assertions)]
        if let Some(ip) = fake() {
            return Ok(Self(imp::Radio::fake(ip)));
        }
        imp::Radio::start(n).map(Self)
    }

    /// L'indirizzo del server su questa rete, appena c'è.
    pub fn ip(&self) -> Option<Ipv4Addr> {
        self.0.ip()
    }

    /// Il motivo, se si è spenta da sola.
    pub fn broken(&mut self) -> Option<String> {
        self.0.broken()
    }
}

/// Per le prove, senza una scheda Wi‑Fi: l'indirizzo da usare.
#[cfg(debug_assertions)]
fn fake() -> Option<Ipv4Addr> {
    std::env::var("LANUSB_FAKE_HOTSPOT").ok()?.parse().ok()
}

/// Toglie quello che può essere rimasto da un arresto improvviso.
pub fn cleanup() {
    imp::cleanup();
}

/// Schede Wi‑Fi utilizzabili: nome, se sta usando già una rete.
pub fn cards() -> Vec<(String, String, bool)> {
    crate::internet::wifi::interfaces().unwrap_or_default().into_iter().map(|i| (i.id, i.name, i.connected)).collect()
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::process::{Command, Stdio};

    const NAME: &str = "lanusb-clienti";
    const TABLE: &str = "lanusb_clienti";
    /// Il DNS che NetworkManager dà ai telefoni: ogni nome porta qui.
    const DNS: &str = "/etc/NetworkManager/dnsmasq-shared.d/lanusb-clienti.conf";

    pub struct Radio {
        ip: Ipv4Addr,
        /// `None` nelle prove.
        iface: Option<String>,
        looked: std::time::Instant,
    }

    /// Senza annotare il comando nel log: può contenere la password.
    fn run(cmd: &str, args: &[&str]) -> Result<String, String> {
        let o = Command::new(cmd).args(args).stdin(Stdio::null()).env("LC_ALL", "C").output().map_err(|e| format!("{cmd}: {e}"))?;
        if o.status.success() {
            Ok(String::from_utf8_lossy(&o.stdout).into_owned())
        } else {
            let e = String::from_utf8_lossy(&o.stderr).trim().to_string();
            Err(e.lines().next().unwrap_or(cmd).to_string())
        }
    }

    fn walls(iface: &str) -> [Vec<String>; 2] {
        let v = |a: &[&str]| a.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        [v(&["FORWARD", "-i", iface, "-j", "DROP"]), v(&["FORWARD", "-o", iface, "-j", "DROP"])]
    }

    fn iptables(op: &str, iface: &str) -> Result<(), String> {
        for w in walls(iface) {
            let a: Vec<&str> = std::iter::once(op).chain(w.iter().map(String::as_str)).collect();
            run("iptables", &a)?;
        }
        Ok(())
    }

    pub(super) fn nft_table(i: &str) -> String {
        format!("table inet {TABLE} {{\n chain passaggio {{\n  type filter hook forward priority -10; policy accept;\n  iifname \"{i}\" drop\n  oifname \"{i}\" drop\n }}\n}}\n")
    }

    /// Una tabella nostra: con nftables un «drop» vale qualunque cosa dicano le altre.
    fn nft(iface: &str) -> Result<(), String> {
        let q = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).collect::<String>();
        let i = q(iface);
        let _ = run("nft", &["delete", "table", "inet", TABLE]);
        run("nft", &[&nft_table(&i)]).map(drop)
    }

    /// Dalla rete dei clienti non si passa verso nessun'altra.
    fn wall_up(iface: &str) -> Result<(), String> {
        nft(iface).or_else(|a| {
            let _ = iptables("-D", iface);
            iptables("-I", iface).map_err(|b| format!("{a}; {b}"))
        })
    }

    fn wall_down(iface: &str) {
        let _ = run("nft", &["delete", "table", "inet", TABLE]);
        let _ = iptables("-D", iface);
    }

    impl Radio {
        #[cfg(debug_assertions)]
        pub fn fake(ip: Ipv4Addr) -> Self {
            Self { ip, iface: None, looked: std::time::Instant::now() }
        }

        pub fn start(n: &Network) -> Result<Self, String> {
            cleanup();
            let cards = cards();
            // Meglio una scheda libera: quella collegata porterebbe via la rete al server.
            let iface = if n.iface.is_empty() { cards.iter().find(|c| !c.2).or(cards.first()) } else { cards.iter().find(|c| c.0 == n.iface) };
            let iface = iface.map(|c| c.0.clone()).ok_or(tr!("nessuna scheda Wi‑Fi trovata su questo PC", "no Wi‑Fi adapter found on this PC"))?;
            if let Some(d) = std::path::Path::new(DNS).parent() {
                let _ = std::fs::create_dir_all(d);
            }
            std::fs::write(DNS, format!("# LanUSB: rete dei clienti\naddress=/#/{LINUX_IP}\n")).map_err(|e| format!("{DNS}: {e}"))?;
            let me = Self { ip: LINUX_IP, iface: Some(iface.clone()), looked: std::time::Instant::now() };
            // Prima il muro, poi la rete: nessun telefono passa nel frattempo.
            wall_up(&iface).map_err(|e| tr!(format!("non riesco a chiudere il passaggio verso internet (serve nftables o iptables): {e}"), format!("cannot close the way to the internet (nftables or iptables is needed): {e}")))?;
            let addr = format!("{LINUX_IP}/24");
            let mut a = vec!["connection", "add", "type", "wifi", "ifname", &iface, "con-name", NAME, "autoconnect", "no", "ssid", &n.ssid, "802-11-wireless.mode", "ap", "802-11-wireless.band", "bg", "ipv4.method", "shared", "ipv4.addresses", &addr, "ipv6.method", "disabled"];
            if !n.password.is_empty() {
                a.extend(["wifi-sec.key-mgmt", "wpa-psk", "wifi-sec.psk", &n.password]);
            }
            let ap = |e: String| tr!(format!("la scheda Wi‑Fi {iface} non accetta di fare da rete per i telefoni: {e}"), format!("the Wi‑Fi adapter {iface} cannot act as a network for phones: {e}"));
            run("nmcli", &a).map_err(ap)?;
            run("nmcli", &["--wait", "25", "connection", "up", NAME]).map_err(ap)?;
            // NetworkManager aggiunge i suoi permessi in cima: il muro torna primo.
            wall_up(&iface)?;
            Ok(me)
        }

        pub fn ip(&self) -> Option<Ipv4Addr> {
            Some(self.ip)
        }

        pub fn broken(&mut self) -> Option<String> {
            if self.iface.is_none() || self.looked.elapsed().as_secs() < 10 {
                return None;
            }
            self.looked = std::time::Instant::now();
            let on = run("nmcli", &["-t", "-f", "NAME", "connection", "show", "--active"]).is_ok_and(|o| o.lines().any(|l| l == NAME));
            (!on).then(|| tr!("la rete dei clienti si è spenta", "the customer network went off").to_string())
        }
    }

    impl Drop for Radio {
        fn drop(&mut self) {
            if let Some(i) = &self.iface {
                let _ = run("nmcli", &["connection", "delete", NAME]);
                wall_down(i);
                let _ = std::fs::remove_file(DNS);
            }
        }
    }

    pub fn cleanup() {
        if !std::path::Path::new(DNS).exists() {
            return;
        }
        let _ = run("nmcli", &["connection", "delete", NAME]);
        for c in cards() {
            wall_down(&c.0);
        }
        let _ = std::fs::remove_file(DNS);
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::io::BufRead;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant};

    /// Indirizzo che Windows dà a chi fa da punto di accesso.
    const USUAL: Ipv4Addr = Ipv4Addr::new(192, 168, 137, 1);

    pub struct Radio {
        child: Option<Child>,
        lines: Option<Receiver<String>>,
        before: Vec<Ipv4Addr>,
        #[cfg(debug_assertions)]
        fake: Option<Ipv4Addr>,
    }

    fn ips() -> Vec<Ipv4Addr> {
        crate::portal::tls::lan_ips()
            .into_iter()
            .filter_map(|i| match i {
                std::net::IpAddr::V4(v) => Some(v),
                std::net::IpAddr::V6(_) => None,
            })
            .collect()
    }

    fn launch(exe: std::path::PathBuf, args: Vec<String>) -> Result<(Child, Receiver<String>), String> {
        let mut c = Command::new(exe).args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(0x0800_0000).spawn().map_err(|e| e.to_string())?;
        let out = c.stdout.take().ok_or("stdout")?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    return;
                }
            }
        });
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(l) if l == "on" => return Ok((c, rx)),
                Ok(l) => {
                    if let Some(e) = l.strip_prefix("error ") {
                        let _ = c.kill();
                        let _ = c.wait();
                        return Err(e.into());
                    }
                }
                Err(e) => {
                    let _ = c.kill();
                    let _ = c.wait();
                    return Err(if e == RecvTimeoutError::Timeout { tr!("Windows non risponde", "Windows does not answer").into() } else { tr!("l'aiutante si è chiuso", "the helper closed").to_string() });
                }
            }
        }
    }

    impl Radio {
        #[cfg(debug_assertions)]
        pub fn fake(ip: Ipv4Addr) -> Self {
            Self { child: None, lines: None, before: vec![], fake: Some(ip) }
        }

        pub fn start(n: &Network) -> Result<Self, String> {
            let before = ips();
            let me = |child, lines| Self {
                child,
                lines,
                before: before.clone(),
                #[cfg(debug_assertions)]
                fake: None,
            };
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let args = vec![HELPER.to_string(), n.ssid.clone(), n.password.clone()];
            let tied = [args.clone(), vec!["--tied".into()]].concat();
            let first = match launch(exe.clone(), tied) {
                Ok((c, l)) => return Ok(me(Some(c), Some(l))),
                Err(e) => e,
            };
            // Il servizio di sistema non ci riesce: nella sessione dell'utente.
            let error = match crate::usersession::wrap(&exe, &args).map(|(exe, args)| launch(exe, args)) {
                Some(Ok((c, l))) => return Ok(me(Some(c), Some(l))),
                Some(Err(e)) if e != first => format!("{e} · {first}"),
                _ => first,
            };
            // Hotspot mobile di Windows già acceso da qualcuno: si usa quello.
            if before.contains(&USUAL) && ips().contains(&USUAL) {
                tracing::info!("rete dei clienti: uso l'hotspot di Windows già acceso ({error})");
                return Ok(me(None, None));
            }
            Err(error)
        }

        pub fn ip(&self) -> Option<Ipv4Addr> {
            #[cfg(debug_assertions)]
            if self.fake.is_some() {
                return self.fake;
            }
            let now = ips();
            now.iter().find(|i| **i == USUAL).or_else(|| now.iter().find(|i| i.is_private() && !self.before.contains(i))).copied()
        }

        pub fn broken(&mut self) -> Option<String> {
            let gone = tr!("la rete dei clienti si è spenta", "the customer network went off").to_string();
            #[cfg(debug_assertions)]
            if self.fake.is_some() {
                return None;
            }
            let Some(c) = &mut self.child else { return (!ips().contains(&USUAL)).then_some(gone) };
            if let Some(e) = self.lines.as_ref().and_then(|l| l.try_iter().filter_map(|l| l.strip_prefix("error ").map(str::to_string)).last()) {
                return Some(e);
            }
            (!matches!(c.try_wait(), Ok(None))).then_some(gone)
        }
    }

    impl Drop for Radio {
        fn drop(&mut self) {
            if let Some(c) = &mut self.child {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    pub fn cleanup() {}

    /// Il processo che tiene accesa la rete: scrive «on», poi resta.
    pub fn helper(ssid: &str, password: &str, tied: bool) -> i32 {
        use std::sync::{Arc, Mutex};
        use windows::core::HSTRING;
        use windows::Devices::WiFiDirect::*;
        use windows::Foundation::TypedEventHandler;
        use windows::Security::Credentials::PasswordCredential;

        let why = |e: WiFiDirectError| match e {
            WiFiDirectError::RadioNotAvailable => tr!("il Wi‑Fi è spento o la scheda non può fare da rete per i telefoni", "Wi‑Fi is off or the adapter cannot act as a network for phones").to_string(),
            WiFiDirectError::ResourceInUse => tr!("la scheda Wi‑Fi è occupata da un altro programma", "the Wi‑Fi adapter is in use by another program").to_string(),
            e => format!("Wi‑Fi Direct {}", e.0),
        };
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
        // Chi si collega: finché si tengono, restano collegati.
        let guests: Arc<Mutex<Vec<WiFiDirectDevice>>> = Arc::default();
        let start = || -> windows::core::Result<(WiFiDirectAdvertisementPublisher, WiFiDirectConnectionListener)> {
            let listener = WiFiDirectConnectionListener::new()?;
            let g = guests.clone();
            listener.ConnectionRequested(&TypedEventHandler::new(move |_, a: &Option<WiFiDirectConnectionRequestedEventArgs>| {
                if let Some(a) = a {
                    let id = a.GetConnectionRequest()?.DeviceInformation()?.Id()?;
                    let g = g.clone();
                    // Non si può aspettare dentro l'avviso.
                    std::thread::spawn(move || {
                        if let Ok(d) = WiFiDirectDevice::FromIdAsync(&id).and_then(|o| o.get()) {
                            let mut g = g.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                            g.retain(|d| d.ConnectionStatus().is_ok_and(|s| s == WiFiDirectConnectionStatus::Connected));
                            g.push(d);
                        }
                    });
                }
                Ok(())
            }))?;
            let p = WiFiDirectAdvertisementPublisher::new()?;
            let a = p.Advertisement()?;
            a.SetIsAutonomousGroupOwnerEnabled(true)?;
            let l = a.LegacySettings()?;
            l.SetIsEnabled(true)?;
            l.SetSsid(&HSTRING::from(ssid))?;
            let c = PasswordCredential::new()?;
            c.SetPassword(&HSTRING::from(password))?;
            l.SetPassphrase(&c)?;
            let tx = tx.clone();
            p.StatusChanged(&TypedEventHandler::new(move |_, a: &Option<WiFiDirectAdvertisementPublisherStatusChangedEventArgs>| {
                if let Some(a) = a {
                    match a.Status()? {
                        WiFiDirectAdvertisementPublisherStatus::Started => drop(tx.send(Ok(()))),
                        WiFiDirectAdvertisementPublisherStatus::Aborted => drop(tx.send(Err(why(a.Error()?)))),
                        WiFiDirectAdvertisementPublisherStatus::Stopped => drop(tx.send(Err(tr!("Windows ha spento la rete", "Windows turned the network off").into()))),
                        _ => {}
                    }
                }
                Ok(())
            }))?;
            p.Start()?;
            Ok((p, listener))
        };
        let say = |s: &str| {
            use std::io::Write;
            let mut o = std::io::stdout();
            writeln!(o, "{s}").and_then(|()| o.flush()).is_ok()
        };
        let keep = match start() {
            Ok(k) => k,
            Err(e) => {
                say(&format!("error {}", told(&e.message(), e.code().0)));
                return 1;
            }
        };
        if tied {
            // Chi ci ha avviati non c'è più: si spegne.
            std::thread::spawn(|| {
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
                std::process::exit(0);
            });
        }
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) if !say("on") => break,
                Ok(Err(e)) => {
                    say(&format!("error {e}"));
                    return 1;
                }
                // Anche senza novità: se nessuno legge più, si chiude.
                Err(RecvTimeoutError::Timeout) if !say("-") => break,
                Err(RecvTimeoutError::Disconnected) => break,
                _ => {}
            }
        }
        let _ = keep.0.Stop();
        0
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    use super::*;
    pub struct Radio(#[allow(dead_code)] Ipv4Addr);
    impl Radio {
        #[cfg(debug_assertions)]
        pub fn fake(ip: Ipv4Addr) -> Self {
            Self(ip)
        }
        pub fn start(_: &Network) -> Result<Self, String> {
            Err(tr!("su Mac non è disponibile", "not available on Mac").into())
        }
        pub fn ip(&self) -> Option<Ipv4Addr> {
            Some(self.0)
        }
        pub fn broken(&mut self) -> Option<String> {
            None
        }
    }
    pub fn cleanup() {}
}

/// Da chiamare all'inizio di `main`: vedi [`HELPER`].
/// Il motivo di Windows su una riga, sempre con il codice: a volte il testo è vuoto.
#[cfg_attr(not(windows), allow(dead_code))]
fn told(text: &str, code: i32) -> String {
    let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let t = if t.is_empty() { tr!("Windows non può accendere una rete Wi‑Fi su questo PC", "Windows cannot turn on a Wi‑Fi network on this PC").to_string() } else { t };
    format!("{t} (0x{code:08X})")
}

pub fn run_if_asked() {
    #[cfg(windows)]
    {
        let a: Vec<String> = std::env::args().skip(1).collect();
        if a.len() >= 3 && a[0] == HELPER {
            std::process::exit(imp::helper(&a[1], &a[2], a.get(3).is_some_and(|x| x == "--tied")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La regola deve piacere a `nft`, altrimenti la rete non si accende.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_wall_is_valid() {
        let t = imp::nft_table("wlan0");
        assert!(t.contains("iifname \"wlan0\" drop") && t.contains("oifname \"wlan0\" drop"));
        match std::process::Command::new("nft").args(["--check", &t]).output() {
            Ok(o) => {
                let e = String::from_utf8_lossy(&o.stderr);
                assert!(o.status.success() || !e.contains("syntax error"), "{e}");
            }
            Err(_) => println!("nft non c'è: regola non provata"),
        }
    }

    #[test]
    fn a_reason_is_never_empty() {
        assert!(told(" \r\n", 0x8004_0154_u32 as i32).ends_with("(0x80040154)") && told("", 0).len() > 20);
        assert_eq!(told("Accesso\r\nnegato.\r\n", 0x8007_0005_u32 as i32), "Accesso negato. (0x80070005)");
    }

    #[test]
    fn names_and_passwords() {
        let n = |s: &str, p: &str| check(&Network { ssid: s.into(), password: p.into(), iface: String::new() });
        assert!(n("Foto Rossi", "fotofoto").is_ok());
        assert_eq!(n("Foto Rossi", "").is_ok(), !NEEDS_PASSWORD);
        assert!(n("", "fotofoto").is_err() && n("Foto", "corta").is_err() && n("Foto", "perché-no").is_err());
        assert!(n(&"x".repeat(33), "fotofoto").is_err());
    }
}
