# LanUSB — Piano di avanzamento

Ogni fase si chiude con un **cancello di verifica**: si passa alla fase
successiva solo quando tutte le voci sono spuntate. Le sigle dei test
(`T-…`) rimandano alla matrice al §3.

Legenda: 🔍 controllo online · ✅ verifica · 🧪 prova/test · 🩺 diagnostica

---

## 1. Decisioni di base

| Tema | Scelta | Perché |
|---|---|---|
| Trasporto USB | USB/IP standard: **usbipd-win** (server) + **usbip-win2** (client) | Driver già firmati Microsoft, mantenuti; niente driver nostro da certificare WHCP |
| Linguaggio | **Rust** per tutto: core, servizio, CLI, app grafica | Un solo stack, eseguibili piccoli, sicuro sulla memoria, ottimo su Windows (windows-rs) e macOS |
| Interfaccia grafica | ~~Tauri 2~~ → **pagina web locale in finestra app** (Edge/Chromium; vedi Fase 3) | Nativo su Windows 11 (WebView2) e macOS (WebKit), icona nella tray/barra menu, aggiornamento automatico integrato, ~10 MB |
| Installer Windows | Installer unico con scelta **Server / Client / Server + Client** | Richiesta esplicita; installa anche i prerequisiti in automatico |
| PC del laboratorio | **Windows 10 Pro e Windows 11 Pro** (server e client) | Confermato. Windows 10 non riceve più aggiornamenti di sicurezza senza ESU: per il server consigliato Windows 11 Pro o ESU. Su Windows 10 la webcam virtuale usa la via DirectShow (vedi Fase 6). Niente Windows Server né macchine virtuali (spazio e prestazioni): su Windows l'App remota è in Specchio oppure Nascosta su uno **schermo virtuale** (driver Indirect Display già firmato, MIT) |
| Server Linux | **Debian 13** come alternativa a Windows per il PC server: USB/IP del kernel (`apt install usbip`), servizio systemd, CUPS per le code di stampa |
| Schermi | Interfaccia fluida da sotto il Full HD (1366×768) fino al 4K, da 15" a 32", ultrawide 21:9 e 32:9: niente testi tagliati o grafica deformata |
| Prova sul campo | **1–2 giorni in laboratorio con l'applicazione completa** (scelta del cliente), al posto delle prove separate con strumenti esistenti: la Fase 0 diventa la lista di controllo di quella prova | Si prova tutto insieme sui PC veri |
| Licenze | Componenti di terzi scelti con licenze compatibili con un prodotto chiuso; vedi [LICENZE.md](LICENZE.md) | Nessun permesso da chiedere per la prima versione |
| macOS (M3/M4) | **Client** con condivisione per classe (stampa, scanner, webcam) | macOS non permette a terzi di creare un controller USB virtuale (serve un'autorizzazione Apple riservata), quindi niente redirezione USB grezza su Mac |

---

## 2. Fasi

### Fase 0 — Prova sul campo con strumenti esistenti (prima di scrivere codice)

Scopo: sapere **subito** quali dispositivi funzionano via USB/IP e quali
richiedono la condivisione per classe.

- 🔍 Ultime versioni di usbipd-win e usbip-win2, note di rilascio, issue aperte
  su stampanti, webcam e fotocamere.
- 🔍 Stato firma dei driver usbip-win2 con la nuova policy kernel di
  Windows 11 (aprile 2026): attestazione vs WHCP; verificare se rientrano.
- 🔍 Driver DNP (modello esatto: DS620/DS820/RX1?) ed Epson SL-D800 per
  Windows 11 25H2 e per macOS su Apple Silicon.
- 🩺 Sul server e su un client: `Get-AuthenticodeSignature` sui driver,
  Visualizzatore eventi → `Microsoft-Windows-CodeIntegrity/Operational`
  (eventi di audit della nuova policy), `usbipd state`, `usbip port`.
- 🧪 Collegamento manuale di ogni dispositivo da un client: test T-01…T-08.
- 🧪 Schermo virtuale sul server (Windows 10 Pro e 11 Pro): installazione
  del driver firmato senza avvisi, posizione in diagonale (il mouse non ci
  finisce), Epson Scan, Order Controller, Hot Folder DNP e Futudent
  comandati con i messaggi alle finestre: T-98, T-99.
- 🧪 Icone delle App remote sui client: T-100.
- 🧪 Misure: tempo collega→pronto, tempo di stampa di 10 foto 15×20
  (locale vs rete), fps webcam 1080p, tempo scansione A4 600 dpi.

**Cancello F0** ✅ tabella compilata per ogni dispositivo: "OK via USB/IP",
"OK con limiti", "serve condivisione per classe". Versioni dei componenti
fissate.

### Fase 1 — Nucleo `lanusb-core` + servizio + CLI

- Coordinatore: lease con scadenza, heartbeat, coda FIFO, richiesta di
  passaggio con periodo di grazia, rilascio forzato, policy per dispositivo,
  distacco forzato di client non autorizzati.
- Backend: usbipd-win (server Windows), usbip-win2 (client Windows),
  usbip Linux (server alternativo).
- API HTTP/JSON locale + eventi in tempo reale (WebSocket) per la GUI.
- ✅ Ricerca automatica dei server in rete (broadcast UDP 7341 con
  risposte firmate: più semplice di mDNS e senza servizi in più su
  Windows), identificativo fisso per PC, riconnessione all'ultimo
  server anche dopo un cambio di IP. Vedi [RETE.md](RETE.md).
- ✅ Abbinamento client↔server con codice a 6 cifre e
  approvazione/rifiuto sul server; presentazione reciproca firmata e
  accesso temporaneo. Da valutare: cifratura (TLS) del traffico.
- 🧪 Test unitari sulla logica dei lease (tempo simulato).
- 🧪 Test di integrazione automatici in CI su Linux con **dispositivi USB
  virtuali** (`dummy_hcd` + gadget): attach/detach reali senza hardware.
- 🧪 Test di robustezza: client spento di colpo, cavo di rete staccato,
  server riavviato, dispositivo scollegato fisicamente durante l'uso.

**Cancello F1** ✅ tutti i test verdi in CI; T-01…T-08 ripetuti passando da
`lanusb` invece che a mano; nessun dispositivo resta "bloccato" dopo T-20…T-24.

### Fase 2 — Diagnostica e controlli

- 🩺 `lanusb doctor` (e pulsante **"Diagnostica"** nella GUI) che verifica e
  spiega in italiano cosa non va:
  - servizio attivo, versione, porte 7340/3240 in ascolto;
  - driver usbipd-win / usbip-win2 installati, firmati e caricati;
  - regola firewall presente e limitata alla LAN;
  - raggiungibilità server: ping, latenza, porta aperta, test banda;
  - per ogni dispositivo: presente, condiviso, titolare, ultimo errore;
  - orologio sincronizzato (i lease dipendono dal tempo).
- 🔍 Controllo aggiornamenti online (nostro programma + componenti
  usbipd-win/usbip-win2), con canale stabile/beta, mai installazione senza
  conferma.
- 🩺 Log strutturati con rotazione; **"Esporta pacchetto diagnostico"**
  (zip con log, versioni, `usbipd state`, configurazione, *senza* dati
  personali) da inviare per l'assistenza.
- 🩺 Pagina "Salute" con storico: disconnessioni, errori, tempi di passaggio.

- **Firewall e antivirus** (vedi §4): regole create dall'installer e
  verificate da `doctor`; rilevamento degli antivirus/firewall di terze
  parti installati con guida passo-passo per l'eccezione; prova reale di
  raggiungibilità delle porte dal client.

**Cancello F2** ✅ ogni guasto simulato (servizio fermo, firewall chiuso,
driver mancante, server spento, cavo staccato) viene rilevato da `doctor`
con messaggio chiaro e suggerimento di soluzione (test T-30…T-36).

### Fase 3 — Interfaccia grafica (Windows 11 e macOS)

Requisito schermi: layout fluido (griglie che si ridistribuiscono, larghezza
massima del contenuto sugli ultrawide, unità relative), scalabilità DPI di
Windows 100–300 % e Retina su Mac, testato a 1366×768, 1920×1080,
2560×1440, 3440×1440, 3840×2160 e 5120×1440.

Stile: Fluent di Windows 11 (angoli arrotondati, materiale Mica, tema
chiaro/scuro automatico), su Mac stile nativo con barra menu. Otto
lingue (italiano, inglese, tedesco, francese, spagnolo, portoghese, olandese,
polacco).

1. **Prima i mockup** (pagina interattiva da approvare) — poi il codice.
2. Schermate:
   - **Dispositivi** (home): schede grandi con icona per tipo (stampante,
     webcam, scanner, fotocamera), stato a colori (Libero / In uso da *PC-X* /
     In coda / Offline), pulsante unico **Usa** / **Rilascia**,
     "Chiedi il passaggio".
   - **Coda e attività**: chi usa cosa, chi aspetta, cronologia.
   - **Server** (solo installazione server): dispositivi da condividere
     (interruttore), policy per dispositivo (tempo massimo, grazia, client
     ammessi), client abbinati.
   - **Diagnostica**: semaforo verde/giallo/rosso per ogni controllo,
     "Ripara" dove possibile (es. ricrea regola firewall), esporta pacchetto.
   - **Impostazioni**: avvio automatico, notifiche, aggiornamenti, lingua.
3. Icona nella tray (Win) / barra menu (Mac): stato a colpo d'occhio,
   menu rapido "Usa stampante DNP", notifiche "PC-Banco2 chiede la SL-D800".
- 🧪 Test di usabilità: una persona non tecnica deve usare e rilasciare un
  dispositivo senza istruzioni.
- 🧪 Test a 100/125/150/200 % di scala, tema chiaro/scuro, accessibilità
  (contrasto, tastiera).

**Stato (dicembre 2026)**:
- ✅ `lanusb gui` (icona nella tray su Windows, LanUSB.app in Applicazioni
  su macOS; collegamenti nel menu Start/applicazioni e sul desktop solo se
  scelti in Impostazioni → Scorciatoie, dalla 0.3.11): pagina web locale su
  127.0.0.1 aperta in una finestra senza barre (Edge su Windows, già
  presente su 10/11; Chromium/Chrome su Debian e macOS; altrimenti il
  browser predefinito). Scelta al posto di Tauri: nessun runtime in più da
  installare, stesso codice per i tre sistemi, aggiornata insieme al
  programma. La pagina non vede firme né token: parla solo con il server
  locale (chiave a caso, solo 127.0.0.1, controllo dell'host).
- ✅ Schermate: **Dispositivi** (Usa/Rilascia/Urgente in USB fisico,
  Scansiona, Stampa foto, Guarda webcam, Prestito USB, modalità sul
  principale), **Programmi** e finestra dell'**App remota** dal vivo,
  **Attività e code** (conferma "originale posizionato", annulla, scarica),
  **Server** (cerca in rete, abbina con codice, usa, dimentica),
  **Client** e **Aggiornamenti** sul server. Tema chiaro/scuro
  automatico; provata a 800×700, 1366×768 e 2560×1440.
- ✅ Fatto anche: pagina **Diagnostica** (`lanusb doctor`, semaforo per ogni
  controllo con suggerimento), pagina **Impostazioni** (avvio automatico di
  client, server o entrambi; lingua), impostazioni complete dei dispositivi
  dalla GUI (nome, tipo, modalità, coda di stampa, client ammessi e
  priorità, tempi, programmi remoti), **cartelle di scambio** file tra
  client e programma remoto, icona nell'area di notifica su Windows
  (Apri / Diagnostica / Impostazioni). Lingua del sistema tra
  le otto disponibili, altrimenti inglese (la riga di comando e il pacchetto
  Debian: italiano o inglese).
- Da fare: icona nella barra menu del Mac e in Linux, menu rapido e notifiche
  dall'icona, "Ripara" automatico nella Diagnostica, test di usabilità con
  persone del laboratorio.

**Cancello F3** ✅ mockup approvati; tutte le funzioni di F1–F2 raggiungibili
dalla GUI; test di usabilità superato.

### Fase 4 — Installer e icona

**Icona**: concept moderno (connettore USB stilizzato + onde di rete) in SVG
vettoriale → esportata in `.ico` multi-risoluzione (16…256 px) per Windows e
`.icns` per macOS, varianti per tray chiara/scura. Si propongono 3 concept,
si sceglie, si rifinisce.

**Installer e disinstallatori** (dettagli in [INSTALLAZIONE.md](INSTALLAZIONE.md)):
- ✅ Windows: `LanUSB-Setup-<versione>-x64.exe` (NSIS) con scelta
  Client / server / Entrambi (il server si sceglie poi nella finestra),
  installazione silenziosa (`/S /ROLE=client /SERVER=pc-lab`), voce in
  "App installate" con disinstallatore incluso, aggiornamento sul posto.
- ✅ Debian 13: `.deb` con domande debconf; `apt purge` rimuove tutto
  (provato: nessuna traccia).
- ✅ macOS: `.pkg` con "Disinstalla LanUSB.app".
- ✅ **Registro delle modifiche**: ogni modifica al sistema (firewall,
  eccezioni Defender, attività, risparmio energetico, registro, programmi e
  driver) è annotata con lo stato di prima e annullata alla
  disinstallazione; SmartScreen mai toccato.
- ✅ **Risparmio energetico**: durante la condivisione il server non
  va in sospensione; USB e rete non si spengono per risparmio.
- ✅ **Aggiornamenti automatici** da GitHub (`main` → release), server
  automatico o "chiedi", client allineati dal server.
- ✅ Abbinamento guidato nella app (pagina Principali, codice a 6 cifre;
  sul server pagina Client oltre alla finestra Accetta/Rifiuta).
- ✅ **Installazione senza Internet**: l'installer di Windows include
  usbipd-win, usbip-win2, ffmpeg (LGPL), webcam virtuale e schermo
  virtuale; per Debian 13 c'è `lanusb-offline-debian13_*.tar.gz` con tutte
  le dipendenze; il pacchetto macOS non ha dipendenze esterne. La
  disinstallazione toglie le dipendenze installate da LanUSB (solo quelle),
  provato in CI (Debian 13 senza rete; Windows con gli installer inclusi).
- Da fare: firma del codice Windows (Azure Trusted Signing o OV/EV) e Apple.
- 🧪 T-40…T-46 su PC reali (prova sul campo): installa → aggiorna →
  disinstalla, nessun residuo; SmartScreen con installer non firmato.

- 🧪 Matrice installazione su VM pulite: Win11 24H2/25H2, con/senza Secure
  Boot, utente standard + UAC; installa → aggiorna → modifica → disinstalla
  (T-40…T-46). Nessun residuo dopo la disinstallazione.

**Cancello F4** ✅ installazione da zero a "dispositivo in uso" in meno di
5 minuti su un PC nuovo, senza aprire la riga di comando.

### Fase 5 — Stampanti DNP / SL-D800 da più client contemporaneamente

- **SL-D800 + Epson SureLab Order Controller** sul server: Order
  Controller resta il punto di arrivo degli ordini; i client lo usano
  come App remota (Specchio) oppure mandano le foto nelle sue cartelle di
  ingresso, se le offre (da verificare in Fase 0). Order Controller aperto
  tutto il giorno non conta come "in uso": conta la coda di stampa.
- Driver del produttore **solo sul server**; LanUSB pubblica la stampante in
  rete come **stampante IPP** (stampa di rete standard): Windows e Mac stampano
  in contemporanea, il server mette in coda.
- Integrazione con la modalità lease: quando un client prende la
  stampante in USB diretta (manutenzione, firmware, utility Epson/DNP), la coda
  di stampa va in pausa e riparte al rilascio.
- ✅ **Fatto (0.3.9)**: stato della stampante (inchiostri, toner, nastro
  DNP, carta finita, inceppamenti, sportello aperto) letto dalla coda CUPS
  con IPP e mostrato sulla scheda del dispositivo; avviso alle postazioni
  quando compare un problema (`printer_alert`). Su Windows i lavori in coda
  si contano con la chiamata di sistema, senza avviare PowerShell.
- ✅ **Fatto (0.3.10)**: stato e consumabili anche su Windows (stato della
  coda, livelli dal driver con la comunicazione bidirezionale, IPP verso le
  stampanti di rete); coda di stampa trovata da sola per le stampanti USB.
- ✅ **Fatto (0.3.9)**: multifunzione riconosciute dalle interfacce USB
  (stampa + scansione + lettore di schede): la scansione AutoShare è offerta
  anche sulle multifunzione.
- 🧪 T-50…T-54: 3 client inviano 20 stampe ciascuno insieme; nessuna
  persa, ordine rispettato, nessun conflitto con un lease aperto.

### Fase 6 — Webcam su più client insieme (anche 4K, anche con server poco potente)

- **Valutazione automatica del carico** (già nel nucleo: `media::plan_stream`):
  ogni PC misura codificatori hardware (NVENC, Quick Sync, AMF, VAAPI), CPU,
  carico e rete; per ogni flusso si sceglie la strategia più leggera per il
  server:
  1. *inoltro diretto*: la webcam produce già MJPEG/H.264, il server lo
     inoltra senza ricodificare e ogni client decodifica;
  2. *ripetitore su client*: se la rete del server non basta, il server
     manda un solo flusso al client più potente, che lo ricodifica
     (scheda video) e lo ridistribuisce alle altre;
  3. *ricodifica sul server*: solo se ha hardware libero;
  4. *riduzione proposta* (es. 1080p) se nessuna combinazione regge, invece
     di un video a scatti.
  Il piano si ricalcola quando cambia il carico o si aggiunge un client.
- Server: cattura (Media Foundation su Windows, V4L2 su Debian).
- Windows client: **webcam virtuale** con `MFCreateVirtualCamera`
  (API ufficiale Windows 11, senza driver kernel). Su **Windows 10** quella
  API non esiste: si usa una webcam virtuale DirectShow (componente in
  modalità utente, come quella di OBS), vista da Futudent, Zoom, Teams, OBS
  e dai programmi DirectShow; non dai programmi solo Media Foundation (es.
  Fotocamera di Windows). Da verificare in Fase 0 con il Futudent
  Recording Software.
- ✅ **Fatto (Windows 10 e 11)**: «LanUSB Webcam» con il filtro DirectShow
  Unity Capture (MIT) incluso e registrato dall'installer sui client;
  pulsante «Usa come webcam di questo PC» e `lanusb webcam X --to virtual`.
  **Provato in CI** su Windows: ffmpeg legge «LanUSB Webcam» come una
  webcam qualsiasi e riceve le immagini del server. Linux: v4l2loopback
  (Diagnostica → Ripara), provato in CI. Da verificare sul campo con il
  Futudent Recording Software.
- macOS client: **Camera Extension** (CoreMediaIO, API ufficiale Apple):
  da fare, serve la firma Apple. Intanto la webcam si guarda nella finestra.
- ✅ **Fatto (0.3.11)**: modalità di cattura fino a 6K/120 fps; scala di
  gradini con regolatore adattivo per client (minimo 24 fps, collo di
  bottiglia rete / client / server dal riscontro ogni secondo);
  codificatori del chip video provati all'avvio (NVENC, Quick Sync, AMF,
  VAAPI, Media Foundation, V4L2 M2M) con AV1 > H.265 > H.264 > MJPEG;
  gradini condivisi tra i client; webcam virtuale che decodifica col chip
  video; pagina e flusso MJPEG locali per OBS (`--serve`). **Provato**:
  codifica e decodifica con i codificatori software (x264, x265,
  SVT-AV1) e nel browser (Chromium: MJPEG, H.264, AV1). **Da verificare
  sul campo**: codificatori del chip video, webcam 4K/6K reali e 120 fps.
- 🧪 T-60…T-63: 3 client in videochiamata con la stessa webcam, latenza
  < 150 ms, 1080p30 stabile per 1 ora.

### Fase 7 — Scanner e fotocamere

- ✅ **Fatto (0.3.9)**: il server espone gli scanner AutoShare come
  **scanner di rete eSCL** con annuncio mDNS (`_uscan._tcp`), opzione del
  server; le scansioni passano dalla stessa coda AutoShare. Provato con
  sane-airscan.
- ✅ **Fatto (0.3.9)**: fotocamere PTP (Nikon, Canon, Sony, Fujifilm...) in
  AutoShare con gphoto2 sul server: elenco e scarico delle foto, scatto,
  anteprima, mirino dal vivo per tutte le postazioni, impostazioni di
  scatto; anche da riga di comando (`lanusb camera`) e via MCP. In USB
  fisico resta il tethering con i programmi del produttore.
- Da fare: modalità "ingest" (scatti scaricati da soli in una cartella
  condivisa).
- Scanner AutoShare: coda WIA/SANE con anteprima e conferma "originale
  posizionato" (dettagli in [AUTOSHARE.md](AUTOSHARE.md)).
- 🧪 T-70…T-74.

### Fase 7a — Chiavette e dischi USB ✅

- USB fisico: prima di passare il disco il server scrive i dati e lo
  smonta; il client fa la rimozione sicura prima di scollegarlo.
- AutoShare: file del disco visibili a tutti i client insieme
  (finestra «Apri file» e `lanusb files`): scarica, carica, cartelle,
  rinomina, elimina, sola lettura, rimozione sicura dal server.
- «Collega come unità» (`lanusb drive`): il disco come unità di rete
  mappata sul client (WebDAV del server + inoltro locale).
- Da provare sul campo: «Collega come unità» su Windows 10/11 e macOS; chiavette FAT32/exFAT/NTFS e dischi esterni su
  server Windows e Debian.

### Fase 7b — App remota (programmi del produttore aperti dai client)

- Epson Scan, Hot Folder DNP, Order Controller, Futudent... girano sul
  server e la loro finestra si apre sul client: Specchio (tutti
  vedono, uno comanda), poi Nascosto (schermo virtuale su Windows, sessioni
  senza schermo su Debian), poi trascinamento. Icone sul desktop e nel menu
  dei client, aggiornate da sole. Cartelle
  del client nelle finestre Apri/Salva e salvataggio sulla
  client. Dettagli e limiti in [APP-REMOTA.md](APP-REMOTA.md).
- ✅ **Specchio dal vivo** (dicembre 2026): la finestra del programma arriva
  al client (JPEG su WebSocket, ~10 immagini/s, solo quando cambia),
  mouse, rotella e tastiera tornano al programma; più client guardano,
  una comanda (passa a chi lo chiede dopo 3 s di inattività o quando chi
  comanda lo lascia). Windows: cattura `PrintWindow` (anche finestre
  coperte, dialoghi compresi) e input con messaggi alle finestre o input
  vero, nell'agente della sessione utente. Debian: `xdotool` + `ffmpeg
  x11grab` (provato con una finestra vera su X11). Le icone delle
  client aprono la finestra in LanUSB (`open-app --on-server` per il
  vecchio comportamento).
- Da fare: modalità Nascosto (schermo virtuale: posizionare la finestra sul
  monitor simulato), cartelle del client in Apri/Salva,
  trascinamento di file, macOS come server, prova su Windows reale.
- Riconoscimento automatico e catalogo programmi
  ([RICONOSCIMENTO.md](RICONOSCIMENTO.md)) propongono le App remote.
- 🧪 T-90…T-100 (in APP-REMOTA.md).

### Fase 7c — Telefoni e tablet, chiavi di licenza ✅ (0.4)

- Pagina web del server per telefoni e tablet, solo in rete locale
  ([TELEFONI.md](TELEFONI.md)): accesso chiesto dal telefono e approvato sul
  server (anche ospite a tempo), HTTPS con autorità di certificazione locale,
  file condivisi a blocchi riprendibili, webcam e microfoni del server dal
  vivo, fotocamera e microfono del telefono come webcam e microfono virtuali
  dei PC.
- Chiavi di licenza hardware (Sentinel e simili): riconoscimento, solo USB
  fisico, prestito con tolleranza di 5 minuti
  ([AUTOSHARE.md](AUTOSHARE.md)).
- Provato: abbinamento, file (ripresa dopo interruzione), visione, invio di
  fotocamera e microfono con un telefono simulato nel browser; certificato
  verificato con openssl.
- Da provare sul campo: installazione del certificato su telefoni veri,
  chiavi Sentinel vere con i loro programmi di licenza.

### Fase 8 — macOS (M3/M4) completo

| Funzione | Su Mac |
|---|---|
| App LanUSB, stato dispositivi, coda, diagnostica | ✅ |
| Stampa su DNP / SL-D800 | ✅ via stampante IPP pubblicata dal server |
| Scanner | ✅ via eSCL (Acquisizione Immagine / Anteprima) |
| Webcam condivisa | ✅ via Camera Extension |
| Redirezione USB grezza (dispositivo "come fosse collegato al Mac") | ❌ non realizzabile in modo supportato: Apple non concede a terzi la creazione di controller USB virtuali; le soluzioni esistenti usano estensioni kernel legacy che richiedono di ridurre la sicurezza del Mac |
| Mac come server | Da valutare in seguito (accesso diretto ai dispositivi limitato da autorizzazioni Apple) |

- 🧪 Test su Mac M3 e M4 con l'ultima versione di macOS: T-80…T-84.

### Fase 9 — Pilota e rilascio 1.0

- Una settimana d'uso reale in laboratorio con le vere client.
- 🩺 Raccolta log e pacchetti diagnostici, correzione problemi.
- Rilascio 1.0 + guida rapida in PDF (installazione, uso, risoluzione
  problemi).

---

## 3. Matrice di test

| ID | Prova | Esito atteso |
|---|---|---|
| T-01 | DNP: stampa 1 foto da client via USB/IP | Stampa identica a quella locale |
| T-02 | DNP: 10 stampe consecutive | Nessun errore, tempo ≤ +10 % del locale |
| T-03 | SL-D800: stampa + utility di manutenzione via USB/IP | Funzionano entrambe |
| T-04 | Webcam 1080p via USB/IP | Immagine stabile 10 min |
| T-05 | Scanner A4 600 dpi via USB/IP | Scansione completa, nessun timeout |
| T-06 | Fotocamera: tethering/scarico foto | Scatto e scarico ok |
| T-07 | Scollega/ricollega fisicamente un dispositivo durante l'uso | Ritorna disponibile da solo |
| T-08 | Riavvio server con dispositivo in uso | Client informato, riaggancio automatico |
| T-20 | Client spento di colpo con lease aperto | Dispositivo libero entro la scadenza del lease |
| T-21 | Cavo di rete staccato al client | Come T-20; riconnessione pulita al ritorno |
| T-22 | Due client chiedono lo stesso dispositivo insieme | Uno lo ottiene, l'altro va in coda |
| T-23 | Richiesta di passaggio con stampa in corso | Il titolare finisce entro la grazia, poi passaggio |
| T-24 | Client non abbinato tenta l'attach diretto su 3240 | Distaccato subito dal coordinatore |
| T-30…T-36 | Guasti simulati (servizio, firewall, driver, rete, server, orologio, porta occupata) | `doctor` li individua con soluzione |
| T-40…T-46 | Installa / aggiorna / modifica / disinstalla nei 3 profili | Nessun errore, nessun residuo |
| T-47 | Installazione e uso con Defender, Kaspersky, ESET, Bitdefender attivi | Nessun rilevamento; guida eccezioni corretta se un firewall blocca |
| T-48 | Server Debian 13: installazione pacchetto, servizio, stampa CUPS, passaggi | Come su Windows |
| T-49 | Interfaccia a 1366×768, 1080p, 1440p, 3440×1440, 4K, 5120×1440, scala 100–300 % | Nessun testo tagliato o sovrapposto |
| T-50…T-54 | Stampa contemporanea da 3 client (Win + Mac) | Nessuna stampa persa |
| T-60…T-63 | Webcam su 3 client insieme | Latenza < 150 ms, stabile 1 h |
| T-64 | Webcam 4K con server poco potente e 5 client | Il piano sposta la ricodifica sul client più potente; CPU server < 30 % |
| T-70…T-74 | Scanner eSCL e fotocamere | Funzionano da Win e Mac |
| T-80…T-84 | Mac M3/M4: app, stampa, scanner, webcam, diagnostica | Tutto ok |

---

## 4. Firewall, antivirus e rilevamenti

**Firewall del sistema operativo**
- *Windows*: l'installer crea regole in ingresso solo per profilo di rete
  Privato/Dominio e solo per la sottorete locale: TCP 7340 (lanusb.exe) e
  TCP 3240 (usbipd, la cui regola la crea già il suo installer). Se la rete
  è impostata come "Pubblica", la diagnostica lo segnala e propone di
  cambiarla. "Ripara" ricrea le regole.
- *Debian 13*: se è attivo `ufw` o `firewalld`, il pacchetto apre 7340/3240
  solo dalla sottorete locale; con `nftables` puro si fornisce la regola.
- *macOS*: il Mac è solo client (connessioni in uscita): app firmata e
  notarizzata, nessuna richiesta del firewall.

**Firewall e antivirus di terze parti** (Kaspersky, ESET, Bitdefender,
Norton, Avast…): ignorano le regole di Windows e non offrono un modo
supportato per aggiungere eccezioni da un altro programma (e un programma che
lo facesse di nascosto verrebbe giustamente trattato come malevolo). Quindi:
- la diagnostica rileva i prodotti installati tramite Centro sicurezza di
  Windows (`root\SecurityCenter2`: AntiVirusProduct, FirewallProduct);
- fa una **prova reale** di connessione client→server su 7340 e 3240:
  se fallisce con un firewall di terze parti attivo, mostra la guida
  specifica per quel prodotto (dove cliccare per consentire LanUSB);
- in azienda: eccezioni distribuite dalla console centrale dell'antivirus.

**Evitare i falsi positivi (rilevamenti come virus)**
- Eseguibili e installer **firmati** (Authenticode; firma cloud Microsoft o
  certificato OV/EV): è il fattore che più conta per antivirus e
  SmartScreen; la reputazione cresce con le installazioni.
- Nessun compattatore/offuscamento, nessun comportamento sospetto (niente
  modifiche ad altri programmi, niente script scaricati ed eseguiti).
- Driver: si usano solo quelli già firmati Microsoft di usbipd-win e
  usbip-win2.
- A ogni rilascio: controllo automatico su VirusTotal nella pipeline e, se
  serve, **invio preventivo** dei file ai produttori come software legittimo
  (Microsoft Defender, Kaspersky, ESET, Bitdefender, Avast/AVG, Norton).
- Prova di installazione su VM con i server antivirus (test T-47).

## 5. Cosa serve (costi esterni)

| Voce | Perché | Costo indicativo |
|---|---|---|
| Firma codice Windows | Niente avvisi SmartScreen sull'installer | Servizio di firma cloud Microsoft (pochi €/mese) oppure certificato OV/EV (centinaia di €/anno) |
| Apple Developer Program | Firmare/notarizzare l'app Mac e la Camera Extension | 99 $/anno |
| Repository GitHub | Codice, prove automatiche, pacchetti e aggiornamenti | Gratuito per i repository pubblici; da privato i minuti di GitHub Actions gratuiti sono limitati (macOS conta 10×) |
| Hardware di test | PC Win11 server + 1–2 client, un Mac M3/M4, i dispositivi reali | Già disponibile (da confermare) |
