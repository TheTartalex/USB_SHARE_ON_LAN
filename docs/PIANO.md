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
| Interfaccia grafica | **Tauri 2** (Rust + UI web) | Nativo su Windows 11 (WebView2) e macOS (WebKit), icona nella tray/barra menu, aggiornamento automatico integrato, ~10 MB |
| Installer Windows | Installer unico con scelta **Server / Client / Server + Client** | Richiesta esplicita; installa anche i prerequisiti in automatico |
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
- Discovery automatica dei server in LAN (mDNS `_lanusb._tcp`).
- Autenticazione: abbinamento client↔server con codice a 6 cifre,
  poi token + TLS.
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

**Cancello F2** ✅ ogni guasto simulato (servizio fermo, firewall chiuso,
driver mancante, server spento, cavo staccato) viene rilevato da `doctor`
con messaggio chiaro e suggerimento di soluzione (test T-30…T-36).

### Fase 3 — Interfaccia grafica (Windows 11 e macOS)

Stile: Fluent di Windows 11 (angoli arrotondati, materiale Mica, tema
chiaro/scuro automatico), su Mac stile nativo con barra menu. Italiano e
inglese.

1. **Prima i mockup** (pagina interattiva da approvare) — poi il codice.
2. Schermate:
   - **Dispositivi** (home): schede grandi con icona per tipo (stampante,
     webcam, scanner, fotocamera), stato a colori (Libero / In uso da *PC-X* /
     In coda / Offline), pulsante unico **Usa** / **Rilascia**,
     "Chiedi il passaggio".
   - **Coda e attività**: chi usa cosa, chi aspetta, cronologia.
   - **Server** (solo installazione server): dispositivi da condividere
     (interruttore), policy per dispositivo (tempo massimo, grazia, postazioni
     ammesse), postazioni abbinate.
   - **Diagnostica**: semaforo verde/giallo/rosso per ogni controllo,
     "Ripara" dove possibile (es. ricrea regola firewall), esporta pacchetto.
   - **Impostazioni**: avvio automatico, notifiche, aggiornamenti, lingua.
3. Icona nella tray (Win) / barra menu (Mac): stato a colpo d'occhio,
   menu rapido "Usa stampante DNP", notifiche "PC-Banco2 chiede la SL-D800".
- 🧪 Test di usabilità: una persona non tecnica deve usare e rilasciare un
  dispositivo senza istruzioni.
- 🧪 Test a 100/125/150/200 % di scala, tema chiaro/scuro, accessibilità
  (contrasto, tastiera).

**Cancello F3** ✅ mockup approvati; tutte le funzioni di F1–F2 raggiungibili
dalla GUI; test di usabilità superato.

### Fase 4 — Installer e icona

**Icona**: concept moderno (connettore USB stilizzato + onde di rete) in SVG
vettoriale → esportata in `.ico` multi-risoluzione (16…256 px) per Windows e
`.icns` per macOS, varianti per tray chiara/scura. Si propongono 3 concept,
si sceglie, si rifinisce.

**Installer Windows** (un solo file `LanUSB-Setup.exe`, firmato):
- Procedura guidata in stile Windows 11 con scelta:
  - **Client** — postazione che usa i dispositivi;
  - **Server** — PC a cui sono collegati i dispositivi;
  - **Server + Client** — il PC server può anche usare i dispositivi.
- Installa da solo i prerequisiti giusti (usbipd-win per il server,
  usbip-win2 per il client), crea servizio, regola firewall LAN, avvio
  automatico, collegamenti.
- Al termine apre l'app con l'abbinamento guidato (trova il server in LAN,
  codice a 6 cifre).
- Supporta aggiornamento in-place, modifica (es. aggiungere il server
  dopo), disinstallazione pulita, installazione silenziosa per più PC
  (`/mode=client /server=192.168.1.10`).
- **Firma del codice** (Authenticode) per evitare gli avvisi SmartScreen:
  servizio di firma cloud Microsoft o certificato OV/EV.

**Installer macOS**: `.dmg` con app nativa Apple Silicon, firmata e
notarizzata (richiede Apple Developer Program).

- 🧪 Matrice installazione su VM pulite: Win11 24H2/25H2, con/senza Secure
  Boot, utente standard + UAC; installa → aggiorna → modifica → disinstalla
  (T-40…T-46). Nessun residuo dopo la disinstallazione.

**Cancello F4** ✅ installazione da zero a "dispositivo in uso" in meno di
5 minuti su un PC nuovo, senza aprire la riga di comando.

### Fase 5 — Stampanti DNP / SL-D800 da più postazioni contemporaneamente

- Driver del produttore **solo sul server**; LanUSB pubblica la stampante in
  rete come **stampante IPP** (compatibile AirPrint): Windows e Mac stampano
  in contemporanea, il server mette in coda.
- Integrazione con la modalità lease: quando una postazione prende la
  stampante in USB diretta (manutenzione, firmware, utility Epson/DNP), la coda
  di stampa va in pausa e riparte al rilascio.
- Stato stampante (carta/nastro rimanente, errori) mostrato nella GUI, dove
  i driver lo espongono.
- 🧪 T-50…T-54: 3 postazioni inviano 20 stampe ciascuna insieme; nessuna
  persa, ordine rispettato, nessun conflitto con un lease aperto.

### Fase 6 — Webcam su più postazioni insieme

- Server: cattura (Media Foundation), codifica H.264 hardware, trasmissione
  in LAN a bassa latenza.
- Windows client: **webcam virtuale** con `MFCreateVirtualCamera`
  (API ufficiale Windows 11, senza driver kernel).
- macOS client: **Camera Extension** (CoreMediaIO, API ufficiale Apple).
- 🧪 T-60…T-63: 3 client in videochiamata con la stessa webcam, latenza
  < 150 ms, 1080p30 stabile per 1 ora.

### Fase 7 — Scanner e fotocamere

- Scanner: il server lo espone come **scanner di rete eSCL** (supportato
  nativamente da Windows 11 e macOS: nessuna installazione sui client).
- Fotocamere: lease per il tethering (una postazione alla volta, passaggio
  automatico) + modalità "ingest" (scatti scaricati in cartella condivisa).
- 🧪 T-70…T-74.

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

- Una settimana d'uso reale in laboratorio con le vere postazioni.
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
| T-50…T-54 | Stampa contemporanea da 3 postazioni (Win + Mac) | Nessuna stampa persa |
| T-60…T-63 | Webcam su 3 client insieme | Latenza < 150 ms, stabile 1 h |
| T-70…T-74 | Scanner eSCL e fotocamere | Funzionano da Win e Mac |
| T-80…T-84 | Mac M3/M4: app, stampa, scanner, webcam, diagnostica | Tutto ok |

---

## 4. Cosa serve (costi esterni)

| Voce | Perché | Costo indicativo |
|---|---|---|
| Firma codice Windows | Niente avvisi SmartScreen sull'installer | Servizio di firma cloud Microsoft (pochi €/mese) oppure certificato OV/EV (centinaia di €/anno) |
| Apple Developer Program | Firmare/notarizzare l'app Mac e la Camera Extension | 99 $/anno |
| Repository GitHub | Conservare il codice e far girare i test automatici (CI) | Gratuito |
| Hardware di test | PC Win11 server + 1–2 client, un Mac M3/M4, i dispositivi reali | Già disponibile (da confermare) |
