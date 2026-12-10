# LanUSB: piano di lavoro della notte (10 dicembre 2026, ora italiana)

Regole fisse:
- Rispondere in italiano. La mail dell'utente non va mai in richieste esterne.
- Ogni commit termina con le righe:
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01UZNPTMHUaY6N4HBoefNc57
- Nessun nome di modello nel codice o nei commit. Nessuna PR.
- Durante la notte si lavora sul ramo `claude/wip-0.3.9`. Dopo ogni blocco si fa commit e push
  su quel ramo: la CI gira anche lì (Linux, Windows, macOS, GUI, Docker) e serve da controllo.
- Su `main` va un solo commit, alla chiusura, con l'aumento di versione: è quello che fa partire
  la release.
- GitHub GraphQL è bloccato: usare `gh api` (REST).
- Clippy con `-D warnings`: su Linux, con `--target x86_64-pc-windows-gnu` e su armv7 (time_t a 32 bit).

## 02:31 – Blocco A: chiudere i controlli della 0.3.9 (≈40 min)
1. Prove e controlli:
   - `cargo test --workspace`;
   - clippy su Linux, Windows e armv7;
   - `node --check` su gui/app.js;
   - `.github/scripts/gui-float.js`;
   - `check-encoding.sh`.
2. Commit e push sul ramo `claude/wip-0.3.9`, poi controllare la CI del ramo con REST.

## 03:10 – Blocco B: ricerca sul web e su GitHub, priorità (≈65 min, fino alle 04:15)
Passaggi lunghi, un argomento alla volta. Per ogni progetto annotare:
- che cosa fa meglio di LanUSB;
- l'idea o il pezzo da prendere;
- la licenza;
- dove andrebbe nel nostro codice.

**Licenze (LanUSB è proprietario, vedi docs/LICENZE.md):**
- Codice da copiare o adattare: solo MIT, Apache-2.0, BSD, ISC, zlib o simili. Va citato in
  docs/LICENZE.md.
- Progetti GPL, LGPL o AGPL: solo come idee, protocolli e formati documentati, oppure come
  programma esterno separato (come già con ffmpeg). Mai codice copiato.

B1. **Condivisione USB in rete e progetti simili**:
- usbip (kernel Linux);
- usbip-win2;
- VirtualHere (chiuso: solo funzioni e interfaccia);
- USB Redirector, FlexiHub, SPICE usbredir;
- progetti Rust su USB/IP (es. jiegec/usbip);
- nusb e rusb per l'accesso USB in Rust.
Temi: compressione, latenza, isocrono (webcam e audio), riconnessione, dispositivi compositi,
interfaccia.

B2. **Stampa**:
- CUPS e PAPPL (Apache-2.0);
- ipp-usb (BSD-2) e IPP-over-USB;
- IPP Everywhere, filtri (cups-filters, libcupsfilters);
- Gutenprint (stampanti fotografiche);
- stampa driverless su Windows (Mopria / IPP class driver) e su macOS (AirPrint).
Temi: coda condivisa, stato e inchiostro (SNMP / IPP printer-state), stampa senza driver sui
client.

B3. **Scansione**:
- SANE, sane-airscan, eSCL / AirScan;
- WSD-Scan / WIA su Windows;
- scanservjs, simple-scan, NAPS2 (multipiattaforma);
- progetti eSCL in Rust o Go.
Temi: scanner condiviso senza driver sui client, ADF fronte/retro, OCR, PDF ricercabile.

B4. **Epson**:
- epson-inkjet-printer-escpr / escpr2;
- epsonscan2;
- comandi ESC/P-R ed ESC/POS (stampanti di scontrini);
- livelli d'inchiostro (es. reinkpy, epson-printer-snmp);
- Epson Connect / Scan to Cloud come idea di funzione.

B5. **DNP** (sublimazione per foto e kiosk):
- backend dnpds40 di Gutenprint (selphy_print di Solomon Peachy);
- formati e stato (contatore stampe, nastro rimasto);
- gestione da più postazioni (fotografi ed eventi).

B6. **Nikon e fotocamere**:
- libgphoto2 e gphoto2 (PTP/MTP, controllo remoto e tethering, live view);
- Nikon SDK (chiuso: solo idee);
- digiCamControl, Entangle;
- progetti Rust PTP (es. ptp, libptp).
Temi:
- fotocamera condivisa come AutoShare: scaricare foto, scatto remoto, live view come webcam
  di rete;
- tethering per fotografi verso più postazioni.

B7. **Trasmissione e registrazione video**:
- ffmpeg, GStreamer;
- OBS (WebRTC / WHIP);
- mediamtx (MIT), go2rtc (MIT);
- Sunshine e Moonlight (desktop e app remote);
- RustDesk (AGPL: solo idee);
- v4l2loopback e akvcam;
- WebCodecs nel browser;
- registrazione su disco con rotazione.
Temi:
- H.264/H.265 con encoder hardware al posto di MJPEG;
- WebRTC per latenza bassa;
- registrazione della webcam condivisa e delle app remote;
- meno CPU.

B8. **Altre classi USB da gestire**:
- MTP/PTP, CCID (smart card), MIDI, audio, FIDO;
- CDC-ACM, FTDI, CH340;
- etichettatrici, lettori di codici a barre, bilance, tavolette, controller.

B9. **Meno CPU e RAM nei servizi Rust**:
- tokio (thread, blocking pool);
- allocatori (mimalloc, jemalloc), profilo release;
- cattura video con zero-copy.

Risultato: elenco con priorità in questo file (cosa entra stanotte, cosa dopo) e i pezzi
utilizzabili con la loro licenza.

## 04:15 – Blocco C: multifunzione e dispositivi compositi (≈50 min)
- Riconoscere le funzioni di un dispositivo composito dalle interfacce USB (classi 07 stampa,
  06 immagini, 08 archiviazione, 02/0A comunicazione, 03 HID, 0B smart card, 01 audio).
- Mostrarle nella GUI come un solo dispositivo con più funzioni.
- AutoShare per funzione, anche in contemporanea. In alternativa, l'intero dispositivo in USB
  fisico a un client.
- Scansione driverless (eSCL) e stampa IPP dove possibile, con le idee di B2 e B3.
- Prove con dispositivi finti e test.

## 05:05 – Blocco D: nuove tipologie e dispositivi dedicati (≈35 min)
- Le prime per priorità da B4–B8, ad esempio:
  - fotocamere Nikon e altre PTP come AutoShare (foto, scatto remoto);
  - stato di Epson e DNP (inchiostro, nastro, contatore);
  - CCID con indicazioni chiare.
- Per ognuna: riconoscimento, profilo d'uso, GUI, test.

## 05:40 – Blocco E: meno CPU e RAM (≈40 min)
- Misurare RSS e CPU a riposo del servizio e della GUI.
- Proxy della GUI in streaming, senza tenere in memoria fino a 1 GB.
- Eventi al posto dei controlli a intervallo.
- Cattura delle app remote senza lavoro inutile e con buffer riusati.
- Thread tokio e profilo release, con le idee di B7 e B9.
- Rimisurare e annotare la differenza.

## 06:20 – Blocco F: rifiniture (≈20 min)
Piccoli difetti, testi, messaggi d'errore. Niente lavori grandi.

## 06:40 – Chiusura (≈20 min)
1. Tutte le prove e i controlli (come nel Blocco A).
2. Versione in Cargo.toml: 0.3.9, oppure 0.4.0 se il supporto ai multifunzione è entrato.
3. Un solo commit su `main` (squash del ramo), push, controllo di CI e release con REST.
4. Resoconto in italiano alle 7:
   - cosa è stato fatto, cosa resta e cosa è stato rimandato;
   - le idee prese dai progetti analizzati, con la loro licenza;
   - la domanda ancora aperta sulle scorciatoie.

## Note dei blocchi

### Esito del Blocco B (ricerca)

**Spunti trovati, con licenza:**

- **ipp-usb** (OpenPrinting, BSD-2, Go):
  - le multifunzione recenti parlano IPP ed eSCL direttamente sulla USB (interfaccia 07/01/04);
  - LanUSB ha già `Access::IppUsb`;
  - spunto: sul server Linux usare ipp-usb (programma esterno) e far arrivare ai client stampa e
    scansione senza driver.
- **AirSane** (GPL-3): server eSCL sopra SANE, usato da Windows 10/11, Image Capture e
  sane-airscan.
  - Solo idea: il protocollo eSCL è pubblicato da Mopria.
  - Spunto: il server LanUSB espone ogni scanner AutoShare (anche la parte scanner delle
    multifunzione) come scanner di rete eSCL, annunciato con mDNS `_uscan._tcp`.
  - Così si scansiona da Windows («Aggiungi scanner»), da macOS, da Linux e dai telefoni senza
    driver.
- **mdns-sd** (MIT/Apache-2.0, crate Rust senza runtime async): per annunciare `_uscan._tcp` e,
  più avanti, `_ipp._tcp`.
- **PAPPL** (Apache-2.0, C): IPP Everywhere completo, da usare come riferimento per una futura
  stampante IPP di LanUSB (stampa senza driver sui client). Non entra stanotte: lavoro grande.
- **Gutenprint / escputil / selphy_print** (GPL):
  - Epson: livelli d'inchiostro con il «remote mode» ESC/P (protocollo documentato, campo ST
    con stato, errori e inchiostri);
  - DNP: stato del supporto e contatori, tramite i backend CUPS dnpds40 (programma esterno,
    opzione -s) e i marker CUPS (`marker-levels`);
  - spunto: leggere i marker CUPS della coda (lpstat / IPP Get-Printer-Attributes) e
    mostrarli, senza codice GPL.
- **gphoto2 / libgphoto2** (GPL/LGPL, programma esterno): Nikon e altre PTP.
  - `gphoto2 --capture-movie --stdout | ffmpeg` dà la vista dal vivo come video; lo scatto
    remoto c'è con `--capture-image-and-download`.
  - Spunto: fotocamera AutoShare con scatto remoto, scarico foto e vista dal vivo nello stream
    video già esistente.
- **go2rtc / mediamtx** (MIT):
  - scelta automatica WebRTC > MSE > MJPEG;
  - H.264/H.265 con ffmpeg (anche encoder hardware);
  - spunto per una 0.4: H.264 con encoder hardware (ffmpeg h264_nvenc/qsv/amf/vaapi) e nel
    browser WebCodecs VideoDecoder (optimizeForLatency, Annex B, coda limitata). noVNC lo fa
    già così.
- **usbip-win2 / usbipd-win**: isocrono (webcam e audio) e dispositivi compositi; LanUSB usa
  già usbipd-win e usbip-win2.
- **VirtualHere** (chiuso): server leggero su Pi e NAS, uso automatico dei dispositivi.
  LanUSB lo copre già con preferiti e auto-connessione.
- **nusb** (Rust puro): accesso USB senza libusb, eventi di collegamento (hotplug). Spunto per
  ridurre i controlli a intervallo.
- **CCID / smart card via USB/IP**: problemi noti di timeout e sospensione USB. Indicazione: solo
  USB fisico, niente sospensione, uso esclusivo.
- **Allocatori**:
  - glibc tiene la memoria dei thread (arene) dopo i picchi;
  - con jemalloc la RSS torna alla base a riposo;
  - con glibc si può chiamare `malloc_trim` o limitare le arene;
  - spunto per il Blocco E: misurare e, su Linux, chiamare malloc_trim dopo i lavori grandi.

**Priorità stanotte:**

- **C1**: funzioni dei dispositivi compositi dalle interfacce.
  - Una multifunzione è una stampante con scanner (e lettore di schede): la scansione AutoShare
    è offerta anche sulle multifunzione.
  - La GUI mostra le funzioni.
- **C2**: scanner di rete senza driver (eSCL / AirScan) per ogni scanner AutoShare, con
  annuncio mDNS.
  - Opzione del server, spenta all'inizio.
  - Le scansioni passano dalla stessa coda AutoShare.
- **D1**: stato dei consumabili (inchiostro, nastro DNP) dai marker CUPS della coda, mostrato
  nella GUI.
- **D2**: fotocamere PTP (Nikon e altre) con gphoto2 come programma esterno: riconoscimento,
  indicazioni e, se c'è tempo, scatto remoto e scarico foto.
- **D3**: lettori di smart card (CCID, classe 0x0B) riconosciuti, con avviso «solo USB fisico,
  uso esclusivo».
- **E**: proxy della GUI in streaming, malloc_trim su Linux, cattura solo con chi guarda,
  misure.

**Dopo (0.4):**

- stampante IPP Everywhere di LanUSB (stampa senza driver);
- video H.264 con encoder hardware e WebCodecs;
- vista dal vivo delle fotocamere come webcam;
- nusb per gli eventi di collegamento.

## Esito del Blocco D (finito alle 03:40 circa, in anticipo)

- D1 fatto: `supplies.rs` (IPP Get-Printer-Attributes verso il CUPS locale),
  `GET /api/v1/devices/K/supplies`, pillole nella scheda della stampante
  (livelli con colore, avvisi carta/coperchio/consumabile), cache GUI 60 s.
  Provato con CUPS vero (coda Prova_DNP) e nel test multifunzione.
- D2 fatto: `camera.rs` con gphoto2 come programma esterno (LGPL, non
  collegato): elenco file (`--parsable`), scarico in streaming (`--stdout`,
  niente buffer in RAM), scatto (`--capture-image-and-download --keep`),
  anteprima (`--capture-preview`). Endpoint `/camera`, `/camera/file`,
  `/camera/capture`, `/camera/preview`; servizio «camera»; dialogo GUI
  «Foto e scatto…». Test `tests/camera.rs` con la fotocamera virtuale
  «Directory Browse» (si salta se gphoto2 manca).
- D3 fatto: pillola «Solo USB fisico, uso esclusivo» per i lettori CCID.
- Docs: AUTOSHARE.md (fotocamere, smart card, consumabili).
- Da ricordare in chiusura: «dalla 0.3.9» nei documenti se la versione
  diventa 0.4.0; LICENZE.md: gphoto2 (LGPL, programma esterno) e mdns-sd.

## Esito del Blocco E (03:55 circa)

Misure (server in release, backend di prova, container Linux):
- a riposo: 11,4 MB di RAM, 7 thread, CPU 0%;
- carico: 8 download da 200 MB + caricamento da 100 MB + ZIP insieme
  (1,8 GB in 1,6 s): picco 27 MB, CPU 2,5 s; trasferimenti già in streaming;
- dopo il carico la RAM restava a 25 MB (glibc trattiene) → con `mem.rs`
  (M_ARENA_MAX=4 e malloc_trim ogni 30 s, solo Linux glibc) picco 24,6 MB
  e ritorno a 16 MB.
Fatto:
- proxy della GUI: i caricamenti oltre 8 MB passano in streaming (prima
  restavano interi in memoria, fino a 1 GB, più una copia compressa); zstd
  al volo solo se l'inizio si comprime; accesso rinnovato prima (un flusso
  non si rispedisce). Test in `tests/transfers.rs`.
- app remote: cattura adattiva, 4 immagini/s quando le finestre sono ferme
  e nessuno le usa da 2 s; piena al primo cambiamento o input.
- verificato: webcam e app remote non catturano senza spettatori.
Non fatto (0.4): riuso dei buffer di cattura (grab_pixels alloca ogni
immagine), H.264 al posto dei JPEG.

## Fuori programma (03:45): test instabile della CI
`two_viewers_one_controller` / `print_wizard_for_one_client` fallivano a volte
in CI (da 0e558c5). Causa vera nel server: in `remote_viewer` lo stato
iniziale veniva mandato e solo dopo si segnavano visti i cambiamenti; se il
programma diventava «in esecuzione» in quell'attimo, la postazione restava
su «in avvio». Corretto l'ordine. Su un solo core: prima 1 fallimento su 20,
dopo 0 su 40.

## Extra (04:10): mirino dal vivo delle fotocamere
- `GET /api/v1/devices/K/camera/live` (MJPEG, `?once=1`): gphoto2
  `--capture-movie --stdout` nel flusso video condiviso (chiave `ptp:K`),
  visibile da più postazioni insieme. `VideoHub::free` ferma subito il
  flusso senza spettatori (prima aspettava 10 s) così scatto/elenco/scarico
  riprendono la fotocamera in ~130 ms; con spettatori: 409 spiegato.
- GUI: pulsante «Dal vivo» / «Ferma dal vivo» nel dialogo della fotocamera.
- Test con un gphoto2 finto che manda immagini (tests/camera.rs).
- Messaggi del video resi neutri («il dispositivo non dà immagini»).

## Extra (04:30): avvisi delle stampanti
- Il server legge ogni minuto lo stato delle code delle stampanti AutoShare
  (CUPS); un avviso nuovo (carta finita, inceppamento, consumabile finito o
  quasi, coperchio aperto, stampante spenta) → avvenimento `printer_alert`
  → notifica a chi ha stampato per ultimo. Alla prima lettura niente avvisi.
- Compatibilità: `EventKind::Other` (`#[serde(other)]`) così le postazioni
  da questa versione in poi ignorano tipi di avvenimento futuri invece di
  scartare la pagina intera. Le postazioni 0.3.8 non ricevono mai i
  `printer_alert`: il server li manda solo a chi chiede `ext=1` (dalla 0.3.9).
- Test vero con CUPS (`printer_alert_from_cups`, a mano): passato.

## Verifica dal vivo del proxy della GUI (04:00)
GUI vera (`lanusb gui --no-window`) + server di prova: caricati 150 MB di
dati casuali e 100 MB di testo attraverso `/api/p/s/...`: picco della GUI
20,8 MB (prima il corpo intero restava in memoria, più la copia compressa);
testo in rete 12 KB (zstd al volo), casuali spediti così come sono; file
identici. Correzione: streaming solo con corpo grande o a pezzi (una DELETE
senza corpo non passa più dalla via lenta).

## Extra (04:25): `lanusb camera`
`lanusb camera NOME list | get [FILE...] [--last N] [-o DIR] | shoot [-o FILE]`
con `ApiClient::camera_info/camera_get/camera_capture` (scarico a pezzi su
file, nomi resi sicuri con `format::safe_file_name`). Aiuto in inglese.
Test in tests/camera.rs.

### Extra: MCP e API locale
- API dell'agente: GET /api/v1/printer?device=&server= (stato, materiali, needs_attention) e POST /api/v1/camera {device, action: list|shoot} (scatto salvato in ~/Pictures/LanUSB, nessun percorso scelto dal chiamante).
- MCP: strumenti printer_status e camera; test protocol_basics aggiornato; docs/HOMELAB.md aggiornato.
- Verifica: clippy Linux/Windows/armv7 pulito, test unitari mcp/automation ok. Nessuna prova end-to-end (l'agente usa la configurazione installata del PC).

### Extra: impostazioni di scatto delle fotocamere
- camera.rs: Setting, SETTINGS (elenco consentito: expprogram, iso, shutterspeed, f-number, aperture, exposurecompensation, whitebalance, focusmode, imagequality, imageformat, capturetarget, batterylevel), parse_config da `--list-all-config` (solo RADIO/MENU/TEXT), set_settings con controllo nome/valori/sola lettura, poi --set-config e rilettura in un solo comando.
- Fotocamere senza impostazioni (Directory Browse) → elenco vuoto, non errore.
- Server GET/PUT /camera/settings (nomi fuori elenco → 400); client camera_settings/camera_set_settings; CLI `lanusb camera NOME settings [nome=valore…]`; GUI pulsante «Impostazioni» con menu, cambio immediato.
- Prove: unità reads_settings; tests/camera.rs con gphoto2 finto (ISO 200→400 scritto, valore non ammesso e sola lettura rifiutati) e virtuale (vuoto, 400, 503); Playwright con dati finti: pannello corretto, cambio ISO ok.
- Offline: run 48460096079 annullato per errore mio (avevo letto male l'ora: era partito da pochi minuti, non fermo); rilanciato come 48461361957.

### Extra: Windows, lavori in coda senza PowerShell
- Trovato: il riconciliatore conta i lavori di ogni stampante AutoShare ogni 2 s; su Windows lo faceva avviando PowerShell (Get-PrintJob), ~0,5–1 s di CPU a ogni giro per stampante.
- Ora OpenPrinterW + EnumJobsW (windows-sys, feature Win32_Foundation/Gdi/Graphics_Printing); PowerShell resta solo se la chiamata fallisce. Pausa/ripresa invariate (rare).
- Prova native_count solo su Windows (CI x64 e arm64): coda inesistente → None; «Microsoft Print to PDF», se c'è, → 0 lavori.
- wine installato per provarlo qui: wine 9 si blocca all'avvio (free(): invalid pointer anche con cmd), prova lasciata alla CI.
- Linux: lpstat ogni 2 s costa pochi ms, lasciato com'è. usbipd state ogni 2 s (Windows, .NET) resta: da rivedere con prove su Windows vero.

### Blocco F anticipato: documenti
- LICENZE.md: gphoto2 (programma esterno, GPL/LGPL), IPP verso CUPS, mdns-sd e async-compression (MIT/Apache), sezione «Spunti da altri progetti (0.3.9)» con licenze e «nessuna riga copiata» dai GPL.
- Marchi Apple tolti da AUTOSHARE.md (2 righe già presenti in main), PIANO.md, ARCHITETTURA.md, commento in recognize.rs.
- PIANO.md: fasi 5 e 7 con le parti fatte nella 0.3.9; README: stato con le novità 0.3.9.

### Extra: fotocamera come webcam
- watch_camera: per le fotocamere AutoShare /video e /snapshot usano il mirino gphoto2 (stesso flusso ptp:K della finestra); servizio «video» aggiunto alle fotocamere, quindi «Usa come webcam di questo PC» e `lanusb webcam --to virtual` funzionano; nella GUI niente «Guarda» doppio per le fotocamere.
- Prova in tests/camera.rs con il gphoto2 finto: servizi camera+video, api.video riceve JPEG, snapshot 200, fotocamera 409 mentre fa da webcam, 200 dopo.

### Extra: MCP camera settings; offline arm64
- API locale POST /api/v1/camera action=settings (+ changes), strumento MCP camera con action settings.
- Offline 48461361957 fallito su arm64: l'installer usbip-win2 0.9.8.1 si chiude con 0xC0000374 (danneggiamento heap) dopo ~39 s, lascia un'installazione a metà che il ripristino non toglie («usbip-win2 non è stato tolto»). Stesso errore su 2bdd643. Su main 743aa59 ieri sera lo stesso installer era andato (33 s). Il ramo non tocca setup, packaging né system_changes. Lanciato lo stesso workflow su main come controllo.
- Cattura finestre Windows (CreateDIBSection + to_vec a ogni fotogramma): riuso dei buffer rimandato, nessuna prova Windows della cattura in CI.

### Extra: multifunzione, stampa e scansione in contemporanea
- Trovato: la coda AutoShare era una per dispositivo; su una multifunzione una stampa (che resta «in corso» finché la coda di sistema non la finisce, fino a 30 min) bloccava le scansioni, e una scansione in attesa dell'originale bloccava le stampe.
- jobs.rs: code per (dispositivo, funzione); list() unisce le code (in corso, in coda, finiti dal più recente); finish() trova la coda giusta dal lavoro.
- Avviso stampante: il client è ora chi stampa adesso o per ultimo (prima prendeva il lavoro finito più vecchio).
- Prova multifunction_prints_and_scans_together (stampa trattenuta + scansione da un'altra postazione): passa; con il codice vecchio fallisce «scansione ferma dietro la stampa». Guardia Drop per non lasciare tokio in attesa della stampa trattenuta.

### Extra: installer che si chiude male dopo aver installato (causa del rosso offline arm64)
- Controllo su main (48463327387): tutto verde, usbip-win2 installato in 25 s. Sul ramo, 2 volte su 2: l'installer finisce («Need to restart Windows? Yes», «Will not restart Windows automatically») e poi esce con 0xC0000374. Il programma resta installato ma LanUSB lo registrava come fallito → il ripristino non lo toglieva → «usbip-win2 non è stato tolto».
- Il crash è dell'installer di terze parti (all'uscita), non di LanUSB; sembra legato allo stato della macchina arm64 (riavvio richiesto).
- install_prereq: dopo un errore, se il programma risulta installato (usbip.exe per usbip-win2, «Programmi e funzionalità» per gli altri) lo annota con un avviso; prova installer_crash_after_install_is_kept.

### Extra: disinstallazione di usbip-win2 ferma 5 minuti
- 773aea2 tutto verde (offline arm64 compreso; l'installer stavolta non si è chiuso male). Nel registro però, come su main: «✗ programma usbip-win2 … nessuna risposta dopo 5 minuti», e il registro lanusb-uninstall-USBip0981.log non esiste.
- Causa probabile: si usava la QuietUninstallString di Inno Setup (/SILENT), senza /SUPPRESSMSGBOXES /NORESTART /LOG → il disinstallatore resta su una finestra di messaggio. Ora per unins*.exe sempre UninstallString con i nostri parametri. Verifica: workflow offline su Windows dopo il push.
- Verificato (offline eec229d, x64 e arm64 verdi): il registro di usbip-win2 ora c'è, «Uninstallation process succeeded» in ~1 s, niente più «✗» né attesa di 5 minuti al ripristino.
