//! **App remota**: il programma del produttore (Epson Scan, Hot Folder
//! DNP, Futudent...) gira sul PC principale, vicino al dispositivo, e le
//! sue finestre compaiono sulle postazioni come finestre normali.
//!
//! Qui c'è la parte indipendente dal sistema:
//! * configurazione per dispositivo (più programmi per dispositivo);
//! * la "regia": tutti vedono, una postazione alla volta comanda;
//! * le finestre del programma (principale, popup, finestre di dialogo)
//!   da ricreare sulla postazione;
//! * le cartelle della postazione viste dal principale e il salvataggio
//!   sulla postazione.
//!
//! Cattura, codifica e riproduzione delle finestre stanno nei moduli di
//! piattaforma (Windows Graphics Capture + Media Foundation, Xpra su
//! Debian). Vedi docs/APP-REMOTA.md.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RemoteAppMode {
    /// Specchio: il programma resta visibile sul principale; le postazioni
    /// ne vedono una copia dal vivo e una alla volta lo comanda.
    #[default]
    Mirror,
    /// Nascosto: il programma non compare sullo schermo del principale.
    /// Solo con principale Debian (sessioni senza schermo); su Windows e
    /// macOS si ripiega su Specchio.
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteAppConfig {
    /// Nome mostrato nel collegamento sulla postazione ("Epson Scan").
    pub name: String,
    /// Eseguibile sul principale.
    pub exe: String,
    pub args: Vec<String>,
    /// Voce del catalogo da cui è stato proposto, se c'è.
    pub catalog_id: Option<String>,
    pub mode: RemoteAppMode,
    /// Se il programma è già aperto sul principale, ci si collega a quello
    /// invece di aprirne un altro.
    pub attach_if_running: bool,
    /// Proponi le cartelle della postazione nelle finestre Apri/Salva.
    pub client_folders: bool,
    /// Postazioni che possono aprirlo (vuoto = tutte quelle abbinate).
    pub allowed_clients: Vec<String>,
}

impl Default for RemoteAppConfig {
    fn default() -> Self {
        Self {
            name: String::new(),
            exe: String::new(),
            args: Vec::new(),
            catalog_id: None,
            mode: RemoteAppMode::Mirror,
            attach_if_running: true,
            client_folders: true,
            allowed_clients: Vec::new(),
        }
    }
}

impl RemoteAppConfig {
    pub fn allowed(&self, client: &str) -> bool {
        self.allowed_clients.is_empty() || self.allowed_clients.iter().any(|c| c.eq_ignore_ascii_case(client))
    }
}

/// Finestra del programma sul principale, da ricreare sulla postazione.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RemoteWindow {
    pub id: u64,
    pub title: String,
    /// Posizione e dimensioni sul principale (pixel fisici).
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// Finestra proprietaria (popup e dialoghi restano sopra di lei).
    pub owner: Option<u64>,
    /// Dialogo modale: la proprietaria non accetta input finché è aperto.
    pub modal: bool,
    pub minimized: bool,
}

/// Le finestre del programma, nell'ordine in cui vanno mostrate (dal fondo).
#[derive(Debug, Default, Clone)]
pub struct WindowSet {
    windows: Vec<RemoteWindow>,
}

impl WindowSet {
    /// Aggiorna con l'elenco attuale (dal fondo alla cima, come il sistema).
    /// Restituisce (nuove, chiuse).
    pub fn update(&mut self, now: Vec<RemoteWindow>) -> (Vec<u64>, Vec<u64>) {
        let added = now.iter().filter(|w| !self.windows.iter().any(|o| o.id == w.id)).map(|w| w.id).collect();
        let closed = self.windows.iter().filter(|o| !now.iter().any(|w| w.id == o.id)).map(|o| o.id).collect();
        self.windows = now;
        (added, closed)
    }

    pub fn visible(&self) -> impl Iterator<Item = &RemoteWindow> {
        self.windows.iter().filter(|w| !w.minimized && w.width > 0 && w.height > 0)
    }

    /// La finestra accetta input? No se ha un dialogo modale aperto sopra.
    pub fn accepts_input(&self, id: u64) -> bool {
        !self.windows.iter().any(|w| w.modal && w.owner == Some(id) && !w.minimized)
    }

    /// Rettangolo che contiene tutte le finestre (per la scala sulla
    /// postazione quando lo schermo è più piccolo di quello del principale).
    pub fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
        let mut it = self.visible();
        let f = it.next()?;
        let mut b = (f.x, f.y, f.x + f.width as i32, f.y + f.height as i32);
        for w in it {
            b = (b.0.min(w.x), b.1.min(w.y), b.2.max(w.x + w.width as i32), b.3.max(w.y + w.height as i32));
        }
        Some(b)
    }
}

/// Scala per far stare le finestre sullo schermo della postazione (mai
/// ingrandire: con schermi 4K si usa la scala del sistema della postazione).
pub fn fit_scale(bounds: (i32, i32, i32, i32), screen_w: u32, screen_h: u32) -> f64 {
    let w = (bounds.2 - bounds.0).max(1) as f64;
    let h = (bounds.3 - bounds.1).max(1) as f64;
    (screen_w as f64 / w).min(screen_h as f64 / h).min(1.0)
}

/// Cartelle della postazione viste dal principale: ogni postazione ha una
/// radice (es. `C:\ProgramData\LanUSB\Postazioni\Banco-1`) con dentro le
/// cartelle che ha scelto di offrire ("Documenti", "Scansioni"...).
#[derive(Debug, Clone)]
pub struct ClientFolders {
    pub client: String,
    /// Radice sul principale.
    pub root: PathBuf,
    /// Nome mostrato → cartella vera sulla postazione.
    pub folders: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientPath {
    /// Cartella vera sulla postazione.
    pub folder: String,
    /// Percorso relativo dentro la cartella (con `/`).
    pub relative: String,
}

impl ClientFolders {
    /// Percorso sul principale per una cartella offerta.
    pub fn host_dir(&self, shown: &str) -> PathBuf {
        self.root.join(sanitize(shown))
    }

    /// Un file scritto dal programma sul principale va sulla postazione?
    /// Restituisce dove, se sta dentro una delle cartelle offerte.
    pub fn to_client(&self, host_path: &Path) -> Option<ClientPath> {
        let rel = host_path.strip_prefix(&self.root).ok()?;
        let mut comps = rel.components();
        let Component::Normal(first) = comps.next()? else { return None };
        let (_, folder) = self.folders.iter().find(|(shown, _)| sanitize(shown) == first.to_string_lossy())?;
        let mut parts = Vec::new();
        for c in comps {
            match c {
                Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
                // Niente "..": un programma non deve poter uscire dalla cartella.
                _ => return None,
            }
        }
        if parts.is_empty() {
            return None;
        }
        Some(ClientPath { folder: folder.clone(), relative: parts.join("/") })
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') { c } else { '_' }).collect::<String>().trim().to_string()
}

/// File `.rdp` per aprire un programma come RemoteApp (variante "in
/// background" quando il principale è Windows Server con Servizi Desktop
/// remoto). `drives` porta le unità della postazione nel principale
/// (`\\tsclient\C`), così Apri e Salva vedono i file della postazione.
pub fn rdp_remoteapp(host: &str, alias: &str, name: &str, args: &[String], drives: bool) -> String {
    let mut s = String::new();
    s.push_str(&format!("full address:s:{host}\n"));
    s.push_str("remoteapplicationmode:i:1\n");
    s.push_str(&format!("remoteapplicationprogram:s:||{alias}\n"));
    s.push_str(&format!("remoteapplicationname:s:{name}\n"));
    if !args.is_empty() {
        s.push_str(&format!("remoteapplicationcmdline:s:{}\n", args.join(" ")));
    }
    s.push_str(&format!("drivestoredirect:s:{}\n", if drives { "*" } else { "" }));
    s.push_str("redirectclipboard:i:1\n");
    s.push_str("redirectprinters:i:0\n");
    s.push_str("disableremoteappcapscheck:i:1\n");
    s.push_str("prompt for credentials on client:i:1\n");
    s
}

/// Comando Xpra (principale Debian): avvia il programma senza schermo e
/// lo rende raggiungibile dalle postazioni.
pub fn xpra_start_args(display: u32, port: u16, exe: &str, args: &[String]) -> Vec<String> {
    let mut cmd = exe.to_string();
    for a in args {
        cmd.push(' ');
        cmd.push_str(a);
    }
    vec![
        "start".into(),
        format!(":{display}"),
        format!("--bind-tcp=0.0.0.0:{port}"),
        format!("--start-child={cmd}"),
        "--exit-with-children=yes".into(),
        "--file-transfer=yes".into(),
        "--printing=no".into(),
        "--sharing=yes".into(),
        "--daemon=yes".into(),
    ]
}

// ------------------------------------------------- dove gira il programma

/// Dove e come il programma gira sul principale.
///
/// Su Windows 10/11 Pro c'è una sola sessione utente: il programma gira sul
/// desktop del principale (Specchio). Niente macchine virtuali di servizio
/// (scelta del progetto: spazio e prestazioni), niente trucchi per forzare
/// più sessioni (vietati dalla licenza, bloccati dagli antivirus).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "via", rename_all = "snake_case")]
pub enum HostStrategy {
    /// Sul desktop del principale, visibile: le postazioni ne vedono una copia.
    MirrorDesktop,
    /// Debian: sessione grafica senza schermo (una per postazione).
    HeadlessSession,
}

impl HostStrategy {
    pub fn label_it(&self) -> &'static str {
        match self {
            HostStrategy::MirrorDesktop => "Specchio sul desktop del principale",
            HostStrategy::HeadlessSession => "Nascosto in una sessione senza schermo",
        }
    }

    /// Chi è al principale può continuare a lavorare mentre una postazione
    /// usa il programma?
    pub fn independent_of_local_user(&self) -> bool {
        matches!(self, HostStrategy::HeadlessSession)
    }
}

/// Sistema per cui è fatto il programma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppPlatform {
    Windows,
    Linux,
    MacOs,
}

/// Cosa offre il principale.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostCaps {
    pub os: Option<AppPlatform>,
    /// Il programma è installato sul principale.
    pub installed_on_host: bool,
}

/// Sceglie dove far girare il programma. Restituisce la scelta e il motivo
/// (mostrato nelle impostazioni), oppure perché non si può.
pub fn choose_strategy(app: AppPlatform, want: RemoteAppMode, caps: &HostCaps) -> Result<(HostStrategy, String), String> {
    let host = caps.os.ok_or("sistema del principale sconosciuto")?;
    if host != app {
        return Err(format!("un programma {app:?} gira solo su un principale {app:?} (questo è {host:?}); dalle postazioni si apre da qualunque sistema"));
    }
    if !caps.installed_on_host {
        return Err("il programma non è installato sul principale".into());
    }
    match (host, want) {
        (AppPlatform::Linux, RemoteAppMode::Hidden) => Ok((HostStrategy::HeadlessSession, "sessione senza schermo: più postazioni anche insieme, ognuna con la sua".into())),
        (_, RemoteAppMode::Mirror) => Ok((HostStrategy::MirrorDesktop, "il programma resta visibile sul principale; le postazioni ne vedono una copia e una alla volta lo comanda".into())),
        (AppPlatform::Windows, RemoteAppMode::Hidden) => Ok((
            HostStrategy::MirrorDesktop,
            "Windows 10/11 Pro ha una sola sessione: si usa Specchio (il programma resta visibile sul principale)".into(),
        )),
        (AppPlatform::MacOs, RemoteAppMode::Hidden) => Ok((HostStrategy::MirrorDesktop, "su Mac solo Specchio: macOS non permette sessioni grafiche nascoste".into())),
    }
}

// ------------------------------------------------------- scala e DPI

/// Scale di visualizzazione proposte da Windows (100 %, 125 %...).
pub const WINDOWS_SCALES: &[u32] = &[100, 125, 150, 175, 200, 225, 250, 300, 350];

/// Schermo e scala della postazione che guarda o comanda.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ViewerDisplay {
    /// Scala del sistema: 1.0 = 96 DPI su Windows, 2.0 = Retina.
    pub scale: f64,
    /// Area di lavoro in pixel fisici.
    pub work_w: u32,
    pub work_h: u32,
}

/// Scala da usare dove gira il programma (sessione senza schermo su
/// Debian; in Specchio vale la scala del principale) perché i testi siano nitidi per chi comanda: la scala Windows
/// più vicina a quella della postazione. Chi guarda con una scala diversa
/// riceve l'immagine scalata sulla sua postazione.
pub fn render_scale_for(controller: &ViewerDisplay) -> u32 {
    let want = (controller.scale * 100.0).round() as i64;
    *WINDOWS_SCALES.iter().min_by_key(|s| (**s as i64 - want).abs()).unwrap()
}

/// Fattore con cui la postazione disegna i pixel ricevuti: 1.0 = un pixel
/// per pixel (il caso migliore). Mai oltre quanto serve a stare sullo schermo.
pub fn viewer_pixel_factor(render_scale: u32, viewer: &ViewerDisplay) -> f64 {
    viewer.scale / (render_scale as f64 / 100.0)
}

/// Richiesta di ridimensionamento dalla postazione, in punti logici.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ResizeRequest {
    pub window: u64,
    pub width_pt: f64,
    pub height_pt: f64,
}

/// Limiti della finestra dichiarati dal programma (pixel fisici sul principale).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct SizeLimits {
    pub min_w: u32,
    pub min_h: u32,
    pub max_w: Option<u32>,
    pub max_h: Option<u32>,
    /// Finestra a dimensione fissa (molti dialoghi).
    pub fixed: bool,
}

/// Dimensione da applicare sul principale per una richiesta di
/// ridimensionamento: da punti logici della postazione a pixel del
/// principale, rispettando i limiti del programma.
pub fn host_size(req: &ResizeRequest, render_scale: u32, limits: &SizeLimits, current: (u32, u32)) -> (u32, u32) {
    if limits.fixed {
        return current;
    }
    let f = render_scale as f64 / 100.0;
    let w = (req.width_pt * f).round().max(1.0) as u32;
    let h = (req.height_pt * f).round().max(1.0) as u32;
    let w = w.max(limits.min_w).min(limits.max_w.unwrap_or(u32::MAX));
    let h = h.max(limits.min_h).min(limits.max_h.unwrap_or(u32::MAX));
    (w, h)
}

// ------------------------------------------------------- protocollo

/// Messaggi tra principale e postazione per l'App remota (canale di
/// controllo; il video viaggia in flussi separati, uno per finestra).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum AppMsg {
    // principale → postazione
    WindowOpened { window: RemoteWindow, limits: SizeLimits, render_scale: u32 },
    WindowChanged { window: RemoteWindow },
    WindowClosed { id: u64 },
    Cursor { shape: String },
    /// Chi ha la regia (nome della postazione, "principale" o nessuno).
    Control { holder: Option<String> },
    // postazione → principale
    Resize(ResizeRequest),
    Move { window: u64, x: i32, y: i32 },
    Focus { window: u64 },
    Close { window: u64 },
    RequestControl { urgent: bool },
    ReleaseControl,
    /// Cambio di schermo o di scala della postazione (spostata su un altro
    /// monitor, cambio DPI): il principale adatta la scala se comanda lei.
    Display(ViewerDisplay),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: u64, owner: Option<u64>, modal: bool) -> RemoteWindow {
        RemoteWindow { id, title: format!("w{id}"), x: 100 * id as i32, y: 50, width: 800, height: 600, owner, modal, minimized: false }
    }

    #[test]
    fn windows_and_modal_dialogs() {
        let mut s = WindowSet::default();
        let (added, closed) = s.update(vec![w(1, None, false)]);
        assert_eq!((added, closed), (vec![1], vec![]));
        // Si apre "Salva con nome" (modale): la finestra principale non prende input.
        let (added, _) = s.update(vec![w(1, None, false), w(2, Some(1), true)]);
        assert_eq!(added, vec![2]);
        assert!(!s.accepts_input(1));
        assert!(s.accepts_input(2));
        assert_eq!(s.bounds(), Some((100, 50, 1000, 650)));
        let (_, closed) = s.update(vec![w(1, None, false)]);
        assert_eq!(closed, vec![2]);
        assert!(s.accepts_input(1));
        assert_eq!(fit_scale((0, 0, 3840, 2160), 1366, 768), 768.0 / 2160.0);
        assert_eq!(fit_scale((0, 0, 800, 600), 1920, 1080), 1.0);
    }

    #[test]
    fn saving_on_the_client() {
        let f = ClientFolders {
            client: "Banco-1".into(),
            root: PathBuf::from("/var/lib/lanusb/postazioni/Banco-1"),
            folders: vec![("Scansioni".into(), r"D:\Foto\Scansioni".into()), ("Documenti".into(), r"C:\Users\Lab\Documents".into())],
        };
        let p = f.host_dir("Scansioni").join("2026/rullino-12.tif");
        assert_eq!(f.to_client(&p), Some(ClientPath { folder: r"D:\Foto\Scansioni".into(), relative: "2026/rullino-12.tif".into() }));
        assert_eq!(f.to_client(Path::new("/var/lib/lanusb/postazioni/Banco-1/Scansioni/../../x")), None);
        assert_eq!(f.to_client(Path::new("/tmp/x.tif")), None);
        assert_eq!(f.to_client(&f.host_dir("Altro").join("x")), None);
    }

    #[test]
    fn rdp_and_xpra() {
        let r = rdp_remoteapp("pc-lab", "EpsonScan", "Epson Scan (V700)", &[], true);
        assert!(r.contains("remoteapplicationprogram:s:||EpsonScan\n"));
        assert!(r.contains("drivestoredirect:s:*\n"));
        let x = xpra_start_args(100, 14500, "vuescan", &[]).join(" ");
        assert!(x.starts_with("start :100 --bind-tcp=0.0.0.0:14500 --start-child=vuescan"));
        let c = RemoteAppConfig { allowed_clients: vec!["Banco-1".into()], ..Default::default() };
        assert!(c.allowed("banco-1") && !c.allowed("Banco-2"));
    }

    #[test]
    fn strategy_choice() {
        let win = HostCaps { os: Some(AppPlatform::Windows), installed_on_host: true };
        let (s, why) = choose_strategy(AppPlatform::Windows, RemoteAppMode::Hidden, &win).unwrap();
        assert_eq!(s, HostStrategy::MirrorDesktop);
        assert!(why.contains("una sola sessione") && !s.independent_of_local_user());
        assert_eq!(choose_strategy(AppPlatform::Windows, RemoteAppMode::Mirror, &win).unwrap().0, HostStrategy::MirrorDesktop);
        assert!(choose_strategy(AppPlatform::Windows, RemoteAppMode::Mirror, &HostCaps { installed_on_host: false, ..win.clone() }).is_err());
        let deb = HostCaps { os: Some(AppPlatform::Linux), installed_on_host: true };
        let (s, _) = choose_strategy(AppPlatform::Linux, RemoteAppMode::Hidden, &deb).unwrap();
        assert!(s == HostStrategy::HeadlessSession && s.independent_of_local_user());
        assert!(choose_strategy(AppPlatform::Windows, RemoteAppMode::Hidden, &deb).is_err());
        let mac = HostCaps { os: Some(AppPlatform::MacOs), installed_on_host: true };
        assert_eq!(choose_strategy(AppPlatform::MacOs, RemoteAppMode::Hidden, &mac).unwrap().0, HostStrategy::MirrorDesktop);
    }

    #[test]
    fn dpi_and_resize() {
        let retina = ViewerDisplay { scale: 2.0, work_w: 3024, work_h: 1890 };
        let office = ViewerDisplay { scale: 1.25, work_w: 1920, work_h: 1040 };
        let uw = ViewerDisplay { scale: 1.1, work_w: 3440, work_h: 1400 };
        assert_eq!(render_scale_for(&retina), 200);
        assert_eq!(render_scale_for(&office), 125);
        assert_eq!(render_scale_for(&uw), 100);
        // Chi comanda (Retina) vede pixel 1:1; chi guarda a 125 % li vede ridotti.
        assert_eq!(viewer_pixel_factor(200, &retina), 1.0);
        assert_eq!(viewer_pixel_factor(200, &office), 0.625);
        // Ridimensionamento: 800×600 punti a 200 % = 1600×1200 pixel, nei limiti.
        let req = ResizeRequest { window: 1, width_pt: 800.0, height_pt: 600.0 };
        let lim = SizeLimits { min_w: 640, min_h: 480, max_w: Some(1500), max_h: None, fixed: false };
        assert_eq!(host_size(&req, 200, &lim, (1000, 800)), (1500, 1200));
        assert_eq!(host_size(&ResizeRequest { width_pt: 100.0, height_pt: 100.0, ..req }, 100, &lim, (1000, 800)), (640, 480));
        assert_eq!(host_size(&req, 100, &SizeLimits { fixed: true, ..lim }, (500, 300)), (500, 300));
        // Il protocollo è JSON leggibile.
        let m = AppMsg::Resize(req);
        let j = serde_json::to_string(&m).unwrap();
        assert!(j.starts_with(r#"{"t":"resize""#));
        assert_eq!(serde_json::from_str::<AppMsg>(&j).unwrap(), m);
    }
}
