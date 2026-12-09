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
(da riempire man mano)
