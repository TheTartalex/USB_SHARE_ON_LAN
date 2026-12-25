//! Catalogo: produttori, modelli noti e programmi che usano i dispositivi.
//!
//! Serve a tre cose:
//! 1. dare un nome chiaro a marca e modello;
//! 2. sapere quali programmi indicano "dispositivo in uso" (e quali invece
//!    sono residenti e vanno ignorati, es. i monitor di stato);
//! 3. proporre le **App remote** da offrire alle postazioni.
//!
//! I nomi dei processi sono modelli con `*` (maiuscole indifferenti, senza
//! `.exe`). Dove `verified` è falso il nome va confermato in Fase 0: in
//! ogni caso LanUSB legge i programmi installati (vedi [`crate::software`])
//! e ricava l'eseguibile vero dal sistema, quindi il catalogo serve a
//! riconoscerli, non deve essere perfetto.

use crate::model::DeviceKind;
use serde::Serialize;

/// Produttori per Vendor ID USB (usb.org / usb.ids).
pub const VENDORS: &[(u16, &str)] = &[
    (0x03f0, "HP"),
    (0x040a, "Kodak"),
    (0x043d, "Lexmark"),
    (0x045e, "Microsoft"),
    (0x046d, "Logitech"),
    (0x0482, "Kyocera"),
    (0x04a9, "Canon"),
    (0x04b0, "Nikon"),
    (0x04b8, "Epson"),
    (0x04c5, "Fujitsu / PFU (Ricoh)"),
    (0x04cb, "Fujifilm"),
    (0x04da, "Panasonic"),
    (0x04e8, "Samsung"),
    (0x04f9, "Brother"),
    (0x054c, "Sony"),
    (0x05ca, "Ricoh"),
    (0x0638, "Avision"),
    (0x06d3, "Mitsubishi Electric"),
    (0x07b3, "Plustek"),
    (0x07b4, "OM Digital / Olympus"),
    (0x0d16, "HiTi"),
    (0x0fd9, "Elgato"),
    (0x10ce, "Sinfonia (Shinko)"),
    (0x1343, "Citizen"),
    (0x1452, "DNP (Dai Nippon Printing)"),
    (0x2b89, "Insta360"),
];

pub fn vendor_name(vid: u16) -> Option<&'static str> {
    VENDORS.iter().find(|(v, _)| *v == vid).map(|(_, n)| *n)
}

/// Come il sistema parla con il dispositivo (lo dice il modello quando i
/// descrittori non bastano, es. scanner con interfaccia proprietaria).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelNote {
    /// Scanner con protocollo del produttore (Epson ESC/I): serve il driver
    /// (WIA/TWAIN su Windows, backend SANE su Linux).
    VendorScanner,
    /// Stampante a sublimazione / minilab: serve il driver del produttore,
    /// lingua di stampa proprietaria.
    VendorPrinter,
}

#[derive(Debug, Clone, Serialize)]
pub struct KnownModel {
    pub vid: u16,
    /// `None`: qualunque PID, si riconosce dal nome del prodotto.
    pub pid: Option<u16>,
    /// Parola che deve comparire nel nome del prodotto (minuscolo).
    pub product_hint: &'static str,
    pub name: &'static str,
    pub kind: DeviceKind,
    pub note: Option<ModelNote>,
    /// SANE: backend che lo supporta su Debian/macOS, se noto.
    pub sane_backend: Option<&'static str>,
}

pub const MODELS: &[KnownModel] = &[
    KnownModel { vid: 0x04b8, pid: Some(0x012c), product_hint: "v700", name: "Epson Perfection V700/V750 Photo", kind: DeviceKind::Scanner, note: Some(ModelNote::VendorScanner), sane_backend: Some("epson2") },
    KnownModel { vid: 0x04b8, pid: None, product_hint: "perfection", name: "Epson Perfection", kind: DeviceKind::Scanner, note: Some(ModelNote::VendorScanner), sane_backend: Some("epson2") },
    KnownModel { vid: 0x04b8, pid: None, product_hint: "sl-d8", name: "Epson SureLab SL-D800", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x04b8, pid: None, product_hint: "surelab", name: "Epson SureLab", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x1452, pid: None, product_hint: "620", name: "DNP DS620", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x1452, pid: None, product_hint: "", name: "Stampante DNP", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x06d3, pid: None, product_hint: "cp", name: "Stampante Mitsubishi CP", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x10ce, pid: None, product_hint: "", name: "Stampante Sinfonia", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x1343, pid: None, product_hint: "", name: "Stampante Citizen", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x0d16, pid: None, product_hint: "", name: "Stampante HiTi", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x04cb, pid: None, product_hint: "ask", name: "Fujifilm ASK", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x04a9, pid: None, product_hint: "selphy", name: "Canon SELPHY", kind: DeviceKind::Printer, note: Some(ModelNote::VendorPrinter), sane_backend: None },
    KnownModel { vid: 0x04a9, pid: None, product_hint: "canoscan", name: "Canon CanoScan", kind: DeviceKind::Scanner, note: Some(ModelNote::VendorScanner), sane_backend: Some("pixma / canon_lide70") },
    KnownModel { vid: 0x07b3, pid: None, product_hint: "opticfilm", name: "Plustek OpticFilm", kind: DeviceKind::Scanner, note: Some(ModelNote::VendorScanner), sane_backend: Some("genesys / plustek") },
];

pub fn known_model(vid: Option<u16>, pid: Option<u16>, product: &str) -> Option<&'static KnownModel> {
    let vid = vid?;
    let product = product.to_lowercase();
    MODELS
        .iter()
        .filter(|m| m.vid == vid)
        .find(|m| match m.pid {
            Some(p) => Some(p) == pid,
            None => product.contains(m.product_hint),
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AppRole {
    /// Lo usa per lavorare: se è aperto il dispositivo è "in uso".
    Main,
    /// Manutenzione (pulizia testine, stato): in uso mentre è aperto.
    Maintenance,
    /// Residente (monitor di stato, gestore pulsanti): sempre aperto, da
    /// NON considerare come uso.
    Resident,
    /// Programma generico che *può* usare il dispositivo (fotoritocco,
    /// videochiamate): conta solo se il sistema conferma l'uso (es. webcam
    /// in uso secondo Windows).
    Generic,
}

#[derive(Debug, Clone, Serialize)]
pub struct KnownApp {
    pub id: &'static str,
    pub name: &'static str,
    pub publisher: &'static str,
    pub kinds: &'static [DeviceKind],
    /// Produttori dei dispositivi con cui si usa (vuoto = tutti).
    pub vendors: &'static [u16],
    pub processes: &'static [&'static str],
    /// Parti del nome con cui compare tra i programmi installati.
    pub installed_as: &'static [&'static str],
    pub role: AppRole,
    /// Adatto ad essere aperto dalle postazioni come App remota.
    pub remote_app: bool,
    pub verified: bool,
}

use DeviceKind::*;

const EPSON: &[u16] = &[0x04b8];
const DNP: &[u16] = &[0x1452];
const CANON: &[u16] = &[0x04a9];
const FUJI: &[u16] = &[0x04cb, 0x04c5];
const ANY: &[u16] = &[];

macro_rules! app {
    ($id:expr, $name:expr, $pub_:expr, $kinds:expr, $vendors:expr, $procs:expr, $inst:expr, $role:ident, $remote:expr, $ver:expr) => {
        KnownApp { id: $id, name: $name, publisher: $pub_, kinds: $kinds, vendors: $vendors, processes: $procs, installed_as: $inst, role: AppRole::$role, remote_app: $remote, verified: $ver }
    };
}

pub const APPS: &[KnownApp] = &[
    // ---- Scanner
    app!("epson-scan", "Epson Scan", "Epson", &[Scanner], EPSON, &["escndv"], &["epson scan"], Main, true, true),
    app!("epson-scan-2", "Epson Scan 2", "Epson", &[Scanner], EPSON, &["epsonscan2*", "es2launcher"], &["epson scan 2"], Main, true, false),
    app!("epson-scansmart", "Epson ScanSmart", "Epson", &[Scanner], EPSON, &["*scansmart*"], &["scansmart"], Main, true, false),
    app!("epson-event-manager", "Epson Event Manager", "Epson", &[Scanner], EPSON, &["eeventmanager"], &["event manager"], Resident, false, false),
    app!("silverfast", "SilverFast", "LaserSoft Imaging", &[Scanner], ANY, &["silverfast*"], &["silverfast"], Main, true, false),
    app!("vuescan", "VueScan", "Hamrick Software", &[Scanner], ANY, &["vuescan*"], &["vuescan"], Main, true, true),
    app!("naps2", "NAPS2", "NAPS2", &[Scanner], ANY, &["naps2"], &["naps2"], Main, true, true),
    app!("windows-fax-scan", "Fax e scanner di Windows", "Microsoft", &[Scanner], ANY, &["wfs"], &[], Main, true, true),
    app!("canon-ij-scan", "Canon IJ Scan Utility", "Canon", &[Scanner], CANON, &["*scanutility*", "ijscan*"], &["ij scan utility"], Main, true, false),
    app!("canon-captureontouch", "Canon CaptureOnTouch", "Canon", &[Scanner], CANON, &["captureontouch*", "touchdr*"], &["captureontouch"], Main, true, false),
    app!("canon-captureperfect", "Canon CapturePerfect", "Canon", &[Scanner], CANON, &["captureperfect*", "capperfect*"], &["captureperfect"], Main, true, false),
    app!("paperstream-capture", "PaperStream Capture", "PFU / Ricoh", &[Scanner], FUJI, &["paperstream*", "pscapture*"], &["paperstream capture"], Main, true, false),
    app!("scansnap-home", "ScanSnap Home", "PFU / Ricoh", &[Scanner], FUJI, &["scansnap*"], &["scansnap home"], Main, true, false),
    app!("xsane", "XSane", "SANE", &[Scanner], ANY, &["xsane"], &["xsane"], Main, true, true),
    app!("simple-scan", "Scansione documenti (Simple Scan)", "GNOME", &[Scanner], ANY, &["simple-scan"], &["simple-scan"], Main, true, true),
    app!("image-capture", "Acquisizione Immagine", "Apple", &[Scanner, StillCamera], ANY, &["image capture"], &[], Main, false, true),
    // ---- Stampanti foto e minilab
    // Hot Folder e Order Controller restano aperti tutto il giorno: per le
    // stampanti l'uso lo dice la coda di stampa, non il programma aperto.
    app!("dnp-hot-folder", "DNP Hot Folder Print", "DNP", &[Printer], DNP, &["hotfolder*", "*hot folder*"], &["hot folder"], Generic, true, false),
    app!("dnp-status-monitor", "DNP Status Monitor", "DNP", &[Printer], DNP, &["*statusmonitor*", "dnp*status*"], &["status monitor"], Resident, false, false),
    app!("dnp-tomo", "DNP Tomo (kiosk)", "DNP", &[Printer], DNP, &["tomo*"], &["tomo"], Main, true, false),
    app!("dnp-nexlab", "DNP NexLab", "DNP", &[Printer], DNP, &["nexlab*"], &["nexlab"], Main, true, false),
    app!("epson-order-controller", "Epson SureLab Order Controller", "Epson", &[Printer], EPSON, &["*ordercontroller*", "*order controller*"], &["order controller"], Generic, true, false),
    app!("epson-surelab-maintenance", "Epson SureLab Maintenance Tool", "Epson", &[Printer], EPSON, &["*maintenancetool*", "*maintenance tool*"], &["maintenance tool"], Maintenance, true, false),
    app!("epson-print-layout", "Epson Print Layout", "Epson", &[Printer], EPSON, &["*printlayout*", "epl*"], &["epson print layout"], Main, true, false),
    app!("epson-photo-plus", "Epson Photo+", "Epson", &[Printer], EPSON, &["*photo+*", "*photoplus*"], &["epson photo+"], Main, true, false),
    app!("canon-selphy-layout", "Canon SELPHY Photo Layout", "Canon", &[Printer], CANON, &["*selphy*"], &["selphy"], Main, true, false),
    app!("canon-ppl", "Canon Professional Print & Layout", "Canon", &[Printer], CANON, &["*professional print*", "ppl*"], &["professional print"], Main, true, false),
    app!("darkroom", "Darkroom Core / Booth", "Darkroom Software", &[Printer, StillCamera], ANY, &["darkroom*"], &["darkroom"], Main, true, false),
    app!("breeze", "Breeze DSLR Remote Pro / Booth", "Breeze Systems", &[StillCamera, Printer], ANY, &["dslrremotepro*", "breeze*"], &["breeze", "dslr remote pro"], Main, true, false),
    app!("qimage", "Qimage", "Digital Domain", &[Printer], ANY, &["qimage*"], &["qimage"], Main, true, false),
    app!("lightroom", "Adobe Lightroom Classic", "Adobe", &[Printer, StillCamera], ANY, &["lightroom"], &["lightroom"], Generic, true, true),
    app!("photoshop", "Adobe Photoshop", "Adobe", &[Printer, Scanner], ANY, &["photoshop"], &["photoshop"], Generic, true, true),
    // ---- Webcam e telecamere
    app!("futudent", "Futudent Recording Software", "Futudent", &[Webcam, StillCamera], ANY, &["futudent*"], &["futudent"], Main, true, false),
    app!("obs", "OBS Studio", "OBS Project", &[Webcam, StillCamera, Audio], ANY, &["obs64", "obs32", "obs"], &["obs studio"], Generic, true, true),
    app!("windows-camera", "Fotocamera di Windows", "Microsoft", &[Webcam], ANY, &["windowscamera"], &[], Generic, true, true),
    app!("zoom", "Zoom", "Zoom", &[Webcam, Audio], ANY, &["zoom"], &["zoom"], Generic, false, true),
    app!("teams", "Microsoft Teams", "Microsoft", &[Webcam, Audio], ANY, &["ms-teams", "teams"], &["teams"], Generic, false, true),
    app!("vistasoft", "Dürr VistaSoft", "Dürr Dental", &[Webcam], ANY, &["vistasoft*"], &["vistasoft"], Main, true, false),
    app!("sidexis", "Dentsply Sirona Sidexis", "Dentsply Sirona", &[Webcam], ANY, &["sidexis*"], &["sidexis"], Main, true, false),
    app!("romexis", "Planmeca Romexis", "Planmeca", &[Webcam], ANY, &["romexis*"], &["romexis"], Main, true, false),
    app!("cs-imaging", "Carestream CS Imaging", "Carestream", &[Webcam], ANY, &["*csimaging*", "*cs imaging*"], &["cs imaging"], Main, true, false),
    // ---- Fotocamere (tethering)
    app!("canon-eos-utility", "Canon EOS Utility", "Canon", &[StillCamera], CANON, &["eos utility*", "eosutility*"], &["eos utility"], Main, true, false),
    app!("canon-eos-webcam", "Canon EOS Webcam Utility", "Canon", &[StillCamera, Webcam], CANON, &["*eos webcam*"], &["eos webcam"], Main, false, false),
    app!("nikon-nx-tether", "Nikon NX Tether", "Nikon", &[StillCamera], &[0x04b0], &["nx tether*", "nxtether*"], &["nx tether"], Main, true, false),
    app!("sony-imaging-edge", "Sony Imaging Edge Desktop", "Sony", &[StillCamera], &[0x054c], &["*imaging edge*", "*imagingedge*"], &["imaging edge"], Main, true, false),
    app!("fujifilm-x-acquire", "FUJIFILM X Acquire", "Fujifilm", &[StillCamera], &[0x04cb], &["*x acquire*", "xacquire*"], &["x acquire"], Main, true, false),
    app!("fujifilm-x-webcam", "FUJIFILM X Webcam", "Fujifilm", &[StillCamera, Webcam], &[0x04cb], &["*x webcam*"], &["x webcam"], Main, false, false),
    app!("capture-one", "Capture One", "Capture One", &[StillCamera], ANY, &["captureone*", "capture one*"], &["capture one"], Main, true, false),
    app!("digicamcontrol", "digiCamControl", "digiCamControl", &[StillCamera], ANY, &["cameracontrol"], &["digicamcontrol"], Main, true, false),
];

/// Confronto con `*` (qualunque sequenza), senza maiuscole e senza ".exe".
pub fn glob_match(pattern: &str, name: &str) -> bool {
    fn norm(s: &str) -> String {
        let n = s.trim().to_lowercase();
        n.strip_suffix(".exe").map(String::from).unwrap_or(n)
    }
    let (p, n) = (norm(pattern), norm(name));
    let parts: Vec<&str> = p.split('*').collect();
    if parts.len() == 1 {
        return p == n;
    }
    let mut rest = n.as_str();
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            let Some(r) = rest.strip_prefix(part) else { return false };
            rest = r;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(pos) = rest.find(part) else { return false };
            rest = &rest[pos + part.len()..];
        }
    }
    true
}

/// Programmi del catalogo pertinenti per un dispositivo.
pub fn apps_for(kind: DeviceKind, vid: Option<u16>) -> Vec<&'static KnownApp> {
    APPS.iter()
        .filter(|a| a.kinds.contains(&kind))
        .filter(|a| a.vendors.is_empty() || vid.is_some_and(|v| a.vendors.contains(&v)))
        .collect()
}

/// Il nome da mostrare: i programmi di Windows cambiano nome con la lingua.
pub fn shown(name: &str) -> String {
    match name {
        "Fax e scanner di Windows" => crate::tr!("Fax e scanner di Windows", "Windows Fax and Scan").into(),
        "Fotocamera di Windows" => crate::tr!("Fotocamera di Windows", "Windows Camera").into(),
        n => n.into(),
    }
}

/// Il catalogo riconosce il processo? (usato per dare un nome leggibile).
pub fn app_for_process(process: &str) -> Option<&'static KnownApp> {
    APPS.iter().find(|a| a.processes.iter().any(|p| glob_match(p, process)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob() {
        assert!(glob_match("epsonscan2*", "EpsonScan2.exe"));
        assert!(glob_match("*scansmart*", "Epson ScanSmart.exe"));
        assert!(glob_match("escndv", "ESCNDV.EXE"));
        assert!(!glob_match("escndv", "escndv2"));
        assert!(glob_match("*order*controller*", "SureLab OrderController.exe"));
        assert!(!glob_match("obs64", "obs32"));
    }

    #[test]
    fn models_and_apps() {
        assert_eq!(known_model(Some(0x04b8), Some(0x012c), "").unwrap().kind, DeviceKind::Scanner);
        assert_eq!(known_model(Some(0x04b8), Some(0x9999), "SureLab SL-D800").unwrap().name, "Epson SureLab SL-D800");
        assert_eq!(known_model(Some(0x1452), Some(0x1), "DS620").unwrap().name, "DNP DS620");
        assert!(known_model(Some(0x046d), Some(0x085e), "HD Webcam").is_none());
        let scan: Vec<&str> = apps_for(DeviceKind::Scanner, Some(0x04b8)).iter().map(|a| a.id).collect();
        assert!(scan.contains(&"epson-scan") && scan.contains(&"silverfast") && !scan.contains(&"canon-ij-scan"));
        assert_eq!(app_for_process("obs64.exe").unwrap().id, "obs");
        assert_eq!(app_for_process("WindowsCamera.exe").unwrap().name, "Fotocamera di Windows");
        // Id unici.
        let mut ids: Vec<&str> = APPS.iter().map(|a| a.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), APPS.len());
    }
}
