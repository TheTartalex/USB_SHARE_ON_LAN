//! `lanusb`: riga di comando e servizio.
//!
//! ```text
//! lanusb server                       # sul PC a cui sono collegati i dispositivi
//! lanusb devices --server pc-stampa   # elenco e stato
//! lanusb use "V700" --server pc-stampa
//! lanusb settings "V700" --mode auto-share --process EpsonScan2.exe
//! lanusb identify "V700" --server pc-stampa   # come comunica e cosa consiglia
//! lanusb apps --server pc-lab                 # programmi offerti a questa postazione
//! lanusb shortcuts --server pc-lab            # crea/aggiorna le icone (menu e desktop)
//! lanusb open-app "Epson Scan" --server pc-lab
//! lanusb discover                             # principali in rete
//! lanusb pair pc-stampa                       # abbina questa postazione (va approvata)
//! lanusb clients accept LAB-1                 # sul principale: approva una postazione
//! ```

use anyhow::{bail, Context};
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use lanusb::client::{self, ApiClient, UseEnd, UseEvent, UseOptions};
use lanusb::format;
use lanusb::server::{self, Server, ServerConfig};
use lanusb_core::backend::client::{ClientBackend, UsbipClient};
use lanusb_core::backend::mock::{MockBackend, MockClient};
use lanusb_core::backend::HostBackend;
use lanusb_core::model::{DeviceKind, Mode, Priority};
use lanusb_core::system_changes::Role;
use lanusb_core::probe::{CameraInUseProbe, PrintQueueProbe, ProbeSet, ProcessProbe};
use lanusb_core::time::Dur;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "lanusb", version, about = "Condivisione di dispositivi USB in rete locale")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum BackendChoice {
    /// Windows: usbipd-win · Linux: usbip (kernel)
    Auto,
    Usbipd,
    Linux,
    /// test / demo
    Mock,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Toggle {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum StreamAction {
    On,
    Off,
    Status,
}

#[derive(Clone, Copy, ValueEnum)]
enum UsageArg {
    Auto,
    Standard,
    Gaming,
    LongJobs,
    License,
}

#[derive(Clone, Copy, ValueEnum)]
enum ModeArg {
    /// Condiviso: ogni client sceglie USB fisico o AutoShare.
    #[value(alias = "physical", alias = "auto-share")]
    Shared,
    /// Non condiviso.
    Disabled,
}

#[derive(Subcommand)]
enum Cmd {
    /// Avvia il servizio sul PC a cui sono collegati i dispositivi.
    Server {
        #[arg(long, default_value = "0.0.0.0:7340")]
        bind: String,
        /// Nome mostrato ai client (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        data_dir: Option<PathBuf>,
        #[arg(long, value_enum, default_value = "auto")]
        backend: BackendChoice,
    },
    /// Elenca i dispositivi di un server e il loro stato.
    Devices {
        /// Server: nome, identificativo o indirizzo (predefinito:
        /// quello usato per ultimo, o l'unico abbinato).
        #[arg(long)]
        server: Option<String>,
    },
    /// Riconoscimento: come comunica il dispositivo, driver, programmi
    /// installati e modalità consigliata.
    Identify {
        device: String,
        /// Server: nome, identificativo o indirizzo (predefinito:
        /// quello usato per ultimo, o l'unico abbinato).
        #[arg(long)]
        server: Option<String>,
        /// Stampa il profilo completo in JSON.
        #[arg(long)]
        json: bool,
    },
    /// Usa un dispositivo da questo client (attende il turno, collega,
    /// segnala il lavoro in corso, cede quando serve). CTRL+C per rilasciarlo.
    Use {
        /// Nome, parte del nome, chiave o busid del dispositivo.
        device: String,
        /// Server: nome, identificativo o indirizzo (predefinito:
        /// quello usato per ultimo, o l'unico abbinato).
        #[arg(long)]
        server: Option<String>,
        /// Nome di questo client (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
        /// Richiesta urgente: chi lo usa ha metà del tempo per cederlo.
        #[arg(long)]
        urgent: bool,
        /// Ignorato (comandi di prima della 0.3.5): «use» collega sempre in
        /// USB fisico.
        #[arg(long, hide = true)]
        borrow: bool,
        /// Programmi che indicano che il dispositivo è in uso (oltre a quelli
        /// configurati sul server).
        #[arg(long = "process")]
        processes: Vec<String>,
        /// Coda di stampa locale del dispositivo: lavori presenti = lavoro in corso.
        #[arg(long)]
        print_queue: Option<String>,
        /// Non collegare davvero (prove senza driver USB/IP).
        #[arg(long, hide = true)]
        mock_client: bool,
        /// Rilascia quando si chiude l'ingresso (usato dall'interfaccia).
        #[arg(long, hide = true)]
        release_on_stdin_close: bool,
    },
    /// Mostra o modifica le impostazioni di un dispositivo (solo sul PC server).
    Settings {
        device: String,
        #[arg(long, default_value = "localhost")]
        server: String,
        #[arg(long, value_enum)]
        mode: Option<ModeArg>,
        /// Nome mostrato.
        #[arg(long)]
        display_name: Option<String>,
        /// Tipo di dispositivo (se riconosciuto male).
        #[arg(long, value_parser = parse_kind)]
        kind: Option<DeviceKind>,
        /// Coda di stampa del server per AutoShare ("" per togliere).
        #[arg(long)]
        printer_queue: Option<String>,
        /// Programmi che indicano "in uso" (sostituisce l'elenco; "" per svuotare).
        #[arg(long = "process")]
        processes: Option<Vec<String>>,
        /// I client possono usarlo in USB fisico.
        #[arg(long)]
        allow_borrow: Option<bool>,
        /// Secondi concessi dopo una richiesta di passaggio.
        #[arg(long)]
        grace: Option<f64>,
        /// Secondi di inattività dopo cui passa a chi aspetta.
        #[arg(long)]
        idle_with_queue: Option<f64>,
        /// Secondi di inattività senza coda dopo cui si libera (0 = mai).
        #[arg(long)]
        idle_alone: Option<f64>,
        /// Secondi massimi di attesa per un lavoro in corso.
        #[arg(long)]
        busy_max: Option<f64>,
        /// Priorità di un client: NOME=low|normal|high (ripetibile).
        #[arg(long = "priority", value_parser = parse_priority)]
        priorities: Vec<(String, Priority)>,
        /// Uso: auto (riconosciuto), standard, gaming (sempre pronto),
        /// long-jobs (stampa 3D, laser, CNC: il lavoro non si interrompe).
        #[arg(long, value_enum)]
        usage: Option<UsageArg>,
        /// Webcam: modalità di cattura (auto, max-fps, o LxA@fps come 3840x2160@60; "" = auto).
        #[arg(long)]
        video_mode: Option<String>,
        /// Webcam: codifica (auto, mjpeg, h264, h265, av1; "" = auto).
        #[arg(long)]
        video_codec: Option<String>,
    },
    /// Code di stampa disponibili sul PC server.
    PrintQueues {
        #[arg(long, default_value = "localhost")]
        server: String,
    },
    /// App remote offerte a questo client da un server.
    Apps {
        /// Server: nome, identificativo o indirizzo (predefinito:
        /// quello usato per ultimo, o l'unico abbinato).
        #[arg(long)]
        server: Option<String>,
        /// Nome di questo client (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
    },
    /// Crea, aggiorna o toglie le icone delle App remote (menu e desktop).
    Shortcuts {
        /// Server da cui prendere i programmi (ripetibile; vuoto = quelli già usati).
        #[arg(long = "server")]
        servers: Vec<String>,
        #[arg(long)]
        name: Option<String>,
        /// Ripeti ogni N secondi (per tenerle aggiornate).
        #[arg(long)]
        watch: Option<u64>,
        /// Togli tutte le icone create da LanUSB.
        #[arg(long)]
        remove_all: bool,
        /// Scorciatoie di questo client: combinazione per «Scollega tutto» (es. Ctrl+Alt+Shift+U; "" = nessuna).
        #[arg(long)]
        hotkey: Option<String>,
        /// Icona di LanUSB nel menu Start / applicazioni.
        #[arg(long)]
        app_menu: Option<bool>,
        /// Icona di LanUSB sul desktop.
        #[arg(long)]
        app_desktop: Option<bool>,
        /// «Stampa con LanUSB» nel menu del tasto destro delle immagini.
        #[arg(long)]
        print_menu: Option<bool>,
        /// Icone dei programmi remoti nel menu Start / applicazioni.
        #[arg(long)]
        apps_menu: Option<bool>,
        /// Icone dei programmi remoti sul desktop.
        #[arg(long)]
        apps_desktop: Option<bool>,
        /// Mostra le scorciatoie scelte su questo client.
        #[arg(long)]
        show: bool,
        /// Come --show, una scelta per riga (chiave=0/1) più il ruolo del
        /// PC: lo legge l'installer per riproporre le scelte.
        #[arg(long, hide = true)]
        show_flags: bool,
    },
    /// AutoShare: scansione dallo scanner del server (in coda con gli
    /// altri client). Il file arriva su questo PC.
    Scan {
        device: String,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        /// File da salvare (predefinito: nella cartella attuale, nome dal server).
        #[arg(long, short)]
        out: Option<PathBuf>,
        #[arg(long, default_value_t = 300)]
        dpi: u32,
        #[arg(long, value_enum, default_value = "color")]
        color: ColorArg,
        #[arg(long, value_enum, default_value = "tiff")]
        format: FormatArg,
        #[arg(long, value_enum, default_value = "flatbed")]
        source: SourceArg,
        /// 16 bit per canale (TIFF/PNG).
        #[arg(long)]
        deep: bool,
        /// Anteprima veloce (75 dpi, passa davanti).
        #[arg(long)]
        preview: bool,
        /// Più foto sul vetro: ognuna trovata, raddrizzata e salvata a parte
        /// (con --out: la cartella dove metterle).
        #[arg(long, conflicts_with = "preview")]
        photos: bool,
        /// Alimentatore (--source feeder): fronte e retro.
        #[arg(long)]
        duplex: bool,
        /// Alimentatore: scarta le pagine bianche.
        #[arg(long)]
        skip_blank: bool,
        /// Non chiedere di posizionare l'originale (è già sul vetro).
        #[arg(long)]
        ready: bool,
        #[arg(long)]
        name: Option<String>,
    },
    /// AutoShare: fotocamera del server (serve gphoto2 sul server): foto
    /// sulla scheda, scarico e scatto.
    Camera {
        device: String,
        #[command(subcommand)]
        action: CameraAction,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long, global = true)]
        server: Option<String>,
        #[arg(long, global = true)]
        name: Option<String>,
    },
    /// AutoShare: stampa un file sulla stampante del server.
    Print {
        device: String,
        file: PathBuf,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        #[arg(long, default_value_t = 1)]
        copies: u32,
        /// Preset del server (es. "15x20 opaco").
        #[arg(long)]
        preset: Option<String>,
        /// Formato carta (nome del driver).
        #[arg(long)]
        media: Option<String>,
        /// Adatta senza ritagliare (predefinito: riempi).
        #[arg(long)]
        fit: bool,
        /// Opzione del driver CHIAVE=VALORE (ripetibile).
        #[arg(long = "option", short = 'o')]
        options: Vec<String>,
        /// Non aspettare la fine della stampa.
        #[arg(long)]
        no_wait: bool,
        #[arg(long)]
        name: Option<String>,
    },
    /// AutoShare: webcam del server su questo client.
    Webcam {
        device: String,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        /// Salva un'immagine e termina.
        #[arg(long)]
        snapshot: Option<PathBuf>,
        /// Registra il video (MJPEG) finché non si preme CTRL+C.
        #[arg(long)]
        record: Option<PathBuf>,
        /// Manda il video alla webcam virtuale «LanUSB Webcam», che i
        /// programmi del client vedono come una webcam vera: virtual
        /// (virtual2 per la seconda) o, su Linux, /dev/videoN.
        #[arg(long)]
        to: Option<PathBuf>,
        /// Immagini al secondo massime (rete lenta).
        #[arg(long)]
        fps: Option<u32>,
        /// Per OBS e programmi di registrazione: pagina e indirizzo locali
        /// (http://127.0.0.1:PORTA/ e /video.mjpeg). Porta facoltativa.
        #[arg(long, num_args = 0..=1, default_missing_value = "0", value_name = "PORTA")]
        serve: Option<u16>,
        #[arg(long)]
        name: Option<String>,
    },
    /// Audio in rete: il microfono, la scheda audio o la scheda di
    /// acquisizione del server su questo PC.
    Audio {
        device: String,
        #[arg(long)]
        server: Option<String>,
        /// Dove: «speakers» (altoparlanti, predefinito), «mic» (microfono
        /// virtuale «LanUSB Microfono» per Zoom, Teams, OBS…), un file .wav
        /// o il nome di un'uscita audio di questo PC.
        #[arg(long, default_value = "speakers")]
        to: String,
        /// Per OBS e VLC: indirizzo locale http://127.0.0.1:PORTA/audio.wav.
        #[arg(long, num_args = 0..=1, default_missing_value = "0", value_name = "PORTA")]
        serve: Option<u16>,
        /// Campioni al secondo (predefinito 48000).
        #[arg(long)]
        rate: Option<u32>,
        /// Canali (predefinito 2).
        #[arg(long)]
        channels: Option<u16>,
        #[arg(long)]
        name: Option<String>,
        /// Si ferma quando si chiude l'ingresso (lo usa l'interfaccia).
        #[arg(long, hide = true)]
        stop_on_stdin_close: bool,
    },
    /// AutoShare: file di una chiavetta o di un disco collegato al
    /// server. Senza opzioni elenca la cartella indicata.
    Files {
        device: String,
        /// Cartella sul disco (vuoto = server); con --put è la
        /// cartella dove caricare.
        path: Option<String>,
        /// Scarica un file del disco.
        #[arg(long, value_name = "PERCORSO")]
        get: Option<String>,
        /// Dove salvare il file scaricato (predefinito: cartella attuale).
        #[arg(long)]
        out: Option<PathBuf>,
        /// Carica file di questo client sul disco.
        #[arg(long, num_args = 1.., value_name = "FILE")]
        put: Vec<PathBuf>,
        /// Elimina un file o una cartella vuota del disco.
        #[arg(long, value_name = "PERCORSO")]
        rm: Option<String>,
        /// Con --rm: elimina anche una cartella piena.
        #[arg(long)]
        recursive: bool,
        /// Crea una cartella sul disco.
        #[arg(long, value_name = "PERCORSO")]
        mkdir: Option<String>,
        /// Rinomina o sposta (con --to).
        #[arg(long, value_name = "PERCORSO")]
        rename: Option<String>,
        /// Nuovo percorso per --rename.
        #[arg(long)]
        to: Option<String>,
        /// Rimozione sicura: dopo il disco si può staccare dal server.
        #[arg(long)]
        eject: bool,
        /// Volume (partizione) del disco: 1 = il primo.
        #[arg(long, default_value_t = 1)]
        vol: usize,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        name: Option<String>,
    },
    /// AutoShare: collega una chiavetta o un disco del server come
    /// unità di rete di questo client (lettera di unità su Windows).
    /// Resta collegato finché il comando è attivo.
    Drive {
        device: String,
        /// Volume (partizione) del disco: 1 = il primo.
        #[arg(long, default_value_t = 1)]
        vol: usize,
        /// Lettera di unità su Windows (predefinita: la prima libera da Z).
        #[arg(long)]
        letter: Option<char>,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// Scollega quando si chiude lo standard input (per la GUI).
        #[arg(long, hide = true)]
        release_on_stdin_close: bool,
    },
    /// AutoShare: lavori in coda e recenti di un dispositivo.
    Jobs {
        device: String,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Cerca i server LanUSB nella rete.
    Discover,
    /// Abbina questo client a un server: il server deve
    /// approvarlo (stesso codice a 6 cifre sui due PC).
    Pair {
        /// Nome, identificativo o indirizzo (vuoto = l'unico trovato in rete).
        server: Option<String>,
        /// Nome di questo client (predefinito: nome del PC).
        #[arg(long)]
        name: Option<String>,
        /// Minuti di attesa dell'approvazione.
        #[arg(long, default_value_t = 10)]
        wait: u64,
    },
    /// Server abbinati a questo client.
    Servers,
    /// Dimentica un server abbinato.
    Forget { server: String },
    /// Client che hanno chiesto di collegarsi (sul server):
    /// elenco, approvazione, rifiuto.
    Clients {
        #[command(subcommand)]
        action: Option<ClientsAction>,
    },
    /// Pacchetto dei log di tutti i PC, e dove inviarlo.
    Logs {
        #[command(subcommand)]
        action: LogsAction,
    },
    /// Manda file o un testo a un altro PC abbinato (arrivano nella sua
    /// cartella Download, con una notifica).
    Send {
        /// Nome del PC (più di uno separati da virgole).
        to: String,
        files: Vec<PathBuf>,
        /// Testo da mandare al posto dei file.
        #[arg(long, conflicts_with = "files")]
        text: Option<String>,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Riavvia un dispositivo del server, come staccare e riattaccare il cavo.
    Restart {
        /// Dispositivo (nome, anche parziale, o chiave).
        device: String,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Ristampa una delle ultime stampe; senza nome le elenca.
    Reprint {
        /// Nome della stampa, anche parziale, o il suo numero nell'elenco.
        what: Option<String>,
        /// Copie (predefinito: quelle di prima).
        #[arg(long)]
        copies: Option<u32>,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Console seriale di un dispositivo del server (Arduino, bilance,
    /// stampanti 3D): mostra i dati e manda le righe scritte. Ctrl+C per uscire.
    Serial {
        /// Dispositivo (nome, anche parziale, o chiave).
        device: String,
        /// Velocità in baud.
        #[arg(long, default_value_t = 115_200)]
        baud: u32,
        /// Porta, se il dispositivo ne ha più d'una.
        #[arg(long, default_value = "")]
        port: String,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Misura la velocità vera di una chiavetta o di un disco; con --all
    /// scopre anche quelli falsi o rovinati.
    DiskTest {
        /// Dispositivo (nome, anche parziale, o chiave).
        device: String,
        /// Prova tutto lo spazio libero (può durare ore).
        #[arg(long)]
        all: bool,
        /// Quanti MB provare.
        #[arg(long, default_value_t = 1024, conflicts_with = "all")]
        mb: u64,
        /// Volume, se il disco ne ha più d'uno.
        #[arg(long, default_value_t = 1)]
        volume: usize,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Importa le foto e i video di una scheda o di una chiavetta del
    /// server in cartelle per giorno, senza doppioni.
    Import {
        /// Disco o lettore (nome, anche parziale, o chiave).
        device: String,
        /// Cartella di destinazione (predefinita: Immagini/LanUSB).
        #[arg(long)]
        to: Option<PathBuf>,
        /// Tutti i file, non solo foto e video.
        #[arg(long)]
        all: bool,
        /// Tutto in una cartella sola, senza dividere per giorno.
        #[arg(long)]
        flat: bool,
        /// Alla fine rimozione sicura della scheda.
        #[arg(long)]
        eject: bool,
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
    },
    /// Appunti condivisi: quello che copi qui si incolla sugli altri PC
    /// scelti, e viceversa (testo, immagini, file).
    Clipboard {
        /// `on`, `off` o `status`.
        #[arg(default_value = "status", value_parser = ["on", "off", "status"])]
        what: String,
        /// Con quali PC o telefoni, separati da virgole (predefinito: tutti i PC).
        #[arg(long)]
        with: Option<String>,
        /// Misura massima dei file copiati, in MB.
        #[arg(long)]
        max_mb: Option<u32>,
    },
    /// Prova la rete verso il server: ritardo, stabilità e velocità.
    Nettest {
        /// Server (predefinito: quello usato per ultimo).
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Accende a distanza un PC abbinato o il server (Wake on LAN).
    Wake {
        /// Nome del PC o del server.
        name: String,
    },
    /// Identificativo di questo PC.
    Id,
    /// Servizio di sistema (avviato all'accensione dall'installazione).
    #[command(hide = true)]
    Service,
    /// Agente nella sessione dell'utente: icone delle App remote, apertura
    /// dei programmi sul server, avvisi di aggiornamento.
    #[command(hide = true)]
    Agent,
    /// Installazione e disinstallazione: modifiche al sistema (le usa
    /// l'installer).
    System {
        #[command(subcommand)]
        action: SystemAction,
    },
    /// Aggiornamenti (sul server).
    Update {
        #[command(subcommand)]
        action: UpdateAction,
        #[arg(long, default_value = "localhost", global = true)]
        server: String,
    },
    /// Apre «Stampa immagini» di Windows per una foto (lo usa il server
    /// per «Stampa con LanUSB»: la finestra arriva sul client).
    PrintWizard {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Alla fine toglie le foto (copie mandate dal client).
        #[arg(long)]
        clean: bool,
    },
    /// Scollega tutto: rilascia i dispositivi presi dalla finestra di LanUSB
    /// e mette in pausa i preferiti fino al prossimo accesso.
    #[command(alias = "scollega-tutto")]
    DisconnectAll,
    /// Preferiti: dispositivi collegati in USB fisico a ogni accesso e
    /// ricollegati se cadono. Senza argomenti li elenca.
    Favorites {
        /// Aggiunge il dispositivo (nome, parte del nome o chiave).
        #[arg(long)]
        add: Option<String>,
        /// Toglie il dispositivo.
        #[arg(long)]
        remove: Option<String>,
        /// Riprende i preferiti dopo «Scollega tutto».
        #[arg(long)]
        resume: bool,
        /// Con --add: collegalo solo durante lo streaming (Sunshine, Apollo, `lanusb stream on`).
        #[arg(long)]
        stream_only: bool,
        #[arg(long)]
        server: Option<String>,
    },
    /// API locale di automazione (Home Assistant, script, MCP): la accende e
    /// mostra indirizzo e token; con --lan on accetta richieste anche dalla rete.
    Automation {
        /// Accetta richieste anche da altri PC (on) o solo da questo (off).
        #[arg(long)]
        lan: Option<Toggle>,
        /// Crea un token nuovo (quello vecchio smette di funzionare).
        #[arg(long)]
        new_token: bool,
        /// Spegne l'API: nessun server aperto su questo PC.
        #[arg(long, conflicts_with_all = ["lan", "new_token"])]
        off: bool,
    },
    /// Server MCP su stdio per assistenti come Claude Desktop (comando: lanusb mcp).
    Mcp,
    /// Streaming di giochi: i preferiti «solo durante lo streaming» si collegano
    /// mentre è attivo. Sunshine e Apollo si riconoscono da soli; per gli altri
    /// (Parsec, Steam Remote Play, Playnite) lo si segnala con on e off.
    Stream {
        #[arg(value_enum, default_value = "status")]
        action: StreamAction,
        /// Programma di streaming (solo per mostrarlo).
        #[arg(long, default_value = "")]
        provider: String,
        /// Con on: si spegne da solo dopo questi minuti.
        #[arg(long)]
        minutes: Option<u64>,
    },
    /// Apre un'App remota (è il comando delle icone sul desktop): la
    /// finestra del programma arriva su questo PC.
    OpenApp {
        /// Identificativo o nome del programma.
        app: String,
        /// Server: nome, identificativo o indirizzo (predefinito:
        /// quello usato per ultimo, o l'unico abbinato).
        #[arg(long)]
        server: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// Apri il programma sullo schermo del server invece di
        /// trasmetterlo qui.
        #[arg(long)]
        on_server: bool,
    },
    /// Diagnostica: controlla quello che serve a LanUSB su questo PC e dice cosa fare.
    Doctor {
        /// Risultato in JSON.
        #[arg(long)]
        json: bool,
        /// Ripara i problemi trovati (tutti, o quelli indicati separati da
        /// virgole, es. service,pkg:ffmpeg). Serve l'amministratore.
        #[arg(long, num_args = 0..=1, default_missing_value = "all", value_name = "RIPARAZIONI")]
        fix: Option<String>,
    },
    /// Interfaccia grafica (finestra di LanUSB).
    Gui {
        /// Pagina da aprire: dispositivi, programmi, attivita, server,
        /// client, aggiornamenti, impostazioni, diagnostica, app/ID.
        #[arg(long)]
        page: Option<String>,
        /// Server da usare.
        #[arg(long)]
        server: Option<String>,
        /// Non aprire la finestra: stampa l'indirizzo.
        #[arg(long)]
        no_window: bool,
        /// Apri la pagina di stampa con questi file (menu «Stampa con LanUSB»).
        #[arg(long, value_name = "FILE", num_args = 1..)]
        print: Vec<PathBuf>,
        /// Apri «Invia a un PC» con questi file (menu «Invia a» di Windows).
        #[arg(long, value_name = "FILE", num_args = 1.., conflicts_with = "print")]
        send: Vec<PathBuf>,
        /// Come --print, con i percorsi scritti in un file (uno per riga).
        #[arg(long, value_name = "FILE", hide = true)]
        print_list: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum ColorArg {
    Color,
    Gray,
    Bw,
}

#[derive(Clone, Copy, ValueEnum)]
enum FormatArg {
    Tiff,
    Png,
    Jpg,
    Pdf,
}

#[derive(Clone, Copy, ValueEnum)]
enum SourceArg {
    Flatbed,
    Transparency,
    Feeder,
}

#[derive(Subcommand)]
enum CameraAction {
    /// Foto e video sulla scheda (i più recenti prima).
    List,
    /// Scarica le foto indicate (percorso o nome), le ultime N o quelle nuove.
    Get {
        files: Vec<String>,
        /// Le ultime N foto della scheda.
        #[arg(long)]
        last: Option<usize>,
        /// Tutte quelle che nella cartella mancano ancora (stesso nome e
        /// dimensione = già scaricata): per scaricare a fine servizio.
        #[arg(long)]
        new: bool,
        /// Cartella in cui salvarle (predefinita: quella attuale).
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Scatta e salva la foto qui.
    Shoot {
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
    /// Impostazioni di scatto; con nome=valore le cambia (es. iso=400).
    Settings { changes: Vec<String> },
}

#[derive(Subcommand)]
enum LogsAction {
    /// Raccoglie i log del server e dei client accesi in un file ZIP.
    Pack {
        #[arg(long)]
        server: Option<String>,
        /// File (o cartella) dove salvarlo.
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Non inviarlo, anche se è impostata una destinazione.
        #[arg(long)]
        no_send: bool,
    },
    /// Sul server: repository GitHub privato a cui inviarli (il token si
    /// scrive quando viene chiesto, mai nel comando).
    Dest {
        /// proprietario/nome del repository.
        repo: Option<String>,
        /// Invio automatico.
        #[arg(long, value_parser = ["off", "daily", "weekly"], default_value = "off")]
        auto: String,
        /// Smette di inviare e dimentica il token.
        #[arg(long)]
        remove: bool,
    },
}

#[derive(Subcommand)]
enum ClientsAction {
    /// Elenco (predefinito).
    List,
    /// Approva un client (identificativo, inizio dell'identificativo o nome).
    Accept { client: String },
    /// Rifiuta un client: non potrà collegarsi.
    Reject { client: String },
    /// Dimentica un client (dovrà chiedere di nuovo).
    Remove { client: String },
    /// Cambia il nome con cui il client compare nelle regole.
    Rename { client: String, name: String },
}

#[derive(Subcommand)]
enum SystemAction {
    /// Configura il sistema dopo la copia dei file, annotando ogni modifica.
    Setup {
        /// Senza ruolo: quello salvato all'installazione (aggiornamenti).
        #[arg(long, value_enum)]
        role: Option<RoleArg>,
        /// Server a cui collegare questo client (ripetibile).
        #[arg(long = "server")]
        servers: Vec<String>,
        /// Server: niente sospensione con l'alimentazione collegata.
        #[arg(long)]
        keep_awake: bool,
        /// Rete VPN da cui accettare i collegamenti (WireGuard e simili), es.
        /// 10.8.0.0/24; ripetibile. Rete locale e Tailscale vanno già.
        #[arg(long = "vpn-network")]
        vpn_networks: Vec<String>,
        /// Cartella dell'installazione (predefinita: quella di questo programma).
        #[arg(long)]
        install_dir: Option<PathBuf>,
    },
    /// Rimette il sistema com'era prima dell'installazione.
    Revert {
        /// Toglie anche dati, impostazioni, icone e registri di tutti gli
        /// utenti (disinstallazione completa).
        #[arg(long)]
        purge: bool,
    },
    /// Elenca le modifiche fatte al sistema.
    Changes,
    /// Avvio automatico: client (all'accesso), server (all'accensione),
    /// entrambi o nessuno. Senza valore mostra la scelta attuale.
    Autostart {
        #[arg(value_enum)]
        mode: Option<AutoStartArg>,
    },
    /// Debian: PC usato solo come server. «on» spegne i servizi che non
    /// servono (aggiornamenti dei programmi in background, firmware, modem,
    /// ricerca di stampanti in rete, indicizzazione dei file...), «off» li
    /// riaccende come prima. Senza valore mostra cosa è spento.
    ServerOnly {
        #[arg(value_enum)]
        mode: Option<OnOffArg>,
        /// Con «on»: dal prossimo avvio niente desktop (terminale e SSH).
        #[arg(long)]
        no_desktop: bool,
    },
    /// Installa il driver dello schermo virtuale (Windows, modalità Nascosto).
    VirtualDisplay {
        /// File .inf del pacchetto firmato.
        #[arg(long)]
        inf: PathBuf,
        /// Strumento per creare il dispositivo (nefconc.exe).
        #[arg(long)]
        nefcon: PathBuf,
    },
    /// Installa un pacchetto come fa l'aggiornamento automatico (staccato da questo processo).
    ApplyUpdate {
        /// Pacchetto (.exe, .deb o .pkg).
        package: PathBuf,
        /// Resta aperto per questi secondi dopo l'avvio (prove).
        #[arg(long, default_value_t = 0)]
        stay: u64,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum AutoStartArg {
    None,
    Client,
    Server,
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
enum OnOffArg {
    On,
    Off,
}

#[derive(Clone, Copy, ValueEnum)]
enum RoleArg {
    Server,
    Client,
    Both,
}

#[derive(Subcommand)]
enum UpdateAction {
    /// Versione attuale, ultima disponibile, pacchetti pronti.
    Status,
    /// Controlla adesso.
    Check,
    /// Installa adesso la versione scaricata.
    Install,
    /// Cambia le impostazioni.
    Settings {
        #[arg(long)]
        enabled: Option<bool>,
        /// Chiedi prima di installare (altrimenti automatico).
        #[arg(long)]
        ask: Option<bool>,
        #[arg(long)]
        every_hours: Option<u32>,
        #[arg(long)]
        repo: Option<String>,
        /// Token GitHub in sola lettura ("" per toglierlo; serve solo con repository privato).
        #[arg(long)]
        token: Option<String>,
        #[arg(long)]
        prereleases: Option<bool>,
        /// Installa anche mentre i dispositivi sono in uso.
        #[arg(long)]
        anytime: Option<bool>,
    },
}

/// Riga di comando nella lingua del programma (i testi di aiuto sono scritti
/// in italiano nei commenti; in inglese si sostituiscono da [`cli_en`]).
fn localized_command() -> clap::Command {
    let cmd = Cli::command();
    if lanusb_core::i18n::italian() {
        return cmd;
    }
    translate_command(cmd)
}

fn translate_command(mut c: clap::Command) -> clap::Command {
    if let Some(e) = c.get_about().and_then(|s| cli_en::help(&s.to_string())) {
        c = c.about(e);
    }
    if let Some(e) = c.get_long_about().and_then(|s| cli_en::help(&s.to_string())) {
        c = c.long_about(e);
    }
    let ids: Vec<String> = c.get_arguments().map(|a| a.get_id().to_string()).collect();
    for id in ids {
        c = c.mut_arg(id, |mut a| {
            if let Some(e) = a.get_help().and_then(|s| cli_en::help(&s.to_string())) {
                a = a.help(e);
            }
            if let Some(e) = a.get_long_help().and_then(|s| cli_en::help(&s.to_string())) {
                a = a.long_help(e);
            }
            a
        });
    }
    let subs: Vec<String> = c.get_subcommands().map(|s| s.get_name().to_string()).collect();
    for n in subs {
        c = c.mut_subcommand(n, translate_command);
    }
    c
}

mod cli_en {
    /// Testo di aiuto in inglese (None: si lascia com'è).
    pub fn help(it: &str) -> Option<&'static str> {
        EN.iter().find(|(i, _)| *i == it).map(|(_, e)| *e)
    }

    const EN: &[(&str, &str)] = &[
        ("Condivisione di dispositivi USB in rete locale", "Sharing USB devices over the local network"),
        ("AutoShare: fotocamera del server (serve gphoto2 sul server): foto sulla scheda, scarico e scatto", "AutoShare: the server's camera (needs gphoto2 on the server): photos on the card, download and shooting"),
        ("Foto e video sulla scheda (i più recenti prima)", "Photos and videos on the card (newest first)"),
        ("Scarica le foto indicate (percorso o nome), le ultime N o quelle nuove", "Downloads the given photos (path or name), the last N or the new ones"),
        ("Le ultime N foto della scheda", "The last N photos on the card"),
        ("Tutte quelle che nella cartella mancano ancora (stesso nome e dimensione = già scaricata): per scaricare a fine servizio", "All those still missing from the folder (same name and size = already downloaded): to download at the end of a shoot"),
        ("Cartella in cui salvarle (predefinita: quella attuale)", "Folder to save them in (default: the current one)"),
        ("Scatta e salva la foto qui", "Takes a photo and saves it here"),
        ("Impostazioni di scatto; con nome=valore le cambia (es. iso=400)", "Shooting settings; with name=value it changes them (e.g. iso=400)"),
        ("AutoShare: collega una chiavetta o un disco del server come unità di rete di questo client (lettera di unità su Windows). Resta collegato finché il comando è attivo", "AutoShare: connect a USB drive or disk of the server as a network drive of this client (drive letter on Windows). It stays connected while the command runs"),
        ("Lettera di unità su Windows (predefinita: la prima libera da Z)", "Drive letter on Windows (default: the first free one from Z)"),
        ("AutoShare: file di una chiavetta o di un disco collegato al server. Senza opzioni elenca la cartella indicata", "AutoShare: files on a USB drive or disk plugged into the server. Without options it lists the given folder"),
        ("Cartella sul disco (vuoto = server); con --put è la cartella dove caricare", "Folder on the disk (empty = top folder); with --put it is the folder to upload into"),
        ("Scarica un file del disco", "Downloads a file from the disk"),
        ("Dove salvare il file scaricato (predefinito: cartella attuale)", "Where to save the downloaded file (default: current folder)"),
        ("Carica file di questo client sul disco", "Uploads files from this client to the disk"),
        ("Elimina un file o una cartella vuota del disco", "Deletes a file or an empty folder on the disk"),
        ("Con --rm: elimina anche una cartella piena", "With --rm: also deletes a folder that is not empty"),
        ("Crea una cartella sul disco", "Creates a folder on the disk"),
        ("Rinomina o sposta (con --to)", "Renames or moves (with --to)"),
        ("Nuovo percorso per --rename", "New path for --rename"),
        ("Manda file o un testo a un altro PC abbinato (arrivano nella sua cartella Download, con una notifica)", "Sends files or a text to another paired PC (they arrive in its Downloads folder, with a notification)"),
        ("Nome del PC (più di uno separati da virgole)", "PC name (several separated by commas)"),
        ("Testo da mandare al posto dei file", "Text to send instead of files"),
        ("Misura la velocità vera di una chiavetta o di un disco; con --all scopre anche quelli falsi o rovinati", "Measure the real speed of a USB drive; with --all it also finds fake or damaged ones"),
        ("Prova tutto lo spazio libero (può durare ore)", "Test all the free space (it may take hours)"),
        ("Quanti MB provare", "How many MB to test"),
        ("Volume, se il disco ne ha più d'uno", "Volume, if the disk has more than one"),
        ("Ristampa una delle ultime stampe; senza nome le elenca", "Print again one of the last prints; without a name it lists them"),
        ("Nome della stampa, anche parziale, o il suo numero nell'elenco", "Name of the print, even partial, or its number in the list"),
        ("Copie (predefinito: quelle di prima)", "Copies (default: the same as before)"),
        ("Console seriale di un dispositivo del server (Arduino, bilance, stampanti 3D): mostra i dati e manda le righe scritte. Ctrl+C per uscire", "Serial console of a device of the server (Arduino, scales, 3D printers): shows the data and sends the lines you type. Ctrl+C to leave"),
        ("Velocità in baud", "Speed in baud"),
        ("Porta, se il dispositivo ne ha più d'una", "Port, if the device has more than one"),
        ("Riavvia un dispositivo del server, come staccare e riattaccare il cavo", "Restarts a device of the server, like unplugging the cable and plugging it back in"),
        ("Dispositivo (nome, anche parziale, o chiave)", "Device (name, even partial, or key)"),
        ("Importa le foto e i video di una scheda o di una chiavetta del server in cartelle per giorno, senza doppioni", "Imports the photos and videos of a card or USB drive of the server into folders by day, without duplicates"),
        ("Disco o lettore (nome, anche parziale, o chiave)", "Disk or reader (name, even partial, or key)"),
        ("Cartella di destinazione (predefinita: Immagini/LanUSB)", "Destination folder (default: Pictures/LanUSB)"),
        ("Tutti i file, non solo foto e video", "All files, not only photos and videos"),
        ("Tutto in una cartella sola, senza dividere per giorno", "Everything in one folder, not split by day"),
        ("Alla fine rimozione sicura della scheda", "Safely remove the card at the end"),
        ("Appunti condivisi: quello che copi qui si incolla sugli altri PC scelti, e viceversa (testo, immagini, file)", "Shared clipboard: what you copy here can be pasted on the other chosen PCs, and vice versa (text, pictures, files)"),
        ("`on`, `off` o `status`", "`on`, `off` or `status`"),
        ("Con quali PC o telefoni, separati da virgole (predefinito: tutti i PC)", "Which PCs or phones, comma separated (default: all PCs)"),
        ("Misura massima dei file copiati, in MB", "Largest size of the copied files, in MB"),
        ("Prova la rete verso il server: ritardo, stabilità e velocità", "Tests the network to the server: latency, stability and speed"),
        ("Accende a distanza un PC abbinato o il server (Wake on LAN)", "Turns on a paired PC or the server remotely (Wake on LAN)"),
        ("Nome del PC o del server", "Name of the PC or server"),
        ("Alimentatore (--source feeder): fronte e retro", "Feeder (--source feeder): both sides"),
        ("Alimentatore: scarta le pagine bianche", "Feeder: skip blank pages"),
        ("Rimozione sicura: dopo il disco si può staccare dal server", "Safe removal: afterwards the disk can be unplugged from the server"),
        ("Volume (partizione) del disco: 1 = il primo", "Volume (partition) of the disk: 1 = the first"),
        ("Avvia il servizio sul PC a cui sono collegati i dispositivi", "Starts the service on the PC the devices are plugged into"),
        ("Nome mostrato ai client (predefinito: nome del PC)", "Name shown to the clients (default: PC name)"),
        ("Elenca i dispositivi di un server e il loro stato", "Lists the devices of a server and their state"),
        ("Server: nome, identificativo o indirizzo (predefinito: quello usato per ultimo, o l'unico abbinato)", "Server: name, ID or address (default: the one used last, or the only paired one)"),
        ("Riconoscimento: come comunica il dispositivo, driver, programmi installati e modalità consigliata", "Recognition: how the device communicates, drivers, installed programs and recommended mode"),
        ("Stampa il profilo completo in JSON", "Prints the full profile as JSON"),
        ("Usa un dispositivo da questo client (attende il turno, collega, segnala il lavoro in corso, cede quando serve). CTRL+C per rilasciarlo", "Uses a device from this client (waits for its turn, attaches, reports work in progress, hands over when needed). CTRL+C to release it"),
        ("Nome, parte del nome, chiave o busid del dispositivo", "Name, part of the name, key or busid of the device"),
        ("Nome di questo client (predefinito: nome del PC)", "Name of this client (default: PC name)"),
        ("Richiesta urgente: chi lo usa ha metà del tempo per cederlo", "Urgent request: whoever uses it gets half the time to hand it over"),
        ("Ignorato (comandi di prima della 0.3.5): «use» collega sempre in USB fisico", "Ignored (commands from before 0.3.5): \"use\" always attaches as physical USB"),
        ("Programmi che indicano che il dispositivo è in uso (oltre a quelli configurati sul server)", "Programs that show the device is in use (besides those configured on the server)"),
        ("Coda di stampa locale del dispositivo: lavori presenti = lavoro in corso", "Local print queue of the device: jobs present = work in progress"),
        ("Non collegare davvero (prove senza driver USB/IP)", "Do not really attach (tests without USB/IP drivers)"),
        ("Rilascia quando si chiude l'ingresso (usato dall'interfaccia)", "Release when the input closes (used by the interface)"),
        ("Mostra o modifica le impostazioni di un dispositivo (solo sul PC server)", "Shows or changes the settings of a device (only on the server PC)"),
        ("Nome mostrato", "Name shown"),
        ("Tipo di dispositivo (se riconosciuto male)", "Device type (if recognised wrongly)"),
        ("Coda di stampa del server per AutoShare (\"\" per togliere)", "Server print queue for AutoShare (\"\" to remove)"),
        ("Webcam: modalità di cattura (auto, max-fps, o LxA@fps come 3840x2160@60; \"\" = auto)", "Webcam: capture mode (auto, max-fps, or WxH@fps like 3840x2160@60; \"\" = auto)"),
        ("Webcam: codifica (auto, mjpeg, h264, h265, av1; \"\" = auto)", "Webcam: codec (auto, mjpeg, h264, h265, av1; \"\" = auto)"),
        ("Programmi che indicano \"in uso\" (sostituisce l'elenco; \"\" per svuotare)", "Programs that mean \"in use\" (replaces the list; \"\" to empty it)"),
        ("I client possono usarlo in USB fisico", "Clients can use it as physical USB"),
        ("Condiviso: ogni client sceglie USB fisico o AutoShare", "Shared: each client chooses physical USB or AutoShare"),
        ("Non condiviso", "Not shared"),
        ("Secondi concessi dopo una richiesta di passaggio", "Seconds granted after a hand-over request"),
        ("Secondi di inattività dopo cui passa a chi aspetta", "Seconds of inactivity after which it passes to whoever is waiting"),
        ("Secondi di inattività senza coda dopo cui si libera (0 = mai)", "Seconds of inactivity with no queue after which it is freed (0 = never)"),
        ("Secondi massimi di attesa per un lavoro in corso", "Maximum seconds of waiting for a job in progress"),
        ("Priorità di un client: NOME=low|normal|high (ripetibile)", "Priority of a client: NAME=low|normal|high (repeatable)"),
        ("API locale di automazione (Home Assistant, script, MCP): la accende e mostra indirizzo e token; con --lan on accetta richieste anche dalla rete", "Local automation API (Home Assistant, scripts, MCP): turns it on and shows address and token; with --lan on it also accepts requests from the network"),
        ("Accetta richieste anche da altri PC (on) o solo da questo (off)", "Accept requests from other PCs too (on) or only from this one (off)"),
        ("Crea un token nuovo (quello vecchio smette di funzionare)", "Creates a new token (the old one stops working)"),
        ("Spegne l'API: nessun server aperto su questo PC", "Turns the API off: no server is open on this PC"),
        ("Server MCP su stdio per assistenti come Claude Desktop (comando: lanusb mcp)", "MCP server on stdio for assistants such as Claude Desktop (command: lanusb mcp)"),
        ("Con --add: collegalo solo durante lo streaming (Sunshine, Apollo, `lanusb stream on`)", "With --add: connect it only while streaming (Sunshine, Apollo, `lanusb stream on`)"),
        ("Streaming di giochi: i preferiti «solo durante lo streaming» si collegano mentre è attivo. Sunshine e Apollo si riconoscono da soli; per gli altri (Parsec, Steam Remote Play, Playnite) lo si segnala con on e off", "Game streaming: favorites marked \"only while streaming\" connect while it is active. Sunshine and Apollo are recognised automatically; for the others (Parsec, Steam Remote Play, Playnite) signal it with on and off"),
        ("Programma di streaming (solo per mostrarlo)", "Streaming program (only shown)"),
        ("Con on: si spegne da solo dopo questi minuti", "With on: switches off by itself after these minutes"),
        ("Uso: auto (riconosciuto), standard, gaming (sempre pronto), long-jobs (stampa 3D, laser, CNC: il lavoro non si interrompe)", "Usage: auto (recognised), standard, gaming (always ready), long-jobs (3D printing, laser, CNC: the job is not interrupted)"),
        ("Code di stampa disponibili sul PC server", "Print queues available on the server PC"),
        ("App remote offerte a questo client da un server", "Remote apps offered to this client by a server"),
        ("Crea, aggiorna o toglie le icone delle App remote (menu e desktop)", "Creates, updates or removes the icons of the remote apps (menu and desktop)"),
        ("Scorciatoie di questo client: combinazione per «Scollega tutto» (es. Ctrl+Alt+Shift+U; \"\" = nessuna)", "Shortcuts of this client: key combination for \"Disconnect all\" (e.g. Ctrl+Alt+Shift+U; \"\" = none)"),
        ("Icona di LanUSB nel menu Start / applicazioni", "LanUSB icon in the Start / applications menu"),
        ("Icona di LanUSB sul desktop", "LanUSB icon on the desktop"),
        ("«Stampa con LanUSB» nel menu del tasto destro delle immagini", "\"Print with LanUSB\" in the right-click menu of pictures"),
        ("Icone dei programmi remoti nel menu Start / applicazioni", "Icons of the remote programs in the Start / applications menu"),
        ("Icone dei programmi remoti sul desktop", "Icons of the remote programs on the desktop"),
        ("Mostra le scorciatoie scelte su questo client", "Shows the shortcuts chosen on this client"),
        ("Server da cui prendere i programmi (ripetibile; vuoto = quelli già usati)", "Servers to take the programs from (repeatable; empty = those already used)"),
        ("Ripeti ogni N secondi (per tenerle aggiornate)", "Repeat every N seconds (to keep them up to date)"),
        ("Togli tutte le icone create da LanUSB", "Remove all icons created by LanUSB"),
        ("AutoShare: scansione dallo scanner del server (in coda con gli altri client). Il file arriva su questo PC", "AutoShare: scan from the server's scanner (queued with the other clients). The file arrives on this PC"),
        ("Server (predefinito: quello usato per ultimo)", "Server (default: the one used last)"),
        ("File da salvare (predefinito: nella cartella attuale, nome dal server)", "File to save (default: in the current folder, name from the server)"),
        ("16 bit per canale (TIFF/PNG)", "16 bit per channel (TIFF/PNG)"),
        ("Anteprima veloce (75 dpi, passa davanti)", "Quick preview (75 dpi, jumps the queue)"),
        ("Non chiedere di posizionare l'originale (è già sul vetro)", "Do not ask to place the original (it is already on the glass)"),
        ("AutoShare: stampa un file sulla stampante del server", "AutoShare: prints a file on the server's printer"),
        ("Preset del server (es. \"15x20 opaco\")", "Preset of the server (e.g. \"15x20 matte\")"),
        ("Formato carta (nome del driver)", "Paper size (driver name)"),
        ("Adatta senza ritagliare (predefinito: riempi)", "Fit without cropping (default: fill)"),
        ("Opzione del driver CHIAVE=VALORE (ripetibile)", "Driver option KEY=VALUE (repeatable)"),
        ("Non aspettare la fine della stampa", "Do not wait for the print to finish"),
        ("AutoShare: webcam del server su questo client", "AutoShare: webcam of the server on this client"),
        ("Salva un'immagine e termina", "Save one image and exit"),
        ("Registra il video (MJPEG) finché non si preme CTRL+C", "Record the video (MJPEG) until CTRL+C is pressed"),
        ("Manda il video alla webcam virtuale «LanUSB Webcam», che i programmi del client vedono come una webcam vera: virtual (virtual2 per la seconda) o, su Linux, /dev/videoN", "Sends the video to the virtual webcam «LanUSB Webcam», which the client's programs see as a real webcam: virtual (virtual2 for the second one) or, on Linux, /dev/videoN"),
        ("Immagini al secondo massime (rete lenta)", "Maximum frames per second (slow network)"),
        ("AutoShare: lavori in coda e recenti di un dispositivo", "AutoShare: queued and recent jobs of a device"),
        ("Cerca i server LanUSB nella rete", "Searches the network for LanUSB servers"),
        ("Abbina questo client a un server: il server deve approvarlo (stesso codice a 6 cifre sui due PC)", "Pairs this client with a server: the server has to approve it (same 6-digit code on both PCs)"),
        ("Nome, identificativo o indirizzo (vuoto = l'unico trovato in rete)", "Name, ID or address (empty = the only one found on the network)"),
        ("Minuti di attesa dell'approvazione", "Minutes to wait for approval"),
        ("Server abbinati a questo client", "Servers paired with this client"),
        ("Dimentica un server abbinato", "Forgets a paired server"),
        ("Client che hanno chiesto di collegarsi (sul server): elenco, approvazione, rifiuto", "Clients that asked to connect (on the server): list, approval, refusal"),
        ("Elenco (predefinito)", "List (default)"),
        ("Approva un client (identificativo, inizio dell'identificativo o nome)", "Approves a client (ID, start of the ID or name)"),
        ("Rifiuta un client: non potrà collegarsi", "Refuses a client: it will not be able to connect"),
        ("Dimentica un client (dovrà chiedere di nuovo)", "Forgets a client (it will have to ask again)"),
        ("Cambia il nome con cui il client compare nelle regole", "Changes the name the client has in the rules"),
        ("Identificativo di questo PC", "ID of this PC"),
        ("Servizio di sistema (avviato all'accensione dall'installazione)", "System service (started at boot by the installation)"),
        ("Agente nella sessione dell'utente: icone delle App remote, apertura dei programmi sul server, avvisi di aggiornamento", "Agent in the user's session: remote app icons, opening programs on the server, update notices"),
        ("Installazione e disinstallazione: modifiche al sistema (le usa l'installer)", "Installation and uninstallation: changes to the system (used by the installer)"),
        ("Configura il sistema dopo la copia dei file, annotando ogni modifica", "Configures the system after the files are copied, recording every change"),
        ("Server a cui collegare questo client (ripetibile)", "Server to connect this client to (repeatable)"),
        ("Senza ruolo: quello salvato all'installazione (aggiornamenti)", "Without a role: the one saved at installation (updates)"),
        ("Rete VPN da cui accettare i collegamenti (WireGuard e simili), es. 10.8.0.0/24; ripetibile. Rete locale e Tailscale vanno già", "VPN network to accept connections from (WireGuard and similar), e.g. 10.8.0.0/24; repeatable. Local network and Tailscale already work"),
        ("Server: niente sospensione con l'alimentazione collegata", "Server: no sleep while on mains power"),
        ("Cartella dell'installazione (predefinita: quella di questo programma)", "Installation folder (default: the folder of this program)"),
        ("Rimette il sistema com'era prima dell'installazione", "Puts the system back as it was before the installation"),
        ("Toglie anche dati, impostazioni, icone e registri di tutti gli utenti (disinstallazione completa)", "Also removes data, settings, icons and logs of all users (complete uninstallation)"),
        ("Elenca le modifiche fatte al sistema", "Lists the changes made to the system"),
        ("Avvio automatico: client (all'accesso), server (all'accensione), entrambi o nessuno. Senza valore mostra la scelta attuale", "Automatic start: client (at sign-in), server (at start-up), both or none. Without a value shows the current choice"),
        ("Installa il driver dello schermo virtuale (Windows, modalità Nascosto)", "Installs the virtual screen driver (Windows, Hidden mode)"),
        ("Installa un pacchetto come fa l'aggiornamento automatico (staccato da questo processo)", "Installs a package like the automatic update does (detached from this process)"),
        ("Pacchetto (.exe, .deb o .pkg)", "Package (.exe, .deb or .pkg)"),
        ("Resta aperto per questi secondi dopo l'avvio (prove)", "Stays open for these seconds after starting it (tests)"),
        ("File .inf del pacchetto firmato", ".inf file of the signed package"),
        ("Strumento per creare il dispositivo (nefconc.exe)", "Tool to create the device (nefconc.exe)"),
        ("Aggiornamenti (sul server)", "Updates (on the server)"),
        ("Versione attuale, ultima disponibile, pacchetti pronti", "Current version, latest available, packages ready"),
        ("Controlla adesso", "Check now"),
        ("Installa adesso la versione scaricata", "Install the downloaded version now"),
        ("Cambia le impostazioni", "Change the settings"),
        ("Chiedi prima di installare (altrimenti automatico)", "Ask before installing (otherwise automatic)"),
        ("Token GitHub in sola lettura (\"\" per toglierlo; serve solo con repository privato)", "Read-only GitHub token (\"\" to remove it; only needed with a private repository)"),
        ("Installa anche mentre i dispositivi sono in uso", "Install even while devices are in use"),
        ("Scollega tutto: rilascia i dispositivi presi dalla finestra di LanUSB e mette in pausa i preferiti fino al prossimo accesso", "Disconnect all: releases the devices taken by the LanUSB window and pauses favorites until the next sign-in"),
        ("Preferiti: dispositivi collegati in USB fisico a ogni accesso e ricollegati se cadono. Senza argomenti li elenca", "Favorites: devices connected as physical USB at every sign-in and reconnected if they drop. Without arguments lists them"),
        ("Aggiunge il dispositivo (nome, parte del nome o chiave)", "Adds the device (name, part of the name or key)"),
        ("Toglie il dispositivo", "Removes the device"),
        ("Riprende i preferiti dopo «Scollega tutto»", "Resumes favorites after \"Disconnect all\""),
        ("Apre «Stampa immagini» di Windows per una foto (lo usa il server per «Stampa con LanUSB»: la finestra arriva sul client)", "Opens the Windows \"Print Pictures\" window for a photo (used by the server for \"Print with LanUSB\": the window comes to the client)"),
        ("Apre un'App remota (è il comando delle icone sul desktop): la finestra del programma arriva su questo PC", "Opens a remote app (it is the command of the desktop icons): the program's window comes to this PC"),
        ("Identificativo o nome del programma", "ID or name of the program"),
        ("Apri il programma sullo schermo del server invece di trasmetterlo qui", "Open the program on the server's screen instead of streaming it here"),
        ("Diagnostica: controlla quello che serve a LanUSB su questo PC e dice cosa fare", "Diagnostics: checks what LanUSB needs on this PC and says what to do"),
        ("Risultato in JSON", "Result as JSON"),
        ("Ripara i problemi trovati (tutti, o quelli indicati separati da virgole, es. service,pkg:ffmpeg). Serve l'amministratore", "Repairs the problems found (all of them, or the ones given separated by commas, e.g. service,pkg:ffmpeg). Needs administrator rights"),
        ("Interfaccia grafica (finestra di LanUSB)", "Graphical interface (LanUSB window)"),
        ("Pagina da aprire: dispositivi, programmi, attivita, principali, postazioni, aggiornamenti, impostazioni, diagnostica, app/ID", "Page to open: dispositivi, programmi, attivita, principali, postazioni, aggiornamenti, impostazioni, diagnostica, app/ID"),
        ("Server da usare", "Server to use"),
        ("Non aprire la finestra: stampa l'indirizzo", "Do not open the window: print the address"),
        ("Apri la pagina di stampa con questi file (menu «Stampa con LanUSB»)", "Open the print page with these files (\"Print with LanUSB\" menu)"),
        ("Apri «Invia a un PC» con questi file (menu «Invia a» di Windows)", "Open \"Send to a PC\" with these files (Windows \"Send to\" menu)"),
        ("Più foto sul vetro: ognuna trovata, raddrizzata e salvata a parte (con --out: la cartella dove metterle)", "Several photos on the glass: each one found, straightened and saved separately (with --out: the folder to put them in)"),
        ("Per OBS e programmi di registrazione: pagina e indirizzo locali (http://127.0.0.1:PORTA/ e /video.mjpeg). Porta facoltativa", "For OBS and recording programs: local page and address (http://127.0.0.1:PORT/ and /video.mjpeg). Port optional"),
        ("Audio in rete: il microfono, la scheda audio o la scheda di acquisizione del server su questo PC", "Network audio: the server's microphone, sound card or capture card on this PC"),
        ("Dove: «speakers» (altoparlanti, predefinito), «mic» (microfono virtuale «LanUSB Microfono» per Zoom, Teams, OBS…), un file .wav o il nome di un'uscita audio di questo PC", "Where: \"speakers\" (default), \"mic\" (virtual microphone \"LanUSB Microfono\" for Zoom, Teams, OBS…), a .wav file or the name of an audio output of this PC"),
        ("Per OBS e VLC: indirizzo locale http://127.0.0.1:PORTA/audio.wav", "For OBS and VLC: local address http://127.0.0.1:PORT/audio.wav"),
        ("Campioni al secondo (predefinito 48000)", "Samples per second (default 48000)"),
        ("Canali (predefinito 2)", "Channels (default 2)"),
        ("Pacchetto dei log di tutti i PC, e dove inviarlo", "Log package of all PCs, and where to send it"),
        ("Raccoglie i log del server e dei client accesi in un file ZIP", "Collect the logs of the server and of the running clients in a ZIP file"),
        ("File (o cartella) dove salvarlo", "File (or folder) to save it to"),
        ("Non inviarlo, anche se è impostata una destinazione", "Do not send it, even if a destination is set"),
        ("Sul server: repository GitHub privato a cui inviarli (il token si scrive quando viene chiesto, mai nel comando)", "On the server: private GitHub repository to send them to (type the token when asked, never in the command)"),
        ("proprietario/nome del repository", "owner/name of the repository"),
        ("Invio automatico", "Automatic sending"),
        ("Smette di inviare e dimentica il token", "Stop sending and forget the token"),
        ("Debian: PC usato solo come server. «on» spegne i servizi che non servono (aggiornamenti dei programmi in background, firmware, modem, ricerca di stampanti in rete, indicizzazione dei file...), «off» li riaccende come prima. Senza valore mostra cosa è spento", "Debian: PC used only as a server. \"on\" turns off the services that are not needed (background program updates, firmware, modems, network printer search, file indexing...), \"off\" turns them back on as before. With no value it shows what is off"),
        ("Con «on»: dal prossimo avvio niente desktop (terminale e SSH)", "With \"on\": no desktop from the next start (terminal and SSH)"),
        ("Pagina da aprire: dispositivi, programmi, attivita, server, client, aggiornamenti, impostazioni, diagnostica, app/ID", "Page to open: dispositivi (devices), programmi (programs), attivita (activity), server, client, aggiornamenti (updates), impostazioni (settings), diagnostica (diagnostics), app/ID"),
        ("Alla fine toglie le foto (copie mandate dal client)", "Remove the photos at the end (copies sent by the client)"),
    ];
}

fn parse_kind(s: &str) -> Result<DeviceKind, String> {
    serde_json::from_value(serde_json::Value::String(s.to_string()))
        .map_err(|_| lanusb_core::tr!("tipi", "types").to_string() + ": printer, scanner, webcam, still_camera, storage, audio, input, other")
}

fn parse_priority(s: &str) -> Result<(String, Priority), String> {
    let (name, p) = s.split_once('=').ok_or(lanusb_core::tr!("formato: NOME=low|normal|high", "format: NAME=low|normal|high"))?;
    let p = match p.to_ascii_lowercase().as_str() {
        "low" | "bassa" => Priority::Low,
        "normal" | "normale" => Priority::Normal,
        "high" | "alta" => Priority::High,
        _ => return Err(lanusb_core::tr!("priorità: low, normal, high", "priority: low, normal, high").into()),
    };
    Ok((name.to_string(), p))
}

fn default_data_dir() -> PathBuf {
    lanusb::config::data_dir()
}

fn host_backend(choice: BackendChoice) -> anyhow::Result<(Arc<dyn HostBackend>, bool)> {
    use lanusb_core::backend::{linux::LinuxHostBackend, macos::MacHostBackend, usbipd::UsbipdBackend};
    Ok(match choice {
        BackendChoice::Usbipd => (Arc::new(UsbipdBackend::default()), true),
        BackendChoice::Linux => (Arc::new(LinuxHostBackend::default()), false),
        BackendChoice::Mock => (Arc::new(MockBackend::sample_lab()), true),
        BackendChoice::Auto if cfg!(windows) => (Arc::new(UsbipdBackend::default()), true),
        BackendChoice::Auto if cfg!(target_os = "linux") => (Arc::new(LinuxHostBackend::default()), false),
        BackendChoice::Auto if cfg!(target_os = "macos") => (Arc::new(MacHostBackend::default()), true),
        BackendChoice::Auto => bail!("{}", lanusb_core::tr!("su questo sistema LanUSB funziona solo come client (client)", "on this system LanUSB only works as a client (client)")),
    })
}

/// CTRL+C, oppure arresto del servizio (SIGTERM su Linux/Debian, systemd).
async fn ctrl_c() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// Il programma gira in un thread con una pila ampia: su Windows quella
/// del thread server è di 1 MB e i comandi più ricchi la superano.
pub fn main() -> anyhow::Result<()> {
    lanusb::language::init();
    lanusb::usersession::run_if_asked();
    lanusb::apradio::run_if_asked();
    const STACK: usize = 16 << 20;
    std::thread::Builder::new()
        .name("lanusb-main".into())
        .stack_size(STACK)
        .spawn(|| tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(8 << 20).build()?.block_on(run()))?
        .join()
        .unwrap_or_else(|_| Err(anyhow::anyhow!("errore interno")))
        .inspect_err(|e| lanusb::logfile::line("ERROR", &format!("uscita con errore: {e:#}")))
}

/// Che cosa fare senza argomenti (finestra solo su Windows).
#[cfg_attr(not(windows), allow(dead_code))]
enum NoArgs {
    /// Come sempre (aiuto della riga di comando).
    Help,
    /// Aprire la finestra di LanUSB.
    Gui,
    /// Ha già aperto la finestra `lanusbw.exe`: uscire.
    HandedOff,
}

/// Senza argomenti, aperto con un doppio clic (anche da un collegamento):
/// la finestra di LanUSB. `lanusbw.exe` non ha terminale, quindi apre sempre
/// la finestra; `lanusb.exe` solo se il terminale l'ha aperto Windows per lui
/// (da un prompt dei comandi mostra l'aiuto come sempre).
fn no_args() -> NoArgs {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().unwrap_or_default();
        if exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("lanusbw")) {
            return NoArgs::Gui;
        }
        // Un solo processo collegato al terminale: l'ha creato Windows per noi.
        let mut ids = [0u32; 2];
        // SAFETY: buffer e lunghezza corrispondono.
        if unsafe { windows_sys::Win32::System::Console::GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) } == 1 {
            let w = exe.with_file_name("lanusbw.exe");
            if w.exists() && std::process::Command::new(&w).arg("gui").spawn().is_ok() {
                return NoArgs::HandedOff;
            }
            return NoArgs::Gui;
        }
    }
    NoArgs::Help
}

async fn run() -> anyhow::Result<()> {
    let mut argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if argv.len() == 1 {
        match no_args() {
            NoArgs::Help => {}
            NoArgs::Gui => argv.push("gui".into()),
            NoArgs::HandedOff => return Ok(()),
        }
    }
    // Log su file: tipo di processo dal primo argomento.
    let first = argv.iter().skip(1).map(|a| a.to_string_lossy()).find(|a| !a.starts_with('-')).map(|a| a.into_owned()).unwrap_or_default();
    let kind = match first.as_str() {
        "service" | "server" => lanusb::logfile::Kind::Service,
        "agent" => lanusb::logfile::Kind::Agent,
        "gui" => lanusb::logfile::Kind::Gui,
        _ => lanusb::logfile::Kind::Cli,
    };
    let what = match first.as_str() {
        "" => "lanusb",
        "service" if !lanusb::supervise::is_worker() && std::env::var_os("LANUSB_NO_SUPERVISOR").is_none() => "supervisore",
        f => f,
    };
    // Chiuso dall'utente: l'attività di Windows lo rilancia ogni minuto, ma
    // resta chiuso (senza riempire i log).
    if first == "agent" && lanusb::closed::closed() {
        return Ok(());
    }
    lanusb::logfile::init(kind, what);

    // Pulsante di una notifica di Windows: `lanusbw.exe "lanusb://…"`.
    if let Some(u) = argv.get(1).map(|a| a.to_string_lossy().into_owned()).filter(|a| a.to_ascii_lowercase().starts_with("lanusb:")) {
        return lanusb::notify::handle_url(&u).await;
    }

    match Cli::from_arg_matches(&localized_command().get_matches_from(argv)).unwrap_or_else(|e| e.exit()).cmd {
        Cmd::Server { bind, name, data_dir, backend } => {
            run_server(&bind, name, data_dir, backend, false, ctrl_c()).await?;
        }

        Cmd::Service if !lanusb::supervise::is_worker() && std::env::var_os("LANUSB_NO_SUPERVISOR").is_none() => {
            // Il lavoro lo fa un processo figlio, riavviato se cade o si blocca.
            let health = || {
                let c = lanusb::config::InstallConfig::load();
                let server = c.role.clone().unwrap_or(Role::Server).server() && (c.role.is_none() || c.starts_server());
                server.then(|| format!("http://127.0.0.1:{}/api/v1/hello?nonce=supervisore", lanusb::server_admin::local_control_port()))
            };
            // Firewall rimesso a posto a ogni avvio (come SYSTEM): regole
            // tolte o bloccate dopo l'installazione non fermano più i client.
            #[cfg(windows)]
            std::thread::spawn(|| {
                use lanusb_core::system_changes as sc;
                let c = lanusb::config::InstallConfig::load();
                let (Some(role), Some(dir)) = (c.role.clone(), std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from))) else { return };
                let mut journal = sc::Journal::load(&lanusb::net::Connector::system().data_dir);
                let net = lanusb::server_admin::ServerSettings::system().net_ports();
                let inst = sc::WinInstall { dir, role, keep_awake: c.keep_awake, vpn_networks: c.vpn_networks.clone(), net };
                for l in sc::windows_firewall(&sc::RealSys, &inst, &mut journal) {
                    if l.starts_with('✗') { tracing::warn!("firewall: {l}") } else if l.starts_with('✓') { tracing::info!("firewall: {l}") }
                }
            });
            lanusb::supervise::run(health, ctrl_c()).await?;
        }

        Cmd::Service => {
            // Avviato all'accensione dal sistema (attività pianificata come
            // SYSTEM su Windows, systemd su Debian, launchd su macOS).
            let cfg = lanusb::config::InstallConfig::load();
            let role = cfg.role.clone().unwrap_or(Role::Server);
            tracing::info!("servizio LanUSB {} · ruolo {role:?}", lanusb_core::update::Version::current());
            let connector = lanusb::net::Connector::system();
            tracing::info!("identificativo di questo PC: {}", lanusb_core::identity::Identity::load_or_create(&connector.data_dir)?.id());
            lanusb_core::identity::KnownServers::share_with_users(&connector.data_dir);
            // Ruolo cambiato dalle Impostazioni: questo processo si chiude e
            // il supervisore lo riapre con quello nuovo.
            if cfg.role.is_some() {
                let was = cfg.role.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        let now = lanusb::config::InstallConfig::load().role;
                        if now.is_some() && now != was {
                            tracing::info!("ruolo cambiato: il servizio riparte come {now:?}");
                            std::process::exit(0);
                        }
                    }
                });
            }
            if role.server() {
                // Anche postazione: abbinamenti e indirizzi dei principali.
                let keep = role.client().then(|| tokio::spawn(async move { connector.maintain(std::future::pending::<()>()).await }));
                if cfg.role.is_some() && !cfg.starts_server() {
                    // Avvio automatico del principale spento: parte quando
                    // lo si riaccende dalle impostazioni.
                    tracing::info!("avvio automatico del server spento: in attesa");
                    let wait = async {
                        while !lanusb::config::InstallConfig::load().starts_server() {
                            tokio::time::sleep(Duration::from_secs(5)).await;
                        }
                    };
                    tokio::select! {
                        _ = wait => {}
                        _ = ctrl_c() => return Ok(()),
                    }
                }
                let st = lanusb::server_admin::ServerSettings::system();
                st.apply_upstream_env();
                run_server(&st.bind(), None, None, BackendChoice::Auto, cfg!(windows), ctrl_c()).await?;
                if let Some(k) = keep {
                    k.abort();
                }
            } else {
                tokio::select! {
                    _ = connector.maintain(std::future::pending::<()>()) => {}
                    _ = lanusb::updater::follow_servers(default_data_dir(), std::future::pending::<()>()) => {}
                    _ = ctrl_c() => {}
                }
            }
        }

        Cmd::Agent => run_agent().await?,

        Cmd::Id => {
            let c = lanusb::net::Connector::system();
            let id = lanusb_core::identity::Identity::load_or_create(&c.data_dir)?;
            println!("{} · {}", c.client_name, id.id());
        }

        Cmd::Camera { device, action, server, name } => {
            let name = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            match action {
                CameraAction::List => {
                    let info = api.camera_info(&d.key.0, &name).await?;
                    if let Some(e) = info.error.filter(|_| info.files.is_empty()) {
                        anyhow::bail!("{e}");
                    }
                    println!("{} · {}", d.name, info.model.as_deref().unwrap_or("?"));
                    for f in &info.files {
                        println!("{:>10}  {}", lanusb::format::size(f.size), f.path);
                    }
                    println!("{}", lanusb_core::tr!(format!("{} file", info.files.len()), format!("{} files", info.files.len())));
                }
                CameraAction::Get { files, last, new, out } => {
                    let info = api.camera_info(&d.key.0, &name).await?;
                    let dir = out.unwrap_or_else(|| PathBuf::from("."));
                    let mut pick: Vec<&lanusb::camera::CameraFile> = info.files.iter().filter(|f| files.iter().any(|w| *w == f.path || *w == f.name)).collect();
                    if let Some(n) = last {
                        pick.extend(info.files.iter().take(n));
                    }
                    if new {
                        pick.extend(lanusb::camera::missing_in(&info.files, &dir));
                    }
                    let mut seen = std::collections::HashSet::new();
                    pick.retain(|f| seen.insert(f.path.as_str()));
                    if pick.is_empty() && new && files.is_empty() && last.is_none() {
                        println!("{}", lanusb_core::tr!("Nessuna foto nuova: la cartella le ha già tutte.", "No new photos: the folder already has them all."));
                        return Ok(());
                    }
                    if pick.is_empty() {
                        anyhow::bail!("{}", lanusb_core::tr!(format!("nessuna foto scelta: indica i nomi (vedi «lanusb camera {device} list»), --last N o --new"), format!("no photo chosen: give the names (see “lanusb camera {device} list”), --last N or --new")));
                    }
                    std::fs::create_dir_all(&dir)?;
                    for f in pick {
                        let dest = dir.join(lanusb::format::safe_file_name(&f.name));
                        let n = api.camera_get(&d.key.0, &name, &f.path, &dest).await?;
                        println!("{} ({})", dest.display(), lanusb::format::size(n));
                    }
                }
                CameraAction::Shoot { out } => {
                    let (bytes, remote) = api.camera_capture(&d.key.0, &name).await?;
                    let path = out.unwrap_or_else(|| PathBuf::from(lanusb::format::safe_file_name(&remote)));
                    std::fs::write(&path, &bytes).with_context(|| lanusb_core::tr!(format!("non riesco a salvare {}", path.display()), format!("cannot save {}", path.display())))?;
                    println!("{}", lanusb_core::tr!(format!("Foto salvata in {} ({} KB).", path.display(), bytes.len() / 1024), format!("Photo saved to {} ({} KB).", path.display(), bytes.len() / 1024)));
                }
                CameraAction::Settings { changes } => {
                    let mut map = std::collections::BTreeMap::new();
                    for c in &changes {
                        let (k, v) = c.split_once('=').ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!(format!("«{c}»: scrivi nome=valore, per esempio iso=400"), format!("“{c}”: write name=value, for example iso=400"))))?;
                        map.insert(k.trim().to_string(), v.trim().to_string());
                    }
                    let list = if map.is_empty() { api.camera_settings(&d.key.0, &name).await? } else { api.camera_set_settings(&d.key.0, &name, &map).await? };
                    if list.is_empty() {
                        println!("{}", lanusb_core::tr!("La fotocamera non offre impostazioni di scatto.", "The camera offers no shooting settings."));
                    }
                    for st in list {
                        let lock = if st.readonly { lanusb_core::tr!(" (sola lettura)", " (read-only)") } else { "" };
                        println!("{:<22} {:<12} {}{lock}", st.name, st.value, st.label);
                        if !st.choices.is_empty() && !st.readonly {
                            println!("{:<22} {}", "", st.choices.join("  "));
                        }
                    }
                }
            }
        }

        Cmd::Scan { device, server, out, dpi, color, format, source, deep, preview, photos, duplex, skip_blank, ready, name } => {
            use lanusb_core::autoshare::scan::{ColorMode, ScanFormat, ScanSettings, ScanSource};
            let name = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let settings = ScanSettings {
                source: match source {
                    SourceArg::Flatbed => ScanSource::Flatbed,
                    SourceArg::Transparency => ScanSource::Transparency,
                    SourceArg::Feeder => ScanSource::Feeder,
                },
                dpi,
                color: match color {
                    ColorArg::Color => ColorMode::Color,
                    ColorArg::Gray => ColorMode::Gray,
                    ColorArg::Bw => ColorMode::BlackWhite,
                },
                bit_depth: if deep { 16 } else { 8 },
                area: None,
                format: match format {
                    FormatArg::Tiff => ScanFormat::Tiff,
                    FormatArg::Png => ScanFormat::Png,
                    FormatArg::Jpg => ScanFormat::Jpeg,
                    FormatArg::Pdf => ScanFormat::Pdf,
                },
                preview,
                split: photos,
                duplex,
                skip_blank,
            };
            if photos && !api.info().await?.features.iter().any(|f| f == "scan-split") {
                bail!("{}", lanusb_core::tr!("per separare le foto il server va aggiornato a LanUSB 0.4.3", "to separate the photos the server needs LanUSB 0.4.3"));
            }
            let job = client::run_scan_job(
                &api,
                &d.key.0,
                &name,
                &settings,
                move |_| {
                    Box::pin(async move {
                        if ready {
                            return true;
                        }
                        println!("{}", lanusb_core::tr!("Tocca a te: metti l'originale sullo scanner e premi Invio (oppure scrivi «no» per annullare).", "Your turn: put the original on the scanner and press Enter (or type “no” to cancel)."));
                        tokio::task::spawn_blocking(|| {
                            let mut line = String::new();
                            std::io::stdin().read_line(&mut line).is_ok() && !line.trim().eq_ignore_ascii_case("no")
                        })
                        .await
                        .unwrap_or(false)
                    })
                },
                |j| match (&j.state, j.position) {
                    (lanusb_core::autoshare::jobs::JobState::Queued, Some(p)) => println!("{}", lanusb_core::tr!(format!("In coda: posizione {p}."), format!("Queued: position {p}."))),
                    (lanusb_core::autoshare::jobs::JobState::Running, _) => println!("{}", lanusb_core::tr!("Scansione in corso...", "Scanning...")),
                    _ => {}
                },
            )
            .await?;
            // Più file: foto separate o fogli dell'alimentatore.
            if photos || job.files.len() > 1 {
                let dir = out.unwrap_or_else(|| PathBuf::from("."));
                std::fs::create_dir_all(&dir).with_context(|| lanusb_core::tr!(format!("non riesco a creare {}", dir.display()), format!("cannot create {}", dir.display())))?;
                for n in 1..=job.files.len().max(1) {
                    let (bytes, file) = api.job_photo(job.id, &name, n).await?;
                    let path = dir.join(lanusb::jobs::safe_name(&file));
                    std::fs::write(&path, &bytes).with_context(|| lanusb_core::tr!(format!("non riesco a salvare {}", path.display()), format!("cannot save {}", path.display())))?;
                    println!("{} ({} KB)", path.display(), bytes.len() / 1024);
                }
                return Ok(());
            }
            let (bytes, remote_name) = api.job_result(job.id, &name).await?;
            let path = out.unwrap_or_else(|| PathBuf::from(format!("{}-{}", lanusb_core::tr!("scansione", "scan"), remote_name)));
            std::fs::write(&path, &bytes).with_context(|| lanusb_core::tr!(format!("non riesco a salvare {}", path.display()), format!("cannot save {}", path.display())))?;
            println!("{}", lanusb_core::tr!(format!("Scansione salvata in {} ({} KB).", path.display(), bytes.len() / 1024), format!("Scan saved to {} ({} KB).", path.display(), bytes.len() / 1024)));
        }

        Cmd::Print { device, file, server, copies, preset, media, fit, options, no_wait, name } => {
            use lanusb_core::autoshare::print::{FitMode, PrintSettings};
            let name = name.unwrap_or_else(client::default_client_name);
            let data = std::fs::read(&file).with_context(|| lanusb_core::tr!(format!("non riesco a leggere {}", file.display()), format!("cannot read {}", file.display())))?;
            let mut opts = std::collections::BTreeMap::new();
            for o in options {
                let (k, v) = o.split_once('=').with_context(|| lanusb_core::tr!(format!("opzione «{o}»: serve CHIAVE=VALORE"), format!("option “{o}”: KEY=VALUE needed")))?;
                opts.insert(k.trim().to_string(), v.trim().to_string());
            }
            let settings = PrintSettings { copies, preset, media, fit: Some(if fit { FitMode::Fit } else { FitMode::Fill }), options: opts };
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let fname = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| lanusb_core::tr!("documento", "document").into());
            let mut job = api.print(&d.key.0, &name, &fname, &settings, data).await?;
            println!("{}", lanusb_core::tr!(format!("Inviato a {}: {}.", d.name, job.title), format!("Sent to {}: {}.", d.name, job.title)));
            if !no_wait {
                use lanusb_core::autoshare::jobs::JobState;
                let mut last = None;
                loop {
                    let label = format!("{:?}{:?}", job.state, job.position);
                    if last.as_ref() != Some(&label) {
                        match (&job.state, job.position) {
                            (JobState::Queued, Some(p)) => println!("{}", lanusb_core::tr!(format!("In coda: posizione {p}."), format!("Queued: position {p}."))),
                            (JobState::Running, _) => println!("{}", lanusb_core::tr!("In stampa...", "Printing...")),
                            _ => {}
                        }
                        last = Some(label);
                    }
                    match &job.state {
                        JobState::Done => {
                            println!("{}", lanusb_core::tr!("Stampato.", "Printed."));
                            break;
                        }
                        JobState::Failed { error } => bail!("{}", lanusb_core::tr!(format!("stampa non riuscita: {error}"), format!("print failed: {error}"))),
                        JobState::Cancelled => bail!("{}", lanusb_core::tr!("stampa annullata", "print cancelled")),
                        _ => tokio::time::sleep(Duration::from_millis(700)).await,
                    }
                    job = api.job(job.id).await?;
                }
            }
        }

        Cmd::Webcam { device, server, snapshot, record, to, fps, serve, name } => {
            let name = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            if let Some(path) = snapshot {
                let jpg = api.snapshot(&d.key.0, &name).await?;
                std::fs::write(&path, jpg)?;
                println!("{}", lanusb_core::tr!(format!("Immagine salvata in {}.", path.display()), format!("Image saved to {}.", path.display())));
                return Ok(());
            }
            if let Some(port) = serve {
                let stop = async {
                    let _ = tokio::signal::ctrl_c().await;
                };
                let offer = lanusb::obs::Offer { video: true, audio: d.services.iter().any(|x| x == "audio") };
                return lanusb::obs::serve(api, &d.key.0, &name, &d.name, offer, port, stop).await;
            }
            if record.is_none() && to.is_none() {
                bail!("{}", lanusb_core::tr!("indica --snapshot FILE, --record FILE, --to virtual oppure --serve (per OBS; per vedere la webcam usa l'interfaccia: lanusb gui)", "give --snapshot FILE, --record FILE, --to virtual or --serve (for OBS; to watch the webcam use the interface: lanusb gui)"));
            }
            let mut file = match &record {
                Some(p) => Some(std::fs::File::create(p).with_context(|| lanusb_core::tr!(format!("non riesco a creare {}", p.display()), format!("cannot create {}", p.display())))?),
                None => None,
            };
            let mut sink = match &to {
                Some(dev) => {
                    let s = lanusb::vcam::open(dev)?;
                    println!("{}", lanusb_core::tr!(format!("Webcam {} disponibile come «{}» (CTRL+C per fermare).", d.name, s.label()), format!("Webcam {} available as “{}” (CTRL+C to stop).", d.name, s.label())));
                    Some(s)
                }
                None => None,
            };
            // Registrazione: il flusso originale in MJPEG. Webcam virtuale:
            // trasmissione adattiva, compressa nel chip video se si può.
            let opts = if file.is_some() {
                client::VideoOpts { fps, adaptive: false, ..Default::default() }
            } else {
                client::VideoOpts { fps, accept: lanusb::vcam::accepts(), max_height: Some(lanusb::vcam::MAX_HEIGHT), adaptive: true }
            };
            let feed = api.video_feed(&d.key.0, &name, &opts).await?;
            let (mut rx, stats) = (feed.rx, feed.stats);
            let mut follow = lanusb::look::Follow::new(&d.key.0);
            if let Some(s) = sink.as_mut() {
                s.look(follow.now);
            }
            let mut frames = 0u64;
            let mut shown_info: Option<String> = None;
            loop {
                let f = tokio::select! {
                    f = rx.recv() => f,
                    _ = ctrl_c() => None,
                };
                let Some(f) = f else { break };
                frames += 1;
                let t = std::time::Instant::now();
                use std::io::Write;
                if let Some(w) = file.as_mut() {
                    w.write_all(&f.data)?;
                }
                if let Some(s) = sink.as_mut() {
                    if follow.poll() {
                        s.look(follow.now);
                    }
                    s.frame(&f)?;
                }
                stats.shown(t.elapsed());
                // Cambio di gradino o di codec: una riga per saperlo.
                let now = format!("{} {}", f.codec.label(), f.size.map(|(w, h)| format!("{w}x{h}")).unwrap_or_default());
                if f.key && shown_info.as_deref() != Some(now.as_str()) {
                    println!("Video: {now}");
                    shown_info = Some(now);
                }
            }
            drop(sink);
            println!("{}", lanusb_core::tr!(format!("Fermato dopo {frames} immagini."), format!("Stopped after {frames} frames.")));
        }

        Cmd::Audio { device, server, to, serve, rate, channels, name, stop_on_stdin_close } => {
            let name = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            if !d.services.iter().any(|x| x == "audio") {
                bail!("{}", lanusb_core::tr!(format!("{} non offre audio in rete (è condiviso in AutoShare e ha un ingresso audio?)", d.name), format!("{} offers no network audio (is it shared with AutoShare and does it have an audio input?)", d.name)));
            }
            let stop = async move {
                if stop_on_stdin_close {
                    stdin_closed().await;
                } else {
                    let _ = tokio::signal::ctrl_c().await;
                }
            };
            if let Some(port) = serve {
                let offer = lanusb::obs::Offer { video: d.services.iter().any(|x| x == "video"), audio: true };
                return lanusb::obs::serve(api, &d.key.0, &name, &d.name, offer, port, stop).await;
            }
            let wanted = lanusb_core::audio::AudioFormat::from_query(rate, channels, None);
            lanusb::listen::run(&api, &d.key.0, &d.name, &name, lanusb::listen::Target::parse(&to), wanted, stop).await?;
        }

        Cmd::Drive { device, vol, letter, server, name, release_on_stdin_close } => {
            let me = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let stop = async move {
                if release_on_stdin_close {
                    tokio::select! {
                        _ = ctrl_c() => {}
                        _ = stdin_closed() => {}
                    }
                } else {
                    let _ = ctrl_c().await;
                }
            };
            lanusb::drive::run(api, d.key.0.clone(), me, vol.max(1) - 1, d.name.clone(), letter, stop).await?;
        }
        Cmd::Files { device, path, get, out, put, rm, recursive, mkdir, rename, to, eject, vol, server, name } => {
            let me = name.unwrap_or_else(client::default_client_name);
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let key = d.key.0.as_str();
            let v = vol.max(1) - 1;
            let dir = path.clone().unwrap_or_default();
            let join = |dir: &str, name: &str| if dir.trim_matches('/').is_empty() { name.to_string() } else { format!("{}/{name}", dir.trim_end_matches('/')) };
            if eject {
                api.eject(key, &me).await?;
                println!("{}", lanusb_core::tr!(format!("✓ {}: si può staccare dal server.", d.name), format!("✓ {}: it can be unplugged from the server.", d.name)));
            } else if let Some(p) = get {
                let file = p.rsplit('/').next().unwrap_or(&p).to_string();
                let dest = match out {
                    Some(o) if o.is_dir() => o.join(&file),
                    Some(o) => o,
                    None => PathBuf::from(&file),
                };
                let n = api.file_get(key, &me, v, &p, &dest).await?;
                println!("✓ {} ({} KB)", dest.display(), n.div_ceil(1024));
            } else if !put.is_empty() {
                for f in &put {
                    let fname = f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    let e = api.file_put(key, &me, v, &join(&dir, &fname), f).await?;
                    println!("✓ {} ({} KB)", join(&dir, &e.name), e.size.div_ceil(1024));
                }
            } else if let Some(p) = rm {
                api.file_delete(key, &me, v, &p, recursive).await?;
                println!("✓ {p}");
            } else if let Some(p) = mkdir {
                api.mkdir(key, &me, v, &p).await?;
                println!("✓ {p}/");
            } else if let Some(p) = rename {
                let to = to.context(lanusb_core::tr!("manca --to con il nuovo nome", "--to with the new name is missing"))?;
                api.rename(key, &me, v, &p, &to).await?;
                println!("✓ {p} → {to}");
            } else {
                let info = api.storage(key, &me).await?;
                let gb = |b: u64| format!("{:.1} GB", b as f64 / 1e9);
                for (i, vl) in info.volumes.iter().enumerate() {
                    let label = if vl.label.is_empty() { d.name.clone() } else { vl.label.clone() };
                    let mark = if i == v { "▸" } else { " " };
                    println!("{}", lanusb_core::tr!(format!("{mark} {} · {label} · {} · {} liberi su {}{}", i + 1, vl.fs, gb(vl.free), gb(vl.total), if info.read_only { " · sola lettura" } else { "" }), format!("{mark} {} · {label} · {} · {} free of {}{}", i + 1, vl.fs, gb(vl.free), gb(vl.total), if info.read_only { " · read-only" } else { "" })));
                }
                let l = api.files(key, &me, v, &dir).await?;
                println!("/{}", l.path);
                if l.entries.is_empty() {
                    println!("{}", lanusb_core::tr!("  (vuota)", "  (empty)"));
                }
                for e in l.entries {
                    if e.dir {
                        println!("  📁 {}/", e.name);
                    } else {
                        println!("  📄 {}  ({} KB)", e.name, e.size.div_ceil(1024));
                    }
                }
            }
        }

        Cmd::Jobs { device, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let jobs = api.jobs(&d.key.0).await?;
            if jobs.is_empty() {
                println!("{}", lanusb_core::tr!(format!("Nessun lavoro su {}.", d.name), format!("No jobs on {}.", d.name)));
            }
            for j in jobs {
                println!("{}  ·  {}  ·  {}", j.client, j.title, format::job_state(&j));
            }
        }

        Cmd::Discover => {
            let c = lanusb::net::Connector::system();
            let known = c.known();
            let found = c.search().await;
            if found.is_empty() {
                println!("{}", lanusb_core::tr!("Nessun server LanUSB trovato in rete.", "No LanUSB server found on the network."));
            }
            for f in &found {
                let state = match known.get(&f.reply.id) {
                    Some(k) if k.public_key == f.reply.public_key => lanusb_core::tr!("abbinato", "paired"),
                    Some(_) => lanusb_core::tr!("ATTENZIONE: stesso ID con chiave diversa", "WARNING: same ID with a different key"),
                    None => lanusb_core::tr!("non abbinato", "not paired"),
                };
                println!("{}  ·  {}  ·  {}  ·  LanUSB {}  ·  {state}", f.reply.name, f.reply.id, f.address(), f.reply.version);
            }
        }

        Cmd::Pair { server, name, wait } => {
            let mut c = lanusb::net::Connector::system();
            if let Some(n) = name {
                c.client_name = n;
            }
            let me = lanusb_core::identity::Identity::load_or_create(&c.data_dir)?;
            let h = c
                .pair(server.as_deref(), Duration::from_secs(wait * 60), |h, r| {
                    println!("{}", lanusb_core::tr!(format!("Server: {} · {}", h.name, h.id), format!("Server: {} · {}", h.name, h.id)));
                    println!("{}", lanusb_core::tr!(format!("Questo client: {} · {}", r.name, me.id()), format!("This client: {} · {}", r.name, me.id())));
                    println!("{}", lanusb_core::tr!(format!("Codice di abbinamento: {}", r.code), format!("Pairing code: {}", r.code)));
                    if r.status == lanusb_core::identity::ClientStatus::Pending {
                        println!("{}", lanusb_core::tr!("\nIn attesa di approvazione sul server (deve mostrare lo stesso codice)...", "\nWaiting for approval on the server (it must show the same code)..."));
                    }
                })
                .await?;
            println!("{}", lanusb_core::tr!(format!("Abbinata a «{}». Da ora si ricollega da sola anche se cambia indirizzo.", h.name), format!("Paired with “{}”. From now on it reconnects on its own even if the address changes.", h.name)));
        }

        Cmd::Servers => {
            let known = lanusb::net::Connector::system().known();
            if known.servers.is_empty() {
                println!("{}", lanusb_core::tr!("Nessun server abbinato. Cerca con «lanusb discover», abbina con «lanusb pair <nome>».", "No server paired. Search with “lanusb discover”, pair with “lanusb pair <name>”."));
            }
            for k in &known.servers {
                let star = if known.last_used.as_deref() == Some(&k.id) { lanusb_core::tr!("  (predefinito)", "  (default)") } else { "" };
                println!("{}", lanusb_core::tr!(format!("{}  ·  {}  ·  ultimo indirizzo {}{star}", k.name, k.id, k.last_addr), format!("{}  ·  {}  ·  last address {}{star}", k.name, k.id, k.last_addr)));
            }
        }

        Cmd::Forget { server } => {
            let k = lanusb::net::Connector::system().forget(&server)?;
            println!("{}", lanusb_core::tr!(format!("Server «{}» dimenticato.", k.name), format!("Server “{}” forgotten.", k.name)));
        }

        Cmd::Send { to, files, text, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let me = client::default_client_name();
            let to: Vec<String> = to.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect();
            if let Some(t) = &text {
                api.post_send(&me, &to, Err(t), |_, _| {}).await?;
                println!("{}", lanusb_core::tr!(format!("Mandato a {}.", to.join(", ")), format!("Sent to {}.", to.join(", "))));
            }
            if text.is_none() && files.is_empty() {
                bail!(lanusb_core::tr!("indica i file da mandare o --text", "give the files to send or --text"));
            }
            for f in &files {
                let p = api.post_send(&me, &to, Ok(f), |_, _| {}).await.with_context(|| f.display().to_string())?;
                println!("{}", lanusb_core::tr!(format!("«{}» mandato a {}.", p.name, to.join(", ")), format!("“{}” sent to {}.", p.name, to.join(", "))));
            }
        }

        Cmd::Restart { device, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devices = api.devices().await?;
            let d = client::find_device(&devices, &device)?;
            println!("{}: {}", d.name, api.restart(&d.key.0, &client::default_client_name()).await?);
        }

        Cmd::Reprint { what, copies, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let list = api.prints().await?;
            let Some(what) = what else {
                for (i, p) in list.iter().take(40).enumerate() {
                    println!("{:>3}  {}  ({}, {}, ×{})", i + 1, p.name, p.device_name, p.client, p.settings.copies);
                }
                return Ok(());
            };
            let low = what.to_lowercase();
            let p = what.parse::<usize>().ok().and_then(|n| list.get(n.checked_sub(1)?)).or_else(|| list.iter().find(|p| p.name.to_lowercase().contains(&low)));
            let p = p.with_context(|| lanusb_core::tr!(format!("nessuna stampa «{what}» tra quelle tenute"), format!("no print “{what}” among the kept ones")))?;
            let j = api.reprint(p.id, &client::default_client_name(), copies).await?;
            println!("{}: {}", j.device_name, j.title);
        }

        Cmd::Serial { device, baud, port, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devices = api.devices().await?;
            let d = client::find_device(&devices, &device)?;
            api.serial(&d.key.0, &client::default_client_name(), baud, &port).await?;
        }

        Cmd::DiskTest { device, all, mb, volume, server } => {
            use std::io::Write;
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devices = api.devices().await?;
            let d = client::find_device(&devices, &device)?;
            let s = api
                .disk_test(&d.key.0, &client::default_client_name(), volume.saturating_sub(1), (!all).then_some(mb), |s| {
                    let what = if s.phase == "read" { lanusb_core::tr!("rilettura", "reading") } else { lanusb_core::tr!("scrittura", "writing") };
                    let v = if s.phase == "read" { s.read.last() } else { s.write.last() };
                    print!("\r{what} {}/{} MB  {:.0} MB/s      ", s.done, s.total, v.copied().unwrap_or(0.0));
                    let _ = std::io::stdout().flush();
                })
                .await?;
            println!("\r{:48}\r{}", "", s.report());
            if s.error.is_some() || s.bad > 0 {
                std::process::exit(1);
            }
        }

        Cmd::Import { device, to, all, flat, eject, server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devices = api.devices().await?;
            let d = client::find_device(&devices, &device)?;
            let folder = match to {
                Some(t) => std::path::absolute(t)?,
                None => lanusb::ingest::default_folder(),
            };
            let o = lanusb::ingest::Import { key: d.key.0.clone(), name: d.name.clone(), folder, all, by_day: !flat, eject, ..Default::default() };
            let last = std::sync::Mutex::new(0);
            let st = lanusb::ingest::run_now(api, &client::default_client_name(), &o, |s| {
                let mut l = last.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let pct = (s.bytes * 100).checked_div(s.total).unwrap_or(0);
                if s.running && !s.looking && pct > *l {
                    *l = pct;
                    eprint!("\r{pct:3}%  {}/{}  {}/s   ", s.done, s.files, lanusb::format::size(s.speed));
                }
            })
            .await
            .context(lanusb_core::tr!("c'è già un'importazione in corso", "an import is already running"))?;
            eprintln!();
            anyhow::ensure!(st.error.is_empty(), "{}", st.error);
            println!("{}\n{}", lanusb::ingest::summary(&st), o.folder.display());
        }

        Cmd::Clipboard { what, with, max_mb } => {
            let mut s = lanusb::clip::load();
            if what != "status" || with.is_some() || max_mb.is_some() {
                if what != "status" {
                    s.on = what == "on";
                }
                if let Some(w) = with {
                    s.with = w.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                    if s.with.iter().any(|x| x.eq_ignore_ascii_case("tutti") || x.eq_ignore_ascii_case("all")) {
                        s.with = vec![lanusb::clip::ALL.into()];
                    }
                }
                s.max_mb = max_mb.unwrap_or(s.max_mb).clamp(1, 20_000);
                lanusb::clip::save(&s)?;
            }
            let all = s.with.iter().any(|w| w == lanusb::clip::ALL);
            let who = if all { lanusb_core::tr!("tutti i PC", "all PCs").to_string() } else { s.with.join(", ") };
            if !s.on {
                println!("{}", lanusb_core::tr!("Appunti condivisi: spenti.", "Shared clipboard: off."));
            } else {
                println!("{}", lanusb_core::tr!(format!("Appunti condivisi: accesi, con {who} (file fino a {} MB).", s.max_mb), format!("Shared clipboard: on, with {who} (files up to {} MB).", s.max_mb)));
                let st = lanusb::clip::state();
                if !lanusb::single::running("agente") {
                    println!("{}", lanusb_core::tr!("L'agente di LanUSB (icona vicino all'orologio) non è attivo: senza, non passa niente.", "The LanUSB agent (icon near the clock) is not running: without it nothing is shared."));
                } else if what == "status" {
                    if st.who.is_empty() {
                        println!("{}", lanusb_core::tr!("Nessun altro PC li ha accesi in questo momento.", "No other PC has it on right now."));
                    } else {
                        println!("{}", lanusb_core::tr!(format!("In questo momento con: {}.", st.who.join(", ")), format!("Right now with: {}.", st.who.join(", "))));
                    }
                    if !st.error.is_empty() {
                        println!("{}", st.error);
                    }
                }
            }
        }

        Cmd::Nettest { server, json } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let p = lanusb::lan::ping(&api, 60).await;
            anyhow::ensure!(p.lost < p.sent, lanusb_core::tr!("il server non risponde alla prova (serve LanUSB 0.4.4)", "the server does not answer the test (LanUSB 0.4.4 needed)"));
            let (down, up) = (lanusb::lan::down(&api, 3.0).await?, lanusb::lan::up(&api, 3.0).await?);
            if json {
                println!("{}", serde_json::json!({ "ping": p, "down_mbit": down, "up_mbit": up }));
            } else {
                println!("{}", lanusb_core::tr!(format!("Ritardo {:.1} ms (95%: {:.1}), variazione {:.1} ms, persi {}/{}\nDal server {down:.0} Mbit/s · al server {up:.0} Mbit/s", p.median, p.p95, p.jitter, p.lost, p.sent), format!("Latency {:.1} ms (95%: {:.1}), jitter {:.1} ms, lost {}/{}\nFrom the server {down:.0} Mbit/s · to the server {up:.0} Mbit/s", p.median, p.p95, p.jitter, p.lost, p.sent)));
            }
        }

        Cmd::Wake { name } => {
            // Un server abbinato si accende da qui; un altro PC lo accende il server.
            let known = lanusb::net::Connector::system().known();
            match known.find(&name) {
                Some(k) => {
                    let macs = lanusb::post::server_macs().get(&k.id);
                    lanusb::lan::wake(&macs)?;
                }
                None => lanusb::net::Connector::system().connect(None).await?.wake_pc(&name).await?,
            }
            println!("{}", lanusb_core::tr!(format!("Segnale di accensione mandato a {name}: se è abilitato nel suo BIOS si accende tra poco."), format!("Wake signal sent to {name}: if enabled in its BIOS it will turn on shortly.")));
        }

        Cmd::Logs { action: LogsAction::Pack { server, out, no_send } } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let name = client::default_client_name();
            let id = api.log_pack_start(&name, true, !no_send).await?;
            println!("{}", lanusb_core::tr!("Raccolta dei log dai PC accesi…", "Collecting the logs of the PCs that are on…"));
            api.log_pack_put(&id, &name, &lanusb::logpack::collect_here(true).await).await?;
            let p = loop {
                let v = api.log_pack().await?["pack"].take();
                anyhow::ensure!(v["id"] == id.as_str(), lanusb_core::tr!("il server ha cominciato un altro pacchetto", "the server started another package"));
                if v["state"] != "collecting" && v["send"] != "sending" {
                    break v;
                }
                tokio::time::sleep(Duration::from_millis(700)).await;
            };
            if p["state"] == "failed" {
                anyhow::bail!("{}", p["error"].as_str().unwrap_or("?"));
            }
            let file = p["file"].as_str().unwrap_or("LanUSB-log.zip");
            let path = match out {
                Some(d) if d.is_dir() => d.join(file),
                Some(f) => f,
                None => PathBuf::from(file),
            };
            std::fs::write(&path, api.log_pack_file(&id).await?).with_context(|| lanusb_core::tr!(format!("non riesco a salvare {}", path.display()), format!("cannot save {}", path.display())))?;
            println!("{}", path.display());
            for m in p["missing"].as_array().into_iter().flatten() {
                println!("{}", lanusb_core::tr!(format!("Non ha risposto: {}", m[0].as_str().unwrap_or("?")), format!("No answer: {}", m[0].as_str().unwrap_or("?"))));
            }
            match p["send"].as_str() {
                Some("sent") => println!("{}", lanusb_core::tr!("Inviato.", "Sent.")),
                Some("failed") => println!("{}", lanusb_core::tr!(format!("Non inviato: {}", p["error"].as_str().unwrap_or("?")), format!("Not sent: {}", p["error"].as_str().unwrap_or("?")))),
                _ => {}
            }
        }

        Cmd::Logs { action: LogsAction::Dest { repo, auto, remove } } => {
            let api = ApiClient::new("127.0.0.1")?;
            let auto = match auto.as_str() {
                "daily" => lanusb::logpack::Auto::Daily,
                "weekly" => lanusb::logpack::Auto::Weekly,
                _ => lanusb::logpack::Auto::Off,
            };
            if remove {
                api.log_dest_set("", "", auto).await?;
                println!("{}", lanusb_core::tr!("Invio dei log spento, token dimenticato.", "Log sending off, token forgotten."));
            } else if let Some(repo) = repo {
                println!("{}", lanusb_core::tr!("Token di GitHub (Invio = quello già salvato):", "GitHub token (Enter = the saved one):"));
                let mut token = String::new();
                std::io::stdin().read_line(&mut token)?;
                let v = api.log_dest_set(&repo, token.trim(), auto).await?;
                println!("{}", lanusb_core::tr!(format!("Provato e salvato: i pacchetti dei log vanno in {}.", v["repo"].as_str().unwrap_or("?")), format!("Tested and saved: the log packages go to {}.", v["repo"].as_str().unwrap_or("?"))));
            } else {
                let v = api.log_pack().await?;
                match v["dest"].as_str() {
                    Some(d) => println!("{}", lanusb_core::tr!(format!("Destinazione: {d} · ultimo invio: {}", v["last_sent"].as_str().unwrap_or("mai")), format!("Destination: {d} · last sent: {}", v["last_sent"].as_str().unwrap_or("never")))),
                    None => println!("{}", lanusb_core::tr!("Nessuna destinazione impostata.", "No destination set.")),
                }
            }
        }

        Cmd::Clients { action } => {
            let api = ApiClient::new("127.0.0.1")?;
            match action.unwrap_or(ClientsAction::List) {
                ClientsAction::List => {
                    let list = api.clients().await.context(lanusb_core::tr!("il servizio LanUSB di questo PC non risponde", "the LanUSB service of this PC does not answer"))?;
                    if list.is_empty() {
                        println!("{}", lanusb_core::tr!("Nessun client ha chiesto di collegarsi.", "No client has asked to connect."));
                    }
                    for c in list {
                        println!("{}", lanusb_core::tr!(format!("{}  ·  {}  ·  {}  ·  codice {}  ·  ultimo contatto {} da {}", c.name, c.id, c.status.label_it(), c.code, c.last_seen, c.last_ip), format!("{}  ·  {}  ·  {}  ·  code {}  ·  last seen {} from {}", c.name, c.id, c.status.label_it(), c.code, c.last_seen, c.last_ip)));
                    }
                }
                ClientsAction::Accept { client } => {
                    for r in api.approve_client(&client).await? {
                        println!("{}", lanusb_core::tr!(format!("Sostituisce il vecchio client con lo stesso nome ({}).", r.id), format!("Replaces the old client with the same name ({}).", r.id)));
                    }
                    println!("{}", lanusb_core::tr!("Client approvato.", "Client approved."));
                }
                ClientsAction::Reject { client } => {
                    api.reject_client(&client).await?;
                    println!("{}", lanusb_core::tr!("Client rifiutato.", "Client refused."));
                }
                ClientsAction::Remove { client } => {
                    api.remove_client(&client).await?;
                    println!("{}", lanusb_core::tr!("Client dimenticato.", "Client forgotten."));
                }
                ClientsAction::Rename { client, name } => {
                    api.rename_client(&client, &name).await?;
                    println!("{}", lanusb_core::tr!(format!("Nome cambiato in «{name}»."), format!("Name changed to “{name}”.")));
                }
            }
        }

        Cmd::System { action } => system_command(action).await?,

        Cmd::Update { action, server } => {
            let api = ApiClient::new(&server)?;
            let st = match action {
                UpdateAction::Status => api.update_status().await?,
                UpdateAction::Check => api.update_check().await?,
                UpdateAction::Install => api.update_install().await?,
                UpdateAction::Settings { enabled, ask, every_hours, repo, token, prereleases, anytime } => {
                    let mut cur = api.update_status().await?.settings.unwrap_or_default();
                    if let Some(v) = enabled {
                        cur.enabled = v;
                    }
                    if let Some(a) = ask {
                        cur.mode = if a { lanusb_core::update::UpdateMode::Ask } else { lanusb_core::update::UpdateMode::Automatic };
                    }
                    if let Some(h) = every_hours {
                        cur.check_every_hours = h;
                    }
                    if let Some(r) = repo {
                        cur.repo = r;
                    }
                    if let Some(p) = prereleases {
                        cur.prereleases = p;
                    }
                    if let Some(a) = anytime {
                        cur.only_when_idle = !a;
                    }
                    cur.token = token;
                    api.update_settings(&cur).await?
                }
            };
            println!("{}", format::update_status(&st));
        }

        Cmd::Devices { server } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let info = api.info().await?;
            let devs = api.devices().await?;
            println!("{}", lanusb_core::tr!(format!("Server {} · LanUSB {} · {} · {} dispositivi\n", info.name, info.version, info.backend, devs.len()), format!("Server {} · LanUSB {} · {} · {} devices\n", info.name, info.version, info.backend, devs.len())));
            for d in &devs {
                println!("{}  [{}]", d.name, d.key);
                let kind = match d.special {
                    Some(sp) => format!("{} · {}", sp.label(), d.usage.label()),
                    None => d.kind.label_it().to_string(),
                };
                println!("{}", lanusb_core::tr!(format!("    {} · {} · porta {}", kind, d.mode.label_it(), d.busid), format!("    {} · {} · port {}", kind, d.mode.label_it(), d.busid)));
                println!("    {}\n", format::device_status(d));
            }
        }

        Cmd::Identify { device, server, json } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let p = api.profile(&d.key.0).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&p)?);
            } else {
                print!("{}", format::profile(&p));
            }
        }

        Cmd::Use { device, server, name, urgent, borrow, processes, print_queue, mock_client, release_on_stdin_close } => {
            let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            // Dalla 0.3.5 «use» è la scelta dell'USB fisico, sempre possibile
            // su un dispositivo condiviso: --borrow resta per i comandi di prima.
            let _ = borrow;
            let settings = api.settings(&d.key.0).await.ok();
            let mut probes = ProbeSet::default();
            let mut names = processes;
            if let Some(s) = &settings {
                names.extend(s.busy_processes.iter().cloned());
            }
            // Programmi del produttore noti per questo dispositivo (catalogo).
            if let Ok(p) = api.profile(&d.key.0).await {
                names.extend(format::busy_patterns(&p));
            }
            if !names.is_empty() {
                probes.push(ProcessProbe::new(names));
            }
            if let Some(q) = print_queue {
                probes.push(PrintQueueProbe { queue: q, spooler: lanusb_core::spooler::system_spooler() });
            }
            if d.kind == DeviceKind::Webcam {
                probes.push(CameraInUseProbe);
            }
            let backend: Arc<dyn ClientBackend> = if mock_client { Arc::new(MockClient::default()) } else { Arc::new(UsbipClient::default()) };
            let opts = UseOptions { client_name: name.unwrap_or_else(client::default_client_name), urgent, ..Default::default() };
            println!("{}", lanusb_core::tr!(format!("Richiedo {} come «{}»…", d.name, opts.client_name), format!("Requesting {} as “{}”…", d.name, opts.client_name)));
            let stop = async move {
                if release_on_stdin_close {
                    tokio::select! {
                        _ = ctrl_c() => {}
                        _ = stdin_closed() => {}
                    }
                } else {
                    ctrl_c().await
                }
            };
            let mut notes = UseNotifier { device: d.name.clone(), server: api.host_port(), waited: false };
            let end = client::run_use(&api, &d, &opts, backend, probes, |e| {
                // Solo per la finestra di LanUSB, che legge questo comando.
                if let UseEvent::Flow { per_sec } = e {
                    if release_on_stdin_close {
                        println!("{}{per_sec}", lanusb::gui::FLOW_LINE);
                    }
                    return;
                }
                notes.on_event(&e);
                print_event(e)
            }, stop).await?;
            notes.on_end(&end);
            match end {
                UseEnd::Released => println!("{}", lanusb_core::tr!(format!("{} rilasciato.", d.name), format!("{} released.", d.name))),
                UseEnd::Revoked(r @ lanusb_core::arbiter::RevokeReason::IdleAlone) => println!("{}", lanusb_core::tr!(format!("{} scollegato da questo PC: {}. Si può ricollegare.", d.name, r.label_it()), format!("{} detached from this PC: {}. You can attach it again.", d.name, r.label_it()))),
                UseEnd::Revoked(r) => println!("{}", lanusb_core::tr!(format!("{} passato ad altri: {}.", d.name, r.label_it()), format!("{} handed over to others: {}.", d.name, r.label_it()))),
                UseEnd::Lost => println!("{}", lanusb_core::tr!("Il server non riconosce più questa sessione (riavviato?).", "The server no longer recognises this session (restarted?).")),
            }
        }

        Cmd::Settings {
            device,
            server,
            mode,
            display_name,
            kind,
            printer_queue,
            processes,
            allow_borrow,
            grace,
            idle_with_queue,
            idle_alone,
            busy_max,
            priorities,
            usage,
            video_mode,
            video_codec,
        } => {
            let api = ApiClient::new(&server)?;
            let devs = api.devices().await?;
            let d = client::find_device(&devs, &device)?.clone();
            let mut s = api.settings(&d.key.0).await?;
            let before = s.clone();
            if let Some(m) = mode {
                s.mode = match m {
                    ModeArg::Shared => Mode::AutoShare,
                    ModeArg::Disabled => Mode::Disabled,
                };
            }
            if let Some(n) = display_name {
                s.display_name = Some(n).filter(|n| !n.trim().is_empty());
            }
            if let Some(k) = kind {
                s.kind_override = Some(k);
            }
            if let Some(q) = printer_queue {
                s.printer_queue = Some(q).filter(|q| !q.trim().is_empty());
            }
            if let Some(p) = processes {
                s.busy_processes = p.into_iter().filter(|x| !x.trim().is_empty()).collect();
            }
            if let Some(b) = allow_borrow {
                s.policy.allow_exclusive_borrow = b;
            }
            let secs = |v: f64| Dur((v.max(0.0) * 1000.0) as u64);
            if let Some(v) = grace {
                s.policy.request_grace = secs(v);
            }
            if let Some(v) = idle_with_queue {
                s.policy.idle_handoff_with_queue = secs(v);
            }
            if let Some(v) = idle_alone {
                s.policy.idle_release_alone = (v > 0.0).then(|| secs(v));
            }
            if let Some(v) = busy_max {
                s.policy.busy_max_wait = secs(v);
            }
            for (c, p) in priorities {
                s.client_priorities.insert(c, p);
            }
            if let Some(u) = usage {
                use lanusb_core::special::Usage;
                s.usage = match u {
                    UsageArg::Auto => None,
                    UsageArg::Standard => Some(Usage::Standard),
                    UsageArg::Gaming => Some(Usage::Gaming),
                    UsageArg::LongJobs => Some(Usage::LongJobs),
                    UsageArg::License => Some(Usage::License),
                };
            }
            let auto = |v: String| Some(v.trim().to_lowercase()).filter(|v| !v.is_empty() && v != "auto");
            if let Some(v) = video_mode {
                s.video_mode = auto(v);
            }
            if let Some(v) = video_codec {
                let v = auto(v);
                if let Some(c) = &v {
                    if lanusb_core::abr::VideoCodec::parse(c).is_none() {
                        anyhow::bail!(lanusb_core::tr!(format!("codifica sconosciuta: {c} (auto, mjpeg, h264, h265, av1)"), format!("unknown codec: {c} (auto, mjpeg, h264, h265, av1)")));
                    }
                }
                s.video_codec = v;
            }
            if s != before {
                api.put_settings(&d.key.0, &s).await?;
                println!("{}", lanusb_core::tr!(format!("Impostazioni di {} salvate.", d.name), format!("Settings of {} saved.", d.name)));
            }
            println!("{}", serde_json::to_string_pretty(&s)?);
        }

        Cmd::PrintQueues { server } => {
            for q in ApiClient::new(&server)?.print_queues().await? {
                println!("{q}");
            }
        }

        Cmd::Apps { server, name } => {
            let name = name.unwrap_or_else(client::default_client_name);
            let offers = lanusb::net::Connector::system().connect(server.as_deref()).await?.apps(&name).await?;
            if offers.is_empty() {
                println!("{}", lanusb_core::tr!(format!("Nessun programma offerto a {name}."), format!("No programs offered to {name}.")));
            }
            for o in offers {
                println!("{} · {}{}  [{}]", o.name, o.device_name, if o.desktop { lanusb_core::tr!("  (icona sul desktop)", "  (desktop icon)") } else { "" }, o.id);
            }
        }

        Cmd::Shortcuts { servers, name, watch, remove_all, hotkey, app_menu, app_desktop, print_menu, apps_menu, apps_desktop, show, show_flags } => {
            if show_flags {
                let p = lanusb::client_shortcuts::load();
                let role = lanusb::config::InstallConfig::load().role.map(|r| format!("{r:?}").to_lowercase()).unwrap_or_default();
                let b = |v: bool| u8::from(v);
                println!("app_menu={}\napp_desktop={}\nprint_menu={}\napps_menu={}\napps_desktop={}\nrole={role}", b(p.app_menu), b(p.app_desktop), b(p.print_menu), b(p.remote_apps_menu), b(p.remote_apps_desktop));
                return Ok(());
            }
            use lanusb_core::shortcuts::{default_places, Platform};
            let mut prefs = lanusb::client_shortcuts::load();
            let before = prefs.clone();
            let hotkey_given = hotkey.is_some();
            if let Some(h) = hotkey {
                prefs.disconnect_all = h;
            }
            for (v, slot) in [(app_menu, &mut prefs.app_menu), (app_desktop, &mut prefs.app_desktop), (print_menu, &mut prefs.print_menu), (apps_menu, &mut prefs.remote_apps_menu), (apps_desktop, &mut prefs.remote_apps_desktop)] {
                if let Some(v) = v {
                    *slot = v;
                }
            }
            let prefs = lanusb::client_shortcuts::normalize(prefs).map_err(|e| anyhow::anyhow!(e))?;
            // Una scelta data (anche uguale a prima) si applica di nuovo: ad
            // esempio ricrea l'icona del desktop cancellata a mano.
            let chosen = hotkey_given || [app_menu, app_desktop, print_menu, apps_menu, apps_desktop].iter().any(Option::is_some);
            if chosen {
                lanusb::client_shortcuts::save(&prefs)?;
                for e in tokio::task::spawn_blocking({
                    let p = prefs.clone();
                    move || lanusb::client_shortcuts::apply_local(&p, &lanusb::client_shortcuts::launcher(), true)
                })
                .await?
                {
                    eprintln!("{e}");
                }
            }
            if show || prefs != before {
                println!("{}", serde_json::to_string_pretty(&prefs)?);
            }
            if show {
                return Ok(());
            }
            let platform = Platform::current();
            let places = default_places(platform).context(lanusb_core::tr!("cartelle dell'utente non trovate", "user folders not found"))?;
            if remove_all {
                let errors = lanusb::shortcuts_sync::remove_all(&places);
                errors.iter().for_each(|e| eprintln!("{e}"));
                println!("{}", lanusb_core::tr!("Icone di LanUSB tolte.", "LanUSB icons removed."));
                return Ok(());
            }
            let name = name.unwrap_or_else(client::default_client_name);
            let launcher = std::env::current_exe()?;
            loop {
                let r = lanusb::shortcuts_sync::sync(&servers, &name, &places, platform, &launcher).await;
                println!("{}", lanusb_core::tr!(format!("Programmi offerti: {} · icone scritte: {} · tolte: {}", r.offered, r.written, r.removed), format!("Programs offered: {} · icons written: {} · removed: {}", r.offered, r.written, r.removed)));
                for (s, e) in &r.unreachable {
                    println!("{}", lanusb_core::tr!(format!("{s} non raggiungibile ({e}): le sue icone restano come sono"), format!("{s} unreachable ({e}): its icons stay as they are")));
                }
                r.errors.iter().for_each(|e| eprintln!("{e}"));
                let Some(secs) = watch else { break };
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(secs.max(10))) => {}
                    _ = ctrl_c() => break,
                }
            }
        }

        Cmd::Doctor { json, fix } => {
            if let Some(which) = fix {
                use lanusb::doctor;
                let ids: Vec<String> = if which == "all" {
                    doctor::pending_fixes(&doctor::run_all().await).into_iter().map(|f| f.id).collect()
                } else {
                    which.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
                };
                if ids.is_empty() {
                    println!("{}", lanusb_core::tr!("Niente da riparare.", "Nothing to repair."));
                }
                let mut failed = 0;
                let mut errors: Vec<String> = Vec::new();
                for id in ids {
                    let label = doctor::fix_info(&id).map(|f| f.label).unwrap_or_else(|| id.clone());
                    match tokio::task::spawn_blocking({
                        let id = id.clone();
                        move || doctor::apply_fix(&id)
                    })
                    .await?
                    {
                        Ok(done) => {
                            tracing::info!("riparazione {id}: {done}");
                            println!("✓ {label} ({id})");
                        }
                        Err(e) => {
                            failed += 1;
                            tracing::warn!("riparazione {id} non riuscita: {e}");
                            errors.push(e.clone());
                            println!("✗ {label} ({id}): {e}");
                        }
                    }
                }
                if failed > 0 && !doctor::is_admin() {
                    println!("{}", lanusb_core::tr!(format!("Alcune riparazioni richiedono l'amministratore: riprova {}.", if cfg!(windows) { "da un terminale «Esegui come amministratore»" } else { "con sudo" }), format!("Some repairs need administrator rights: try again {}.", if cfg!(windows) { "from a terminal opened with “Run as administrator”" } else { "with sudo" })));
                }
                if json {
                    // Dall'interfaccia: solo l'esito. Il motivo passa da un
                    // file: chi ha i permessi di amministratore non può
                    // scrivere sull'uscita di chi l'ha chiamato.
                    if doctor::is_admin() {
                        doctor::save_fix_errors(&errors);
                    }
                    std::process::exit(if failed > 0 { 1 } else { 0 });
                }
                println!();
            }
            let checks = lanusb::doctor::run_all().await;
            if json {
                println!("{}", serde_json::to_string_pretty(&checks)?);
            } else {
                print!("{}", lanusb::doctor::render(&checks));
            }
            if checks.iter().any(|c| c.status == lanusb::doctor::Status::Fail) {
                std::process::exit(1);
            }
        }
        Cmd::Gui { page, server, no_window, mut print, send, print_list } => {
            if let Some(l) = print_list {
                print = lanusb::printmenu::read_list(&l)?;
            } else if !print.is_empty() && !no_window {
                // Un processo per foto (menu classico di Windows): una finestra sola.
                match lanusb::printmenu::gather(print) {
                    Some(f) => print = f,
                    None => return Ok(()),
                }
            }
            let with = if send.is_empty() { lanusb::gui::Opened::Print(print) } else { lanusb::gui::Opened::Send(send) };
            lanusb::gui::run(page, server, !no_window, with).await?
        }

        Cmd::PrintWizard { files, clean } => lanusb::printwiz::run(&files, clean)?,
        Cmd::DisconnectAll => {
            let n = lanusb::favorites::disconnect_all().await;
            println!("{}", lanusb_core::tr!(format!("Scollegati {n} dispositivi; preferiti in pausa fino al prossimo accesso."), format!("Disconnected {n} devices; favorites paused until the next sign-in.")));
        }
        Cmd::Favorites { add, remove, resume, stream_only, server } => {
            if resume {
                lanusb::favorites::set_paused(false);
            }
            if add.is_some() || remove.is_some() {
                let api = lanusb::net::Connector::system().connect(server.as_deref()).await?;
                let devices = api.devices().await?;
                for (q, on) in [(add, true), (remove, false)] {
                    let Some(q) = q else { continue };
                    let d = client::find_device(&devices, &q)?;
                    let when = if stream_only { lanusb::favorites::When::Stream } else { lanusb::favorites::When::Always };
                    lanusb::favorites::set(lanusb::favorites::Favorite { server: api.host(), key: d.key.0.clone(), name: d.name.clone(), when, program: String::new(), hours: None }, on)?;
                }
            }
            let favs = lanusb::favorites::load();
            if favs.is_empty() {
                println!("{}", lanusb_core::tr!("Nessun preferito.", "No favorites."));
            }
            for f in favs {
                let when = if f.when == lanusb::favorites::When::Stream { lanusb_core::tr!(" · solo durante lo streaming", " · only while streaming") } else { "" };
                println!("{}  ({} @ {}){when}", f.name, f.key, f.server);
            }
            if lanusb::favorites::paused() {
                println!("{}", lanusb_core::tr!("In pausa dopo «Scollega tutto» (riprendi con --resume).", "Paused after \"Disconnect all\" (resume with --resume)."));
            }
        }

        Cmd::Automation { lan, new_token, off } => {
            let mut c = lanusb::automation::ensure()?;
            let before = c.clone();
            // Chi chiede l'indirizzo la vuole usare: da qui in poi è accesa.
            c.on = Some(!off);
            if let Some(l) = lan {
                c.lan = l == Toggle::On;
            }
            if new_token {
                c.token = lanusb::automation::new_token();
            }
            if c != before {
                lanusb::automation::save(&c)?;
                println!("{}", lanusb_core::tr!("Salvato. Vale entro pochi secondi, se LanUSB è in esecuzione.", "Saved. It applies within a few seconds, if LanUSB is running."));
            }
            if off {
                println!("{}", lanusb_core::tr!("API di automazione spenta. Per riaccenderla: lanusb automation", "Automation API turned off. To turn it on again: lanusb automation"));
                return Ok(());
            }
            let port = c.port.unwrap_or(lanusb_core::AUTOMATION_PORT);
            let host = if c.lan { lanusb::client::default_client_name() } else { "127.0.0.1".into() };
            println!("URL:   http://{host}:{port}/api/v1/status");
            println!("Token: {}", c.token);
            if c.lan {
                println!("{}", lanusb_core::tr!("Accetta richieste dalla rete: proteggi il token come una password.", "Accepts requests from the network: keep the token as safe as a password."));
            } else {
                println!("{}", lanusb_core::tr!("Solo da questo PC (per Home Assistant su un altro PC: --lan on).", "Only from this PC (for Home Assistant on another PC: --lan on)."));
            }
        }

        Cmd::Mcp => lanusb::mcp::run().await?,

        Cmd::Stream { action, provider, minutes } => {
            match action {
                StreamAction::On => lanusb::stream::set_manual(&provider, minutes)?,
                StreamAction::Off => lanusb::stream::clear_manual(),
                StreamAction::Status => {}
            }
            let st = lanusb::stream::status();
            match (&st.provider, st.active) {
                (Some(p), true) if st.detected => println!("{}", lanusb_core::tr!(format!("Streaming in corso (rilevato: {p})."), format!("Streaming in progress (detected: {p})."))),
                (Some(p), true) => println!("{}", lanusb_core::tr!(format!("Streaming in corso (segnalato: {p})."), format!("Streaming in progress (signalled: {p})."))),
                _ => println!("{}", lanusb_core::tr!("Nessuno streaming in corso.", "No streaming in progress.")),
            }
            if matches!(action, StreamAction::Off) && st.detected {
                println!("{}", lanusb_core::tr!("Sunshine/Apollo sta ancora trasmettendo: i preferiti dello streaming restano collegati finché la sessione è aperta.", "Sunshine/Apollo is still streaming: streaming favorites stay connected while the session is open."));
            }
        }

        Cmd::OpenApp { app, server, name, on_server } => {
            let name = name.unwrap_or_else(client::default_client_name);
            if let Err(e) = open_app(&app, server.as_deref(), &name, on_server).await {
                // Aperto da un'icona: non c'è un terminale, serve una finestra.
                lanusb::shortcuts_sync::notify_user("LanUSB", &format!("{e:#}"));
                return Err(e);
            }
        }
    }
    Ok(())
}

async fn run_server(bind: &str, name: Option<String>, data_dir: Option<PathBuf>, backend: BackendChoice, via_agent: bool, stop: impl std::future::Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    lanusb::mem::start_trimmer();
    let (backend, keeps_local) = host_backend(backend)?;
    let backend_is_real = backend.name() != "mock";
    let data_dir = data_dir.unwrap_or_else(default_data_dir);
    // Pagina «Server» della GUI: nome, porte e servizi scelti.
    let settings = lanusb::server_admin::ServerSettings::load(&data_dir);
    let name = name.or_else(|| Some(settings.name.clone()).filter(|n| !n.is_empty())).unwrap_or_else(client::default_client_name);
    tracing::info!("LanUSB server «{name}» · backend {} · dati in {}", backend.name(), data_dir.display());
    let srv = Server::new(ServerConfig {
        name,
        data_dir,
        backend,
        spooler: Arc::from(lanusb_core::spooler::system_spooler()),
        share_keeps_local_access: keeps_local,
        tick: Duration::from_millis(500),
        refresh: Duration::from_secs(2),
        gather_facts: backend_is_real,
        updates: backend_is_real,
        launch_via_agent: via_agent && backend_is_real,
        trust_loopback: true,
        discovery_port: settings.services.discovery.then_some(settings.ports.discovery),
        scanner: if backend_is_real { Arc::from(lanusb_core::autoshare::scan::system_scanner()) } else { Arc::new(lanusb_core::autoshare::scan::MockScanner::default()) },
        print_sink: if backend_is_real { Arc::from(lanusb_core::autoshare::print::system_print_sink()) } else { Arc::new(lanusb_core::autoshare::print::MockSink::default()) },
    })?;
    let port: u16 = bind.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(lanusb_core::CONTROL_PORT);
    let listener = match tokio::net::TcpListener::bind(bind).await {
        Ok(l) => l,
        // Di solito è il servizio di LanUSB già attivo: lo si dice chiaro,
        // con gli indirizzi da dare ai client.
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            let addrs = lanusb::discovery::local_addresses_text(port);
            let how = if cfg!(windows) { "Get-ScheduledTask -TaskPath \\LanUSB\\" } else { "systemctl status lanusb" };
            anyhow::bail!("{}", lanusb_core::tr!(format!("la porta {} è già in uso: il server LanUSB è probabilmente già attivo come servizio (controlla con «{how}»).\nIndirizzi di questo PC per i client: {addrs}", port), format!("port {} is already in use: the LanUSB server is probably already running as a service (check with “{how}”).\nAddresses of this PC for the clients: {addrs}", port)));
        }
        Err(e) => return Err(anyhow::Error::new(e).context(lanusb_core::tr!(format!("porta {bind} non disponibile"), format!("port {bind} not available")))),
    };
    if listener.local_addr().is_ok_and(|a| a.ip().is_unspecified()) {
        tracing::info!("in ascolto su {bind} · indirizzi per i client: {}", lanusb::discovery::local_addresses_text(port));
    } else {
        tracing::info!("in ascolto su {bind}");
    }
    // Tunnel USB/IP cifrato per le postazioni abbinate, sulla stessa
    // interfaccia del servizio.
    let tunnel_bind = match listener.local_addr() {
        Ok(a) => std::net::SocketAddr::new(a.ip(), settings.ports.tunnel),
        Err(_) => std::net::SocketAddr::from(([0, 0, 0, 0], settings.ports.tunnel)),
    };
    let tunnel = if !settings.services.tunnel {
        tracing::info!("tunnel USB/IP cifrato spento nelle impostazioni del server: USB/IP diretto");
        None
    } else {
        match tokio::net::TcpListener::bind(tunnel_bind).await {
            Ok(l) => Some(tokio::spawn(server::serve_tunnel(srv.clone(), l))),
            // Un server che si sta ancora chiudendo: tra poco la lascia.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
                tracing::warn!("tunnel USB/IP cifrato: porta {tunnel_bind} occupata, si riprova");
                let srv = srv.clone();
                Some(tokio::spawn(async move {
                    match lanusb::net::bind_when_free(tunnel_bind).await {
                        Ok(l) => {
                            tracing::info!("tunnel USB/IP cifrato: porta {tunnel_bind} di nuovo libera");
                            server::serve_tunnel(srv, l).await;
                        }
                        Err(e) => tracing::warn!("tunnel USB/IP cifrato non attivo (porta {tunnel_bind}): {e}"),
                    }
                }))
            }
            Err(e) => {
                tracing::warn!("tunnel USB/IP cifrato non attivo (porta {tunnel_bind}): {e}");
                None
            }
        }
    };
    let r = server::serve(srv, listener, stop).await;
    if let Some(t) = tunnel {
        t.abort();
    }
    r
}

/// Agente nella sessione dell'utente. Si chiude da solo quando il
/// programma viene aggiornato (l'attività pianificata lo rilancia entro un
/// minuto con la versione nuova).
async fn run_agent() -> anyhow::Result<()> {
    use lanusb_core::shortcuts::{default_places, Platform};
    // Una sola copia per utente (la lancia l'accesso, la finestra o il menu).
    let Some(_single) = lanusb::single::acquire("agente") else {
        tracing::info!("agente già avviato per questo utente");
        return Ok(());
    };
    lanusb::gui::mark_agent_run();
    let exe = std::env::current_exe()?;
    let stamp = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let started = stamp(&exe);
    let cfg = lanusb::config::InstallConfig::load();
    // Installato: si fa solo quello che parte da solo (impostazioni); dalla
    // riga di comando senza installazione: postazione.
    let (serve, work) = if cfg.role.is_some() { (cfg.starts_server(), cfg.starts_client()) } else { (false, true) };
    let name = client::default_client_name();
    let platform = Platform::current();
    // Icona nell'area di notifica (Windows): apre la finestra di LanUSB.
    if serve || work {
        let launcher = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
        let (rt, me) = (tokio::runtime::Handle::current(), name.clone());
        let devices: lanusb::tray::Devices = Arc::new(move || {
            let ask = async { lanusb::net::Connector::system().connect(None).await?.devices().await };
            let r = rt.block_on(async { tokio::time::timeout(Duration::from_millis(600), ask).await });
            r.ok().and_then(Result::ok).map(|d| lanusb::tray::lines(&d, &me)).unwrap_or_default()
        });
        let launcher = if launcher.exists() { launcher } else { exe.clone() };
        lanusb::tray::spawn(launcher.clone(), devices);
        if cfg.role.is_some() && lanusb::signin::due() {
            tracing::info!("accesso: apro la finestra di LanUSB");
            if let Err(e) = std::process::Command::new(&launcher).arg("gui").spawn() {
                tracing::warn!("finestra all'accesso non aperta: {e}");
            }
        }
    }
    let places = default_places(platform);

    // Postazione: preferiti collegati in USB fisico e ricollegati se cadono.
    if work {
        let launcher = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
        let launcher = if launcher.exists() { launcher } else { exe.clone() };
        tokio::spawn(lanusb::favorites::run(launcher.clone(), name.clone()));
        // Foto lasciate in una cartella: in coda da sole (se accesa).
        tokio::spawn(lanusb::hotfolder::run(name.clone()));
        // Foto di una scheda appena inserita: importate da sole (se acceso).
        tokio::spawn(lanusb::ingest::run(name.clone()));
        // Mouse e tastiera per più PC (se acceso).
        tokio::spawn(lanusb::desk::run());
        tokio::spawn(lanusb::cast::run());
        // Copie di sicurezza delle cartelle di questo PC sui dischi del server.
        tokio::spawn(lanusb::backup::run(name.clone()));
        // API locale per Home Assistant, script e il server MCP (se accesa).
        tokio::spawn(lanusb::automation::run(launcher, name.clone()));
    }

    // Scorciatoie scelte nelle Impostazioni da questo utente (di default
    // nessuna): icona di LanUSB e «Stampa con LanUSB». Quelle delle versioni
    // precedenti, se non scelte, si tolgono.
    if serve || work {
        tokio::task::spawn_blocking(|| {
            let prefs = lanusb::client_shortcuts::load();
            for e in lanusb::client_shortcuts::apply_local(&prefs, &lanusb::client_shortcuts::launcher(), false) {
                tracing::warn!("scorciatoie: {e}");
            }
        });
    }

    // Postazione: notifiche dei lavori AutoShare (scansione pronta, stampa
    // completata, originale da posizionare) da ogni principale abbinato.
    if work {
        tokio::spawn(watch_events());
    }
    // «Invia a un PC»: file e messaggi per questo PC, da tutti i server.
    if serve || work {
        tokio::spawn(lanusb::post::run(name.clone(), serve));
        // Appunti condivisi, se accesi su questo PC. Il server può essere
        // stato avviato a mano: si prova comunque anche qui.
        tokio::spawn(lanusb::clip::run(true));
    }

    // Principale: apre i programmi chiesti dalle postazioni in questa sessione.
    if serve {
        tokio::spawn(async move {
            let Ok(api) = ApiClient::new("127.0.0.1") else { return };
            loop {
                match api.agent_next_launch().await {
                    Ok(Some((id, app))) => {
                        let r = tokio::task::spawn_blocking(move || lanusb_core::apphost::launch(&app).map_err(|e| e.to_string())).await.unwrap_or_else(|e| Err(e.to_string()));
                        let _ = api.agent_launch_result(id, &r).await;
                    }
                    Ok(None) => {}
                    Err(_) => tokio::time::sleep(Duration::from_secs(5)).await,
                }
            }
        });
    }

    // Lo schermo dei programmi nascosti non deve portarsi via il mouse o
    // l'immagine di chi lavora a questo PC.
    #[cfg(windows)]
    if serve {
        lanusb::remote::screen::guard();
    }

    // Principale: trasmette alle postazioni le finestre dei programmi
    // (cattura e input si fanno qui, nella sessione dell'utente).
    if serve {
        tokio::spawn(async move {
            let Ok(api) = ApiClient::new("127.0.0.1") else { return };
            loop {
                match api.agent_next_stream().await {
                    Ok(Some(r)) => {
                        let path = format!("/agent/stream/{}/{}", r.hub, r.gen);
                        match api.ws_connect(&path).await {
                            Ok(ws) => {
                                tokio::spawn(lanusb::remote::serve_host(ws, r.app));
                            }
                            Err(e) => tracing::warn!("trasmissione di «{}»: {e:#}", r.app.name),
                        }
                    }
                    Ok(None) => {}
                    Err(_) => tokio::time::sleep(Duration::from_secs(5)).await,
                }
            }
        });
    }

    // Principale: chiede all'utente se accettare le postazioni nuove.
    if serve {
        tokio::spawn(async move {
            // Postazione → ultima domanda (si richiede dopo un minuto se la
            // finestra non si è potuta mostrare).
            let mut asked: HashMap<String, std::time::Instant> = HashMap::new();
            loop {
                if let Ok(api) = ApiClient::new("127.0.0.1") {
                    if let Ok(list) = api.clients().await {
                        for c in list.into_iter().filter(|c| c.status == lanusb_core::identity::ClientStatus::Pending) {
                            if asked.get(&c.id).is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                                continue;
                            }
                            asked.insert(c.id.clone(), std::time::Instant::now());
                            let text = lanusb_core::tr!(format!(
                                "Il client «{}» chiede di collegarsi a questo PC.\n\nIdentificativo: {}\nIndirizzo: {}\nCodice di abbinamento: {}\n\nAccettarlo? Il codice deve essere lo stesso mostrato sul client.\n(Se rifiuti non potrà usare i dispositivi)",
                                c.name, c.id, c.last_ip, c.code
                            ), format!(
                                "The client “{}” asks to connect to this PC.\n\nID: {}\nAddress: {}\nPairing code: {}\n\nAccept it? The code must be the same as the one shown on the client.\n(If you refuse, it will not be able to use the devices)",
                                c.name, c.id, c.last_ip, c.code
                            ));
                            let answer = tokio::task::spawn_blocking(move || lanusb::shortcuts_sync::ask(lanusb_core::tr!("LanUSB · nuovo client", "LanUSB · new client"), &text, lanusb_core::tr!("Accetta", "Accept"), lanusb_core::tr!("Rifiuta", "Refuse"))).await.ok().flatten();
                            let r = match answer {
                                Some(true) => api.approve_client(&c.id).await.map(|_| ()),
                                Some(false) => api.reject_client(&c.id).await,
                                // Nessuna risposta: resta in attesa.
                                None => Ok(()),
                            };
                            if let Err(e) = r {
                                tracing::warn!("client {}: {e:#}", c.id);
                            }
                        }
                    }
                    // Telefoni e tablet della pagina web.
                    if let Ok(list) = api.phones().await {
                        for p in list.into_iter().filter(|p| p["status"] == "pending") {
                            let id = p["id"].as_str().unwrap_or_default().to_string();
                            let key = format!("m:{id}");
                            if id.is_empty() || asked.get(&key).is_some_and(|t| t.elapsed() < Duration::from_secs(60)) {
                                continue;
                            }
                            asked.insert(key, std::time::Instant::now());
                            let (name, code, ip, agent) = (p["name"].as_str().unwrap_or(""), p["code"].as_str().unwrap_or(""), p["last_ip"].as_str().unwrap_or(""), p["agent"].as_str().unwrap_or(""));
                            let text = lanusb_core::tr!(format!(
                                "Il telefono o tablet «{name}» chiede di usare la pagina di LanUSB.\n\nModello: {agent}\nIndirizzo: {ip}\nCodice: {code}\n\nAccettarlo? Il codice deve essere lo stesso mostrato sul telefono.\n(Per un accesso da ospite a tempo usa la pagina Client.)"
                            ), format!(
                                "The phone or tablet “{name}” asks to use the LanUSB page.\n\nModel: {agent}\nAddress: {ip}\nCode: {code}\n\nAccept it? The code must be the same as the one shown on the phone.\n(For time-limited guest access use the Clients page.)"
                            ));
                            let answer = tokio::task::spawn_blocking(move || lanusb::shortcuts_sync::ask(lanusb_core::tr!("LanUSB · nuovo telefono", "LanUSB · new phone"), &text, lanusb_core::tr!("Accetta", "Accept"), lanusb_core::tr!("Rifiuta", "Refuse"))).await.ok().flatten();
                            let r = match answer {
                                Some(true) => api.approve_phone(&id).await,
                                Some(false) => api.reject_phone(&id).await,
                                None => Ok(()),
                            };
                            if let Err(e) = r {
                                tracing::warn!("telefono {id}: {e:#}");
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }

    let mut asked_for: Option<lanusb_core::update::Version> = None;
    loop {
        if stamp(&exe) != started {
            tracing::info!("LanUSB aggiornato: riavvio dell'agente");
            return Ok(());
        }
        if lanusb::config::InstallConfig::load() != cfg {
            // Impostazioni cambiate: si riparte con quelle nuove (il sistema
            // rilancia l'agente).
            tracing::info!("impostazioni cambiate: riavvio dell'agente");
            // Su Windows l'attività pianificata non lo rilancia dopo una
            // chiusura normale: si riapre da sé, liberato il posto.
            #[cfg(windows)]
            {
                drop(_single);
                if let Err(e) = std::process::Command::new(&exe).arg("agent").spawn() {
                    tracing::warn!("agente non riavviato: {e}");
                }
            }
            return Ok(());
        }
        // Icone dai principali abbinati (per identificativo: restano giuste
        // anche se il principale cambia indirizzo).
        let paired: Vec<String> = lanusb::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
        if work && !paired.is_empty() {
            if let Some(pl) = &places {
                let launcher = exe.with_file_name(if cfg!(windows) { "lanusbw.exe" } else { "lanusb" });
                let launcher = if launcher.exists() { launcher } else { exe.clone() };
                let _ = lanusb::shortcuts_sync::sync(&paired, &name, pl, platform, &launcher).await;
            }
        }
        // Principale in modalità "chiedi": una domanda per versione.
        if serve {
            if let Ok(api) = ApiClient::new("127.0.0.1") {
                if let Ok(st) = api.update_status().await {
                    if let Some(v) = st.latest.filter(|v| st.waiting_for_user && asked_for != Some(*v)) {
                        asked_for = Some(v);
                        let yes = lanusb::shortcuts_sync::ask_user(
                            lanusb_core::tr!("LanUSB · aggiornamento disponibile", "LanUSB · update available"),
                            &lanusb_core::tr!(format!("È disponibile LanUSB {v} (questo PC ha la {}).\n\nAggiornare adesso? I client si aggiorneranno subito dopo.", lanusb_core::update::Version::current()), format!("LanUSB {v} is available (this PC has {}).\n\nUpdate now? The clients will update right after.", lanusb_core::update::Version::current())),
                        );
                        if yes {
                            let _ = api.update_install().await;
                        }
                    }
                }
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(60)) => {}
            // Impostazioni cambiate: subito, non al prossimo giro.
            _ = async {
                while lanusb::config::InstallConfig::load() == cfg {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                }
            } => {}
            _ = ctrl_c() => return Ok(()),
        }
    }
}

/// Segue gli avvenimenti dei server abbinati e mostra le notifiche
/// che riguardano questo client.
async fn watch_events() {
    let mut running: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    loop {
        let known: Vec<String> = lanusb::net::Connector::system().known().servers.into_iter().map(|k| k.id).collect();
        running.retain(|id, t| {
            let keep = known.contains(id) && !t.is_finished();
            if !keep {
                t.abort();
            }
            keep
        });
        for id in known {
            running.entry(id.clone()).or_insert_with(|| {
                tokio::spawn(async move {
                    let mut since: Option<u64> = None;
                    loop {
                        let Ok(api) = lanusb::net::Connector::system().connect(Some(&id)).await else {
                            tokio::time::sleep(Duration::from_secs(30)).await;
                            continue;
                        };
                        let host = api.host_port();
                        loop {
                            // La prima volta solo il punto di partenza: niente
                            // notifiche per quello che è successo prima.
                            let wait = if since.is_some() { 25 } else { 0 };
                            match api.events(since.unwrap_or(u64::MAX), wait).await {
                                Ok(page) => {
                                    // La lingua può essere cambiata nella finestra.
                                    lanusb::language::refresh();
                                    if since.is_some() {
                                        for e in &page.events {
                                            if let lanusb::events::EventKind::LogRequest { pack } = &e.kind {
                                                let (api, id) = (api.clone(), pack.clone());
                                                tokio::spawn(async move {
                                                    let l = lanusb::logpack::collect_here(true).await;
                                                    match api.log_pack_put(&id, &client::default_client_name(), &l).await {
                                                        Ok(()) => tracing::info!("log mandati al server, che li raccoglie da tutti i PC"),
                                                        Err(e) => tracing::warn!("log non mandati al server: {e:#}"),
                                                    }
                                                });
                                            }
                                            lanusb::tellfree::seen(e, &api, &host);
                                            if let Some(n) = lanusb::events::notification(e, &host) {
                                                lanusb::notify::show(n);
                                            }
                                        }
                                    }
                                    since = Some(page.last);
                                }
                                Err(_) => break,
                            }
                        }
                        tokio::time::sleep(Duration::from_secs(10)).await;
                    }
                })
            });
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

/// Prepara il sistema per il ruolo (firewall, programmi necessari, avvio).
fn configure_system(
    role: Role,
    keep_awake: bool,
    vpn_networks: Vec<String>,
    install_dir: Option<PathBuf>,
    journal: &mut lanusb_core::system_changes::Journal,
) -> anyhow::Result<Vec<String>> {
    use lanusb_core::system_changes::{self as sc, RealSys};
    let net = lanusb::server_admin::ServerSettings::system().net_ports();
    Ok(if cfg!(windows) {
        let dir = install_dir.or_else(|| std::env::current_exe().ok().and_then(|e| e.parent().map(PathBuf::from))).context(lanusb_core::tr!("cartella dell'installazione", "installation folder"))?;
        sc::windows_setup(&RealSys, &sc::WinInstall { dir, role, keep_awake, vpn_networks, net }, journal)
    } else if cfg!(target_os = "linux") {
        sc::linux_setup(&RealSys, &role, &net, journal)
    } else {
        vec![lanusb_core::tr!("macOS: servizi installati dal pacchetto", "macOS: services installed by the package").into()]
    })
}

async fn system_command(action: SystemAction) -> anyhow::Result<()> {
    use lanusb_core::system_changes::{self as sc, Journal, RealSys};
    let data = default_data_dir();
    match action {
        SystemAction::Setup { role, servers, keep_awake, vpn_networks, install_dir } => {
            if let Some(bad) = vpn_networks.iter().find(|n| !sc::valid_network(n)) {
                anyhow::bail!("{}", lanusb_core::tr!(format!("rete VPN non valida: {bad} (es. 10.8.0.0/24)"), format!("invalid VPN network: {bad} (e.g. 10.8.0.0/24)")));
            }
            let saved = lanusb::config::InstallConfig::load();
            // Senza ruolo (aggiornamento): si rifà la configurazione con il
            // ruolo, i principali e le scelte dell'installazione.
            let (role, servers, keep_awake) = match role {
                Some(RoleArg::Server) => (Role::Server, servers, keep_awake),
                Some(RoleArg::Client) => (Role::Client, servers, keep_awake),
                Some(RoleArg::Both) => (Role::Both, servers, keep_awake),
                None => match saved.role.clone() {
                    Some(r) => (r, if servers.is_empty() { saved.servers.clone() } else { servers }, keep_awake || saved.keep_awake),
                    None => anyhow::bail!("{}", lanusb_core::tr!("nessun ruolo salvato: indica --role", "no saved role: pass --role")),
                },
            };
            let vpn_networks = if vpn_networks.is_empty() { saved.vpn_networks.clone() } else { vpn_networks };
            // Ruolo cambiato: l'avvio automatico torna quello del nuovo ruolo.
            let autostart = if saved.role.as_ref() == Some(&role) { saved.autostart } else { None };
            let cfg = lanusb::config::InstallConfig { role: Some(role.clone()), servers, keep_awake, vpn_networks: vpn_networks.clone(), autostart };
            cfg.save().context(lanusb_core::tr!("configurazione non salvata (serve l'amministratore)", "configuration not saved (administrator rights needed)"))?;
            let mut journal = Journal::load(&data);
            let log = configure_system(role, keep_awake, vpn_networks, install_dir, &mut journal)?;
            log.iter().for_each(|l| lanusb::logfile::print_line(l));
        }
        SystemAction::ApplyUpdate { package, stay } => {
            let target = lanusb_core::update::PackageTarget::current().ok_or_else(|| anyhow::anyhow!(lanusb_core::tr!("sistema non supportato", "unsupported system")))?;
            let package = std::path::absolute(&package)?;
            lanusb::updater::spawn_installer(target, &package)?;
            println!("{}", lanusb_core::tr!(format!("installazione avviata: {}", package.display()), format!("installation started: {}", package.display())));
            std::thread::sleep(std::time::Duration::from_secs(stay));
        }
        SystemAction::Revert { purge } => {
            let mut journal = Journal::load(&data);
            let failed = journal.revert_all(&RealSys);
            for (c, e) in &failed {
                lanusb::logfile::print_line(&format!("✗ {}: {e}", c.describe_it()));
            }
            if purge {
                purge_everything(&data);
            }
            println!("{}", lanusb_core::tr!(format!("Sistema riportato allo stato precedente{}.", if failed.is_empty() { "" } else { lanusb_core::tr!(" (con le eccezioni elencate)", " (with the exceptions listed)") }), format!("System restored to its previous state{}.", if failed.is_empty() { "" } else { lanusb_core::tr!(" (con le eccezioni elencate)", " (with the exceptions listed)") })));
        }
        SystemAction::Changes => {
            for c in Journal::load(&data).changes {
                lanusb::logfile::print_line(&c.describe_it());
            }
        }
        SystemAction::Autostart { mode } => {
            use lanusb::config::AutoStart;
            let mut cfg = lanusb::config::InstallConfig::load();
            if let Some(m) = mode {
                cfg.autostart = Some(match m {
                    AutoStartArg::None => AutoStart::None,
                    AutoStartArg::Client => AutoStart::Client,
                    AutoStartArg::Server => AutoStart::Server,
                    AutoStartArg::Both => AutoStart::Both,
                });
                // Parte che su questo PC non c'è ancora (server che diventa
                // anche client, o il contrario): si prepara adesso. Fino alla
                // 0.4.6 bisognava reinstallare LanUSB.
                let wider = cfg.role.as_ref().map(|r| (r.clone(), lanusb::config::widened(r, cfg.autostart())));
                let not_saved = || lanusb_core::tr!("impostazione non salvata (serve l'amministratore)", "setting not saved (administrator rights needed)");
                let mut failed: Vec<String> = Vec::new();
                match wider {
                    Some((old, new)) if old != new => {
                        // Prova di scrittura prima di toccare il sistema.
                        cfg.save().context(not_saved())?;
                        tracing::info!("ruolo di questo PC: da {old:?} a {new:?}");
                        // Su Linux il servizio si riavvia qui dentro e deve
                        // già leggere il ruolo nuovo; altrove riparte da solo
                        // quando lo vede, a programmi già installati.
                        cfg.role = Some(new.clone());
                        if cfg!(target_os = "linux") {
                            cfg.save().context(not_saved())?;
                        }
                        let mut journal = Journal::load(&data);
                        let log = configure_system(new, cfg.keep_awake, cfg.vpn_networks.clone(), None, &mut journal)?;
                        log.iter().for_each(|l| lanusb::logfile::print_line(l));
                        failed = log.iter().filter_map(|l| l.strip_prefix('✗')).map(|l| l.trim().to_string()).collect();
                        cfg.save().context(not_saved())?;
                    }
                    _ => cfg.save().context(not_saved())?,
                }
                if lanusb::doctor::is_admin() {
                    lanusb::doctor::save_fix_errors(&failed);
                }
            }
            let on = |b: bool| if b { lanusb_core::tr!("sì", "yes") } else { lanusb_core::tr!("no", "no") };
            println!("{}: {}", lanusb_core::tr!("Client all'accesso", "Client at sign-in"), on(cfg.starts_client()));
            println!("{}: {}", lanusb_core::tr!("Server all'accensione", "Server at start-up"), on(cfg.starts_server()));
        }
        SystemAction::ServerOnly { mode, no_desktop } => {
            if !cfg!(target_os = "linux") {
                anyhow::bail!("{}", lanusb_core::tr!("disponibile solo su Debian e Raspberry Pi OS", "available only on Debian and Raspberry Pi OS"));
            }
            if mode.is_some() && !std::path::Path::new("/run/systemd/system").exists() {
                anyhow::bail!("{}", lanusb_core::tr!("il sistema non è avviato con systemd: niente da spegnere", "the system was not started with systemd: nothing to turn off"));
            }
            if mode.is_some() && !lanusb::doctor::is_admin() {
                anyhow::bail!("{}", lanusb_core::tr!("serve l'amministratore: sudo lanusb system server-only …", "administrator rights needed: sudo lanusb system server-only …"));
            }
            let mut journal = Journal::load(&data);
            match mode {
                Some(OnOffArg::On) => {
                    let log = sc::server_only_on(&RealSys, &mut journal, no_desktop);
                    log.iter().for_each(|l| lanusb::logfile::print_line(l));
                    if !journal.changes.iter().any(sc::Change::is_server_only) {
                        println!("{}", lanusb_core::tr!("Niente da spegnere: i servizi superflui non ci sono o sono già spenti.", "Nothing to turn off: the unneeded services are missing or already off."));
                    } else {
                        println!("{}", lanusb_core::tr!("Solo server attivo. Per tornare come prima: sudo lanusb system server-only off", "Server only is on. To go back: sudo lanusb system server-only off"));
                    }
                }
                Some(OnOffArg::Off) => {
                    let failed = sc::server_only_off(&RealSys, &mut journal);
                    for (c, e) in &failed {
                        lanusb::logfile::print_line(&format!("✗ {}: {e}", c.describe_it()));
                    }
                    println!("{}", lanusb_core::tr!(format!("Servizi riaccesi come prima{}.", if failed.is_empty() { "" } else { " (con le eccezioni elencate)" }), format!("Services back as before{}.", if failed.is_empty() { "" } else { " (with the exceptions listed)" })));
                }
                None => {
                    let on: Vec<_> = journal.changes.iter().filter(|c| c.is_server_only()).collect();
                    if on.is_empty() {
                        println!("{}", lanusb_core::tr!("Solo server: spento (sudo lanusb system server-only on per attivarlo).", "Server only: off (sudo lanusb system server-only on to turn it on)."));
                    }
                    for c in on {
                        lanusb::logfile::print_line(&c.describe_it());
                    }
                }
            }
        }
        SystemAction::VirtualDisplay { inf, nefcon } => {
            let mut journal = Journal::load(&data);
            sc::install_virtual_display(&RealSys, &mut journal, &inf, &nefcon)?;
            println!("{}", lanusb_core::tr!("Schermo virtuale installato.", "Virtual screen installed."));
        }
    }
    Ok(())
}

/// Disinstallazione completa: icone, dati di tutti gli utenti, dati di
/// sistema, configurazione, registri.
fn purge_everything(data: &std::path::Path) {
    use lanusb_core::shortcuts::Platform;
    use lanusb_core::system_changes as sc;
    let platform = Platform::current();
    let users_root = match platform {
        Platform::Windows => std::env::var_os("PUBLIC").and_then(|p| PathBuf::from(p).parent().map(PathBuf::from)).unwrap_or_else(|| PathBuf::from(r"C:\Users")),
        Platform::Linux => PathBuf::from("/home"),
        Platform::MacOs => PathBuf::from("/Users"),
    };
    let mut user_dirs = sc::per_user_data_dirs(&users_root, platform);
    if platform == Platform::Linux {
        user_dirs.extend(sc::per_user_data_dirs(std::path::Path::new("/"), platform).into_iter().filter(|p| p.starts_with("/root")));
    }
    let manifests: Vec<PathBuf> = user_dirs.iter().map(|d| d.join("shortcuts.json")).filter(|m| m.exists()).collect();
    for f in sc::shortcut_files_from_manifests(&manifests) {
        let _ = if f.is_dir() { std::fs::remove_dir_all(&f) } else { std::fs::remove_file(&f) };
    }
    // «Stampa con LanUSB» scelto dagli utenti: Linux accanto ai dati
    // (~/.local/share/applications), Windows nel registro di ogni utente
    // con la sessione caricata.
    if platform == Platform::Linux {
        for d in &user_dirs {
            if let Some(share) = d.parent() {
                let _ = std::fs::remove_file(share.join("applications/lanusb-print.desktop"));
            }
        }
    }
    if platform == Platform::Windows {
        let _ = lanusb_core::backend::run(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", "Get-ChildItem Registry::HKEY_USERS | ForEach-Object { foreach ($e in '.jpg','.jpeg','.png','.tif','.tiff','.bmp','.gif') { Remove-Item -LiteralPath ('Registry::' + $_.Name + '\\Software\\Classes\\SystemFileAssociations\\' + $e + '\\shell\\LanUSB.Print') -Recurse -Force -ErrorAction SilentlyContinue } }"],
        );
    }
    for d in user_dirs {
        let _ = if d.is_dir() { std::fs::remove_dir_all(&d) } else { std::fs::remove_file(&d) };
    }
    let cfg = lanusb::config::config_path();
    let _ = std::fs::remove_file(&cfg);
    if let Some(dir) = cfg.parent().filter(|d| d.ends_with("lanusb")) {
        let _ = std::fs::remove_dir(dir);
    }
    // Cartelle di scambio con i programmi remoti (solo quella di LanUSB).
    let x = lanusb::exchange::root(data);
    if x.file_name().is_some_and(|n| n.eq_ignore_ascii_case("lanusb") || n == "scambio") {
        let _ = std::fs::remove_dir_all(&x);
    }
    // Dati di sistema (impostazioni dispositivi, aggiornamenti, registro modifiche).
    let _ = std::fs::remove_dir_all(data);
}

async fn open_app(app: &str, server: Option<&str>, client_name: &str, on_server: bool) -> anyhow::Result<()> {
    let label = server.unwrap_or("server");
    let api = lanusb::net::Connector::system().connect(server).await.with_context(|| lanusb_core::tr!(format!("il PC {label} non risponde: è acceso e con LanUSB aperto?"), format!("the PC {label} does not answer: is it on with LanUSB running?")))?;
    let offers = api.apps(client_name).await.with_context(|| lanusb_core::tr!(format!("il PC {label} non risponde: è acceso e con LanUSB aperto?"), format!("the PC {label} does not answer: is it on with LanUSB running?")))?;
    let offer = lanusb_core::shortcuts::find_offer(&offers, app).with_context(|| lanusb_core::tr!(format!("«{app}» non è più offerto a {client_name} dal PC {label}"), format!("“{app}” is no longer offered to {client_name} by the PC {label}")))?;
    if !on_server {
        // La finestra del programma arriva qui, nell'interfaccia di LanUSB.
        return lanusb::gui::run(Some(format!("app/{}", offer.id)), Some(api.host_port()), true, lanusb::gui::Opened::Print(vec![])).await;
    }
    let outcome = api.open_app(&offer.id, client_name).await?;
    let how = match outcome {
        lanusb_core::apphost::LaunchOutcome::Attached { .. } => lanusb_core::tr!("era già aperto", "was already open"),
        lanusb_core::apphost::LaunchOutcome::Started { .. } => lanusb_core::tr!("aperto ora", "opened now"),
    };
    println!("{}", lanusb_core::tr!(format!("{} · {} sul server: {how}.", offer.name, offer.device_name), format!("{} · {} on the server: {how}.", offer.name, offer.device_name)));
    Ok(())
}

/// Finisce quando chi ha lanciato il comando chiude il suo ingresso.
///
/// In un thread a parte e non con `spawn_blocking` (o `tokio::io::stdin`): alla
/// fine del programma tokio aspetta i suoi thread, e con l'ingresso ancora
/// aperto il comando restava appeso anche quando il server aveva già ripreso
/// il dispositivo. Per la finestra era ancora «in uso»: c'era «Rilascia»
/// invece di «Usa in USB fisico», e i preferiti non si ricollegavano.
async fn stdin_closed() {
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let started = std::thread::Builder::new().name("lanusb-ingresso".into()).spawn(move || {
        use std::io::Read;
        let mut b = [0u8; 64];
        while matches!(std::io::stdin().read(&mut b), Ok(n) if n > 0) {}
        let _ = tx.send(());
    });
    if started.is_err() {
        std::future::pending::<()>().await;
    }
    let _ = rx.await;
}

/// Notifiche di sistema durante l'uso di un dispositivo.
struct UseNotifier {
    device: String,
    server: String,
    /// Ha aspettato il turno: quando arriva lo si dice.
    waited: bool,
}

impl UseNotifier {
    fn on_event(&mut self, e: &UseEvent) {
        use lanusb::notify::{show, url, Note, NoteAction};
        use lanusb_core::tr;
        let d = &self.device;
        match e {
            // Aspetta davvero solo se qualcuno lo sta usando.
            UseEvent::Waiting { holder: Some(_), .. } => self.waited = true,
            UseEvent::Attached { .. } if self.waited => show(Note {
                title: tr!(format!("Tocca a te: {d} è collegato"), format!("Your turn: {d} is attached")),
                body: tr!("Puoi usarlo adesso. Torna agli altri quando lo rilasci o se resta fermo a lungo.", "You can use it now. It goes back to the others when you release it or if it stays idle for long.").into(),
                actions: vec![],
            }),
            UseEvent::HandoffRequested { to, remaining, can_extend, extension, session } => {
                let s = session.0.to_string();
                let mut actions = vec![NoteAction { label: tr!("Cedi ora", "Hand over now").into(), url: url("release", &[("server", &self.server), ("session", &s)]) }];
                if *can_extend {
                    actions.push(NoteAction {
                        label: tr!(format!("Mi servono {}", format::dur(*extension)), format!("I need {}", format::dur(*extension))),
                        url: url("extend", &[("server", &self.server), ("session", &s)]),
                    });
                }
                show(Note {
                    title: tr!(format!("{to} chiede {d}"), format!("{to} asks for {d}")),
                    body: tr!(
                        format!("Passerà a {to} tra {} (o appena finisce il lavoro in corso). Se non lo usi più, cedilo subito.", format::dur(*remaining)),
                        format!("It will pass to {to} in {} (or as soon as the current job ends). If you no longer use it, hand it over now.", format::dur(*remaining))
                    ),
                    actions,
                });
            }
            UseEvent::SerialPorts { ports } => show(Note {
                title: tr!(format!("{d}: {}", ports.join(", ")), format!("{d}: {}", ports.join(", "))),
                body: tr!("Porta seriale pronta su questo PC: sceglila nel programma della stampante, del laser o della CNC.", "Serial port ready on this PC: choose it in the printer, laser or CNC program.").into(),
                actions: vec![],
            }),
            _ => {}
        }
    }

    fn on_end(&self, end: &UseEnd) {
        use lanusb::notify::{show_now, Note};
        use lanusb_core::tr;
        let d = &self.device;
        match end {
            UseEnd::Released | UseEnd::Revoked(lanusb_core::arbiter::RevokeReason::Released) => {}
            UseEnd::Revoked(lanusb_core::arbiter::RevokeReason::IdleAlone) => show_now(Note {
                title: tr!(format!("{d} è stato scollegato da questo PC"), format!("{d} was detached from this PC")),
                body: tr!("Era fermo da tempo. Per usarlo ancora apri LanUSB e premi «Usa in USB fisico».", "It had been idle for a long time. To use it again open LanUSB and press “Use as physical USB”.").into(),
                actions: vec![],
            }),
            // Tolto senza che nessun altro l'abbia preso: fino alla 0.4.5
            // si leggeva «è passato a un altro client» anche qui.
            UseEnd::Revoked(lanusb_core::arbiter::RevokeReason::DeviceRemoved) => show_now(Note {
                title: tr!(format!("{d} non è più collegato al server"), format!("{d} is no longer connected to the server")),
                body: tr!("Spento, riavviato o senza cavo. Quando torna lo riprendi da LanUSB.", "Switched off, restarted or unplugged. When it comes back you can take it again from LanUSB.").into(),
                actions: vec![],
            }),
            UseEnd::Revoked(lanusb_core::arbiter::RevokeReason::HeartbeatLost) => show_now(Note {
                title: tr!(format!("{d}: collegamento perso"), format!("{d}: connection lost")),
                body: tr!("Per qualche secondo il server non ha più sentito questo PC. Puoi riprenderlo da LanUSB.", "For a few seconds the server could not hear this PC. You can take it again from LanUSB.").into(),
                actions: vec![],
            }),
            UseEnd::Revoked(lanusb_core::arbiter::RevokeReason::ModeChanged) => show_now(Note {
                title: tr!(format!("{d} è stato scollegato da questo PC"), format!("{d} was detached from this PC")),
                body: tr!("Sul server è cambiato il modo in cui è condiviso.", "The way it is shared was changed on the server.").into(),
                actions: vec![],
            }),
            UseEnd::Revoked(r) => show_now(Note {
                title: tr!(format!("{d} è passato a un altro client"), format!("{d} went to another client")),
                body: tr!(format!("Motivo: {}. Puoi richiederlo da LanUSB.", r.label_it()), format!("Reason: {}. You can request it again from LanUSB.", r.label_it())),
                actions: vec![],
            }),
            UseEnd::Lost => show_now(Note {
                title: tr!(format!("{d}: collegamento perso"), format!("{d}: connection lost")),
                body: tr!("Il server non riconosce più l'uso del dispositivo (riavviato o fuori rete).", "The server no longer recognises the use of the device (restarted or off the network).").into(),
                actions: vec![],
            }),
        }
    }
}

fn print_event(e: UseEvent) {
    lanusb::logfile::line(if matches!(e, UseEvent::AttachRetry { .. }) { "WARN" } else { "INFO" }, &format!("uso: {e:?}"));
    match e {
        UseEvent::Waiting { position, holder } => match holder {
            Some(h) => println!("{}", lanusb_core::tr!(format!("In coda: posizione {position}. Ora lo usa {h}."), format!("Queued: position {position}. {h} is using it now."))),
            None => println!("{}", lanusb_core::tr!(format!("In coda: posizione {position}."), format!("Queued: position {position}."))),
        },
        UseEvent::Granted => println!("{}", lanusb_core::tr!("Tocca a te.", "Your turn.")),
        UseEvent::Attached { port } => println!("{}", lanusb::gui::said_attached(&port.to_string())),
        UseEvent::Local => println!("{}", lanusb::gui::said_local()),
        UseEvent::AttachRetry { attempt, error } => println!("{}", lanusb_core::tr!(format!("Collegamento, tentativo {attempt}: {error}"), format!("Connecting, attempt {attempt}: {error}"))),
        UseEvent::HandoffRequested { to, remaining, can_extend, .. } => println!("{}", lanusb_core::tr!(format!("{to} chiede il dispositivo: passerà a {to} tra {} (o a lavoro finito){}.",
            format::dur(remaining),
            if can_extend { "" } else { ", non prorogabile" }), format!("{to} asks for the device: it will pass to them in {} (or when the job is done){}.",
            format::dur(remaining),
            if can_extend { "" } else { ", cannot be extended" }))),
        UseEvent::HandoffCleared => println!("{}", lanusb_core::tr!("Richiesta di passaggio ritirata.", "Hand-over request withdrawn.")),
        UseEvent::Flow { .. } => {}
        UseEvent::SerialPorts { ports } => println!("{}", lanusb_core::tr!(format!("Porta seriale su questo PC: {} (sceglila nel programma: LightBurn, PrusaSlicer, Cura, OctoPrint...).", ports.join(", ")), format!("Serial port on this PC: {} (choose it in your program: LightBurn, PrusaSlicer, Cura, OctoPrint...).", ports.join(", ")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ogni aiuto dei comandi ha la versione inglese.
    #[test]
    fn every_help_text_has_english() {
        fn check(c: &clap::Command, path: &str, missing: &mut Vec<String>) {
            let texts = c.get_about().into_iter().map(ToString::to_string).chain(c.get_arguments().filter(|a| !a.is_hide_set()).filter_map(|a| a.get_help()).map(ToString::to_string));
            missing.extend(texts.filter(|t| cli_en::help(t).is_none()).map(|t| format!("{path}: {t}")));
            for s in c.get_subcommands().filter(|s| !s.is_hide_set()) {
                check(s, &format!("{path} {}", s.get_name()), missing);
            }
        }
        let mut missing = Vec::new();
        check(&<Cli as clap::CommandFactory>::command(), "lanusb", &mut missing);
        assert!(missing.is_empty(), "{}", missing.join("\n"));
    }
}
