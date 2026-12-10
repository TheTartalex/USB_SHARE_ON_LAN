//! Code di stampa del sistema: stato e pausa/ripresa.
//!
//! Servono alAutoShare delle stampanti: lo stato "lavoro in
//! corso" alimenta l'arbitro, e la pausa permette il prestito in USB fisico
//! (manutenzione DNP / Epson) senza conflitti con le stampe in arrivo.
//!
//! * Windows: spooler; i lavori si contano con la chiamata di sistema
//!   (ogni 2 secondi, senza avviare PowerShell), pausa e ripresa via PowerShell.
//! * Linux / Debian 13: CUPS (`lpstat`, `cupsdisable`, `cupsenable`).
//!   `cupsdisable` ferma la stampa ma la coda continua ad accettare lavori.

use crate::backend::{run, Result};

pub trait PrintSpooler: Send + Sync {
    /// Lavori presenti nella coda (in stampa o in attesa).
    fn job_count(&self, queue: &str) -> Result<usize>;
    fn pause(&self, queue: &str) -> Result<()>;
    fn resume(&self, queue: &str) -> Result<()>;
    /// Code di stampa disponibili (per le impostazioni del dispositivo).
    fn queues(&self) -> Result<Vec<String>>;
    /// Code con driver, porta e dispositivo collegato, per trovare da sole
    /// la coda di una stampante USB ([`find_queue`]).
    fn queue_details(&self) -> Result<Vec<QueueInfo>> {
        Ok(self.queues()?.into_iter().map(|name| QueueInfo { name, ..Default::default() }).collect())
    }
}

/// Una coda di stampa e quello che il sistema dice del suo collegamento.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueInfo {
    pub name: String,
    pub driver: String,
    /// Windows: porta (es. "USB001"); CUPS: vuoto.
    pub port: String,
    /// Windows: interfaccia USB della porta (contiene `VID_xxxx&PID_xxxx` e il
    /// numero di serie); CUPS: indirizzo del dispositivo (`usb://…?serial=…`).
    pub device: String,
}

impl QueueInfo {
    fn is_usb(&self) -> bool {
        self.port.to_ascii_uppercase().starts_with("USB") || self.device.to_ascii_lowercase().starts_with("usb")
    }
}

fn alnum_lower(s: &str) -> String {
    s.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Coda di stampa del sistema per una stampante USB, se si capisce con
/// sicurezza: prima dal dispositivo collegato alla porta (VID/PID e numero di
/// serie), poi dal modello nel nome della coda o del driver (es. «DS620»).
pub fn find_queue(queues: &[QueueInfo], vid: Option<u16>, pid: Option<u16>, serial: Option<&str>, description: &str) -> Option<String> {
    let serial = serial.map(str::trim).filter(|s| s.len() >= 4).map(str::to_ascii_lowercase);
    let has_serial = |q: &QueueInfo| serial.as_ref().is_some_and(|s| q.device.to_ascii_lowercase().contains(s.as_str()));
    // 1. Stesso VID/PID (Windows); a parità vince lo stesso numero di serie.
    if let (Some(v), Some(p)) = (vid, pid) {
        let id = format!("vid_{v:04x}&pid_{p:04x}");
        let same: Vec<&QueueInfo> = queues.iter().filter(|q| q.device.to_ascii_lowercase().contains(&id)).collect();
        if let Some(q) = same.iter().find(|q| has_serial(q)).or(same.first()) {
            return Some(q.name.clone());
        }
    }
    // 2. Stesso numero di serie (CUPS: usb://Marca/Modello?serial=…).
    if let Some(q) = queues.iter().find(|q| has_serial(q)) {
        return Some(q.name.clone());
    }
    // 3. Modello: parole con lettere e cifre o solo cifre lunghe (DS620, 2850).
    let tokens: Vec<String> = description
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| t.len() >= 3 && t.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return None;
    }
    let hits = |q: &QueueInfo| {
        let hay = alnum_lower(&format!("{} {} {}", q.name, q.driver, q.device));
        tokens.iter().filter(|t| hay.contains(t.as_str())).count()
    };
    let mut best: Vec<(&QueueInfo, usize)> = queues.iter().map(|q| (q, hits(q))).filter(|(_, n)| *n > 0).collect();
    // Prima le code su porta USB, poi quelle con più parole in comune.
    best.sort_by_key(|(q, n)| (std::cmp::Reverse(q.is_usb()), std::cmp::Reverse(*n)));
    match best.as_slice() {
        [] => None,
        [(q, _)] => Some(q.name.clone()),
        [(a, na), (b, nb), ..] => (a.is_usb() != b.is_usb() || na != nb).then(|| a.name.clone()),
    }
}

/// Spooler del sistema operativo corrente.
pub fn system_spooler() -> Box<dyn PrintSpooler> {
    if cfg!(windows) {
        Box::new(WindowsSpooler)
    } else {
        Box::new(CupsSpooler)
    }
}

pub struct WindowsSpooler;

/// Stringa PowerShell tra apici singoli (l'apice si raddoppia).
fn ps_quote(s: &str) -> String {
    crate::text::ps_quote(s)
}

fn powershell(script: &str) -> Result<String> {
    run("powershell.exe", &["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script])
}

/// Lavori in coda con OpenPrinter/EnumJobs: niente processi da avviare.
#[cfg(windows)]
fn native_job_count(queue: &str) -> Option<usize> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Graphics::Printing::{ClosePrinter, EnumJobsW, OpenPrinterW};
    let name: Vec<u16> = queue.encode_utf16().chain(std::iter::once(0)).collect();
    let mut h: HANDLE = std::ptr::null_mut();
    // SAFETY: nome terminato da zero, h valido finché non si chiude.
    if unsafe { OpenPrinterW(name.as_ptr(), &mut h, std::ptr::null()) } == 0 {
        return None;
    }
    let (mut need, mut n) = (0u32, 0u32);
    // Prima chiamata senza memoria: dice quanta ne serve (0 = coda vuota).
    let ok = unsafe { EnumJobsW(h, 0, u32::MAX, 1, std::ptr::null_mut(), 0, &mut need, &mut n) } != 0;
    let count = if ok || need == 0 {
        Some(n as usize)
    } else {
        let mut buf = vec![0u8; need as usize + 1024];
        let ok = unsafe { EnumJobsW(h, 0, u32::MAX, 1, buf.as_mut_ptr(), buf.len() as u32, &mut need, &mut n) } != 0;
        ok.then_some(n as usize)
    };
    unsafe { ClosePrinter(h) };
    count
}

/// Nomi delle code con EnumPrintersW (locali e collegate), senza PowerShell.
#[cfg(windows)]
fn native_queues() -> Option<Vec<String>> {
    use windows_sys::Win32::Graphics::Printing::{EnumPrintersW, PRINTER_ENUM_CONNECTIONS, PRINTER_ENUM_LOCAL, PRINTER_INFO_4W};
    let flags = PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS;
    let (mut need, mut n) = (0u32, 0u32);
    // SAFETY: prima chiamata senza memoria, solo per sapere quanta ne serve.
    unsafe { EnumPrintersW(flags, std::ptr::null(), 4, std::ptr::null_mut(), 0, &mut need, &mut n) };
    if need == 0 {
        return Some(Vec::new());
    }
    // Memoria allineata per le strutture PRINTER_INFO_4W.
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    // SAFETY: buf ha almeno `need` byte; il sistema scrive n strutture all'inizio.
    if unsafe { EnumPrintersW(flags, std::ptr::null(), 4, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut need, &mut n) } == 0 {
        return None;
    }
    // SAFETY: n strutture valide all'inizio di buf, con stringhe dentro buf.
    let infos = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<PRINTER_INFO_4W>(), n as usize) };
    Some(
        infos
            .iter()
            .filter(|i| !i.pPrinterName.is_null())
            .map(|i| {
                let mut len = 0;
                // SAFETY: stringa terminata da zero scritta dal sistema.
                while unsafe { *i.pPrinterName.add(len) } != 0 {
                    len += 1;
                }
                String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(i.pPrinterName, len) })
            })
            .collect(),
    )
}

impl PrintSpooler for WindowsSpooler {
    fn job_count(&self, queue: &str) -> Result<usize> {
        #[cfg(windows)]
        if let Some(n) = native_job_count(queue) {
            return Ok(n);
        }
        let out = powershell(&format!("@(Get-PrintJob -PrinterName {}).Count", ps_quote(queue)))?;
        Ok(out.trim().parse().unwrap_or(0))
    }

    fn pause(&self, queue: &str) -> Result<()> {
        powershell(&format!(
            "Get-CimInstance Win32_Printer | Where-Object Name -eq {} | Invoke-CimMethod -MethodName Pause | Out-Null",
            ps_quote(queue)
        ))
        .map(drop)
    }

    fn resume(&self, queue: &str) -> Result<()> {
        powershell(&format!(
            "Get-CimInstance Win32_Printer | Where-Object Name -eq {} | Invoke-CimMethod -MethodName Resume | Out-Null",
            ps_quote(queue)
        ))
        .map(drop)
    }

    fn queues(&self) -> Result<Vec<String>> {
        #[cfg(windows)]
        if let Some(q) = native_queues() {
            return Ok(q);
        }
        let out = powershell("Get-Printer | ForEach-Object { $_.Name }")?;
        Ok(out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
    }

    fn queue_details(&self) -> Result<Vec<QueueInfo>> {
        Ok(parse_tab_queues(&powershell(WINDOWS_QUEUE_DETAILS)?))
    }
}

/// Code con porta, driver e, per le porte USBnnn, l'interfaccia USB collegata
/// (dal registro di usbprint: «Base Name» + «Port Number» → USB001).
const WINDOWS_QUEUE_DETAILS: &str = r#"$m=@{}
Get-ChildItem 'HKLM:\SYSTEM\CurrentControlSet\Control\DeviceClasses\{28d78fad-5a12-11d1-ae5b-0000f803a8c2}' -ErrorAction SilentlyContinue | ForEach-Object {
  $p = Get-ItemProperty -LiteralPath ($_.PSPath + '\#\Device Parameters') -ErrorAction SilentlyContinue
  if ($p -and $null -ne $p.'Port Number') { $m[('{0}{1:D3}' -f $p.'Base Name', [int]$p.'Port Number')] = $_.PSChildName }
}
Get-Printer | ForEach-Object { "{0}`t{1}`t{2}`t{3}" -f $_.Name, $_.DriverName, $_.PortName, $m[[string]$_.PortName] }"#;

/// Righe «nome<TAB>driver<TAB>porta<TAB>dispositivo».
fn parse_tab_queues(out: &str) -> Vec<QueueInfo> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.trim_end_matches('\r').split('\t').map(str::trim);
            let name = f.next().filter(|n| !n.is_empty())?.to_string();
            let (driver, port, device) = (f.next().unwrap_or_default().into(), f.next().unwrap_or_default().into(), f.next().unwrap_or_default().into());
            Some(QueueInfo { name, driver, port, device })
        })
        .collect()
}

pub struct CupsSpooler;

impl PrintSpooler for CupsSpooler {
    fn job_count(&self, queue: &str) -> Result<usize> {
        Ok(run("lpstat", &["-o", queue])?.lines().filter(|l| !l.trim().is_empty()).count())
    }

    fn pause(&self, queue: &str) -> Result<()> {
        run("cupsdisable", &[queue]).map(drop)
    }

    fn resume(&self, queue: &str) -> Result<()> {
        run("cupsenable", &[queue]).map(drop)
    }

    fn queues(&self) -> Result<Vec<String>> {
        Ok(parse_lpstat_queues(&run("lpstat", &["-e"])?))
    }

    fn queue_details(&self) -> Result<Vec<QueueInfo>> {
        Ok(parse_lpstat_devices(&run("lpstat", &["-v"])?))
    }
}

/// `lpstat -v`: «device for NOME: usb://Marca/Modello?serial=…» (in italiano
/// «dispositivo per NOME: …»: si saltano le prime due parole).
fn parse_lpstat_devices(out: &str) -> Vec<QueueInfo> {
    out.lines()
        .filter_map(|l| {
            let rest = l.trim().split_once(' ').map(|x| x.1)?.split_once(' ').map(|x| x.1)?;
            let (name, uri) = rest.split_once(": ")?;
            let uri = uri.trim();
            Some(QueueInfo { name: name.trim().to_string(), device: percent_decode(uri), ..Default::default() })
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_lpstat_queues(out: &str) -> Vec<String> {
    out.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Stato di una coda di Windows (GetPrinterW, livello 2) in stile IPP, con
/// l'indirizzo della stampante se la porta è una porta TCP/IP standard.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueueState {
    /// idle, processing, stopped.
    pub state: Option<String>,
    /// Motivi IPP: media-empty-error, marker-supply-low-warning, offline...
    pub reasons: Vec<String>,
    /// Stampante di rete: nome o indirizzo IP (per chiederle i livelli in IPP).
    pub network_host: Option<String>,
}

/// Bit di stato delle code di Windows (winspool.h) → stato e motivi IPP.
pub fn windows_status_reasons(status: u32) -> (Option<String>, Vec<String>) {
    const PAUSED: u32 = 0x1;
    const ERROR: u32 = 0x2;
    const PAPER_JAM: u32 = 0x8;
    const PAPER_OUT: u32 = 0x10;
    const PAPER_PROBLEM: u32 = 0x40;
    const OFFLINE: u32 = 0x80;
    const BUSY: u32 = 0x200;
    const PRINTING: u32 = 0x400;
    const OUTPUT_BIN_FULL: u32 = 0x800;
    const NOT_AVAILABLE: u32 = 0x1000;
    const PROCESSING: u32 = 0x4000;
    const TONER_LOW: u32 = 0x20000;
    const NO_TONER: u32 = 0x40000;
    const USER_INTERVENTION: u32 = 0x100000;
    const DOOR_OPEN: u32 = 0x400000;
    let map = [
        (PAPER_OUT, "media-empty-error"),
        (PAPER_JAM, "media-jam-error"),
        (PAPER_PROBLEM, "media-needed-warning"),
        (NO_TONER, "marker-supply-empty-error"),
        (TONER_LOW, "marker-supply-low-warning"),
        (DOOR_OPEN, "door-open-error"),
        (OUTPUT_BIN_FULL, "output-area-full-warning"),
        (OFFLINE | NOT_AVAILABLE, "offline"),
        (USER_INTERVENTION, "other-warning"),
        (PAUSED, "paused"),
    ];
    let reasons = map.iter().filter(|(bit, _)| status & bit != 0).map(|(_, r)| r.to_string()).collect();
    let state = if status & (ERROR | PAUSED | OFFLINE | NOT_AVAILABLE | PAPER_OUT | PAPER_JAM | NO_TONER | DOOR_OPEN) != 0 {
        "stopped"
    } else if status & (PRINTING | PROCESSING | BUSY) != 0 {
        "processing"
    } else {
        "idle"
    };
    (Some(state.into()), reasons)
}

/// Stato della coda di Windows `queue` (None altrove o se la coda non c'è).
pub fn windows_queue_state(queue: &str) -> Option<QueueState> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::Graphics::Printing::{ClosePrinter, GetPrinterW, OpenPrinterW, PRINTER_INFO_2W};
        let name: Vec<u16> = queue.encode_utf16().chain(std::iter::once(0)).collect();
        let mut h: HANDLE = std::ptr::null_mut();
        // SAFETY: nome terminato da zero; h valido fino a ClosePrinter.
        if unsafe { OpenPrinterW(name.as_ptr(), &mut h, std::ptr::null()) } == 0 {
            return None;
        }
        let mut need = 0u32;
        unsafe { GetPrinterW(h, 2, std::ptr::null_mut(), 0, &mut need) };
        let mut buf = vec![0u64; (need as usize).div_ceil(8).max(1)];
        // SAFETY: buf ha almeno `need` byte, allineati per PRINTER_INFO_2W.
        let ok = need > 0 && unsafe { GetPrinterW(h, 2, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut need) } != 0;
        let out = ok.then(|| {
            // SAFETY: il sistema ha scritto una PRINTER_INFO_2W all'inizio di buf.
            let info = unsafe { &*buf.as_ptr().cast::<PRINTER_INFO_2W>() };
            let port = wide(info.pPortName);
            let (state, reasons) = windows_status_reasons(info.Status);
            QueueState { state, reasons, network_host: tcp_port_host(&port) }
        });
        unsafe { ClosePrinter(h) };
        out
    }
    #[cfg(not(windows))]
    {
        let _ = queue;
        None
    }
}

#[cfg(windows)]
fn wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: stringa terminata da zero scritta dal sistema.
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p, len) })
}

/// Indirizzo di una porta «TCP/IP standard» di Windows, dal registro.
#[cfg(windows)]
fn tcp_port_host(port: &str) -> Option<String> {
    use winreg::{enums::HKEY_LOCAL_MACHINE, RegKey};
    if port.is_empty() || port.contains('\\') {
        return None;
    }
    let k = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(format!(r"SYSTEM\CurrentControlSet\Control\Print\Monitors\Standard TCP/IP Port\Ports\{port}")).ok()?;
    ["HostName", "IPAddress"].iter().filter_map(|v| k.get_value::<String, _>(v).ok()).map(|h| h.trim().to_string()).find(|h| !h.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_status_bits() {
        assert_eq!(windows_status_reasons(0), (Some("idle".into()), vec![]));
        assert_eq!(windows_status_reasons(0x400), (Some("processing".into()), vec![]));
        let (st, r) = windows_status_reasons(0x10 | 0x20000);
        assert_eq!(st.as_deref(), Some("stopped"));
        assert_eq!(r, ["media-empty-error", "marker-supply-low-warning"]);
        assert_eq!(windows_status_reasons(0x1000).1, ["offline"]);
    }

    fn q(name: &str, driver: &str, port: &str, device: &str) -> QueueInfo {
        QueueInfo { name: name.into(), driver: driver.into(), port: port.into(), device: device.into() }
    }

    #[test]
    fn windows_queue_from_usb_port() {
        let out = "Microsoft Print to PDF\tMicrosoft Print To PDF\tPORTPROMPT:\t\r\n\
                   DS620\tDP-DS620\tUSB001\t##?#USB#VID_1452&PID_9001#DS6B12345#{28d78fad-5a12-11d1-ae5b-0000f803a8c2}\r\n\
                   EPSON ET-2850 Series\tEPSON ET-2850 Series\tWSD-1234\t\r\n";
        let qs = parse_tab_queues(out);
        assert_eq!(qs.len(), 3);
        assert_eq!(qs[1].port, "USB001");
        // Dal dispositivo sulla porta, anche se il nome non dice nulla.
        assert_eq!(find_queue(&qs, Some(0x1452), Some(0x9001), None, "Stampante fotografica").as_deref(), Some("DS620"));
        // Dal modello nel nome.
        assert_eq!(find_queue(&qs, None, None, None, "DNP DS620").as_deref(), Some("DS620"));
        assert_eq!(find_queue(&qs, Some(0x04b8), Some(0x1186), None, "EPSON ET-2850 Series").as_deref(), Some("EPSON ET-2850 Series"));
        // Nessun indizio: meglio nessuna coda che quella sbagliata.
        assert_eq!(find_queue(&qs, Some(0x1111), Some(0x2222), None, "Stampante"), None);
    }

    #[test]
    fn same_model_twice_uses_serial() {
        let qs = vec![
            q("DS620", "DP-DS620", "USB001", "##?#USB#VID_1452&PID_9001#AAAA1111#{x}"),
            q("DS620 (copia 1)", "DP-DS620", "USB002", "##?#USB#VID_1452&PID_9001#BBBB2222#{x}"),
        ];
        assert_eq!(find_queue(&qs, Some(0x1452), Some(0x9001), Some("BBBB2222"), "DNP DS620").as_deref(), Some("DS620 (copia 1)"));
        // Due code uguali per nome e senza porta: ambiguo.
        let amb = vec![q("DS620_a", "", "", ""), q("DS620_b", "", "", "")];
        assert_eq!(find_queue(&amb, None, None, None, "DNP DS620"), None);
    }

    #[test]
    fn cups_queue_from_device_uri() {
        let out = "device for DS620: usb://Dai%20Nippon%20Printing/DS620?serial=DS6B12345\n\
                   device for PDF: cups-pdf:/\n\
                   dispositivo per Ufficio: ipp://192.168.1.20/ipp/print\n";
        let qs = parse_lpstat_devices(out);
        assert_eq!(qs.iter().map(|q| q.name.as_str()).collect::<Vec<_>>(), ["DS620", "PDF", "Ufficio"]);
        assert_eq!(qs[0].device, "usb://Dai Nippon Printing/DS620?serial=DS6B12345");
        assert_eq!(find_queue(&qs, Some(0x1452), Some(0x9001), Some("DS6B12345"), "x").as_deref(), Some("DS620"));
        assert_eq!(find_queue(&qs, None, None, None, "DNP DS620").as_deref(), Some("DS620"));
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%C3%A8%zz"), "è%zz");
    }

    /// Conteggio con la chiamata di sistema (gira sulle macchine Windows della CI).
    #[cfg(windows)]
    #[test]
    fn native_count() {
        assert_eq!(native_job_count("LanUSB coda che non esiste"), None);
        let all = native_queues().expect("elenco code");
        eprintln!("code: {all:?}");
        let pdf = native_job_count("Microsoft Print to PDF");
        eprintln!("Microsoft Print to PDF: {pdf:?}");
        if let Some(n) = pdf {
            assert_eq!(n, 0);
            assert_eq!(WindowsSpooler.job_count("Microsoft Print to PDF").unwrap(), 0);
        }
    }

    #[test]
    fn powershell_quoting() {
        assert_eq!(ps_quote("DNP DS620"), "'DNP DS620'");
        assert_eq!(ps_quote("Bob's printer"), "'Bob''s printer'");
    }

    #[test]
    fn lpstat_queues() {
        assert_eq!(parse_lpstat_queues("DNP_DS620\nEPSON_SL-D800\n\n"), vec!["DNP_DS620", "EPSON_SL-D800"]);
    }
}
