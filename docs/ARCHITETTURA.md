# LanUSB — Architettura

Obiettivo: condividere in LAN dispositivi USB (webcam, fotocamere, scanner,
stampanti fotografiche DNP ed Epson SureLab SL-D800) tra più PC Windows 11,
in modo **veloce, affidabile e senza scollegamenti manuali**, superando il
limite di USB Redirector ("un PC alla volta, collega/scollega a mano").

---

## 0. Requisiti confermati (8 dicembre 2026)

* **Due modi di usare ogni dispositivo**. Dalla 0.3.5 il PC a cui è
  collegato decide solo se è condiviso (Condiviso / Non condiviso); il modo
  lo sceglie ogni client, e quando nessuno lo usa in USB fisico il
  dispositivo resta sul server, in AutoShare per tutti:
  * **USB fisico**: il dispositivo passa intero a un client alla volta;
  * **AutoShare**: il server tiene il dispositivo e lo offre a più
    client insieme con un servizio studiato per ogni tipo (coda
    scanner, coda di stampa, video, trasmissione input; vedi
    [AUTOSHARE.md](AUTOSHARE.md)) oppure aprendo sul client il
    programma del produttore che gira sul server
    ([APP-REMOTA.md](APP-REMOTA.md)), con "prestito USB fisico" opzionale
    per manutenzione.
* **Riconoscimento automatico** di come comunica ogni dispositivo (marca,
  modello, descrittori, driver installato, programmi installati) con
  modalità consigliata: [RICONOSCIMENTO.md](RICONOSCIMENTO.md).
* **Passaggio automatico intelligente in entrambe le modalità**, non solo a
  tempo. Segnali considerati: richieste in coda e priorità dei client,
  lavoro in corso (stampa, scansione, video attivo), traffico/uso reale del
  dispositivo, programmi aperti (es. Epson Scan 2), inattività, turni equi,
  client spento o fuori rete.
* **PC esistenti**: ogni PC può essere server, client o entrambi.
* **Dispositivi da supportare subito**: DNP DS620 (software originale DNP),
  Epson SureLab SL-D800 (Epson SureLab Order Controller), Epson Perfection
  V700, webcam varie incluse le telecamere Futudent (Futudent Recording
  Software).
* **Sistemi**: Windows 10 Pro e Windows 11 Pro sul server e sulle
  client (niente Windows Server); Debian 13 e macOS come opzioni.
* **Dispositivi futuri**: riconoscimento generico dalla classe USB
  (stampante, scanner, video, fotocamera PTP, archiviazione, altro) con
  impostazioni predefinite per tipo, modificabili; nessuna lista chiusa di
  modelli.
* **Server anche su Debian 13** (USB/IP del kernel, systemd, CUPS).
* **Video 4K con PC poco potenti**: valutazione automatica di chi codifica
  e distribuisce (server o client più potente), vedi `PIANO.md` Fase 6.
* **Schermi**: interfaccia fluida da sotto il Full HD al 4K, 15"–32",
  ultrawide.
* **Firewall e antivirus**: vedi `PIANO.md` §4.
* **Linguaggio**: Rust per tutto il progetto.
* **Mockup e icone**: da approvare prima di scrivere codice.

## 1. Il vincolo fisico da cui partire

USB è un bus **a un solo host**: un dispositivo ha un solo indirizzo, una sola
configurazione attiva e protocolli con stato (sessione PTP di una fotocamera,
job di stampa in corso, sessione di scansione, stream isocrono di una webcam).
Due PC che parlano *contemporaneamente* allo stesso dispositivo a livello USB
grezzo lo mandano in uno stato incoerente. Nessun prodotto (USB Redirector,
VirtualHere, FlexiHub…) lo fa davvero: al massimo fanno passare il dispositivo
da un PC all'altro più in fretta.

Quindi l'"uso contemporaneo da più client" si ottiene in due modi diversi,
e LanUSB li offre entrambi:

| Modalità | Come funziona | Contemporaneità | Per cosa |
|---|---|---|---|
| **A. Redirezione USB con lease** | Il dispositivo USB "grezzo" viene inoltrato via rete (protocollo USB/IP) a **un** PC alla volta, ma assegnazione, coda, passaggio e rilascio sono automatici | Turni rapidi e automatici (secondi) | Qualsiasi dispositivo; tool di manutenzione stampanti, tethering fotocamere, software che vuole il dispositivo "locale" |
| **B. Condivisione a livello di classe** | Il server tiene il dispositivo e lo espone in rete con un protocollo *multi-client* (coda di stampa, stream video, scanner di rete) | Vera, N client insieme | Stampa da più client, webcam vista da più PC, scanner condiviso |

---

## 2. Componenti

```
                    ┌────────────────────────── SERVER (PC con le periferiche USB) ──────────────────────────┐
 DNP / SL-D800 ──USB─┤ usbipd-win (driver firmato)  ◄── lanusb server (coordinatore: lease, coda, API, UI web) │
 Webcam      ──USB──┤ Spooler Windows (stampanti condivise)          ▲   [Fase 6] cam-bridge (Media Foundation)│
 Scanner     ──USB──┤                                                 │   [Fase 7] eSCL bridge (scanner)       │
                    └─────────────────────────────────────────────────┼───────────────────────────────────────┘
                                         TCP 3240 (USB/IP)   HTTP 7340 (controllo)
                    ┌─────────────────────────────────────────────────┼─────── CLIENT (client) ───────────┐
                    │ usbip-win2 (driver VHCI firmato) ◄── lanusb client (agente: acquisisce/rilascia, heartbeat)│
                    │ [Fase 6] Webcam virtuale MFCreateVirtualCamera (nessun driver kernel)                   │
                    └──────────────────────────────────────────────────────────────────────────────────────────┘
```

### 2.1 Data plane USB (riuso, niente driver nostro)

* **Server Windows: [usbipd-win](https://github.com/dorssel/usbipd-win)** —
  server USB/IP mantenuto attivamente, driver filtro già firmato, nato per WSL
  ma è un server USB/IP standard: qualunque client USB/IP in rete può
  collegarsi (porta TCP 3240).
* **Client Windows: [usbip-win2](https://github.com/vadimgrn/usbip-win2)** —
  client USB/IP con driver VHCI con firma di attestazione Microsoft. Il lato
  server (stub) di quel progetto è stato rimosso: ecco perché il server lo fa
  usbipd-win.
* **Alternativa server: Linux** (Raspberry Pi 5 / mini-PC N100) con
  `usbip-host` del kernel: la soluzione più solida per una "stazione stampa"
  sempre accesa. Il coordinatore `lanusb` gira identico anche lì (Rust
  multipiattaforma, cambia solo il backend che chiama `usbip`).

Usare USB/IP standard significa interoperabilità (Linux, WSL, Windows) e
nessun formato proprietario da mantenere.

### 2.2 Control plane (il nostro codice: `lanusb`)

Scritto in Rust: libreria `lanusb-core` usata da servizio (Windows/macOS/Linux), CLI e app grafica Tauri 2 (vedi `PIANO.md`).

* `lanusb server` — gira sul PC con le periferiche:
  * legge lo stato dei dispositivi (`usbipd state`, JSON);
  * **lease**: assegna un dispositivo a un client con scadenza, rinnovata
    da heartbeat; se il client si spegne o perde la rete, il dispositivo
    torna libero da solo (niente più "bloccato sul PC spento");
  * **coda FIFO**: chi chiede un dispositivo occupato viene messo in coda;
    al rilascio passa automaticamente al primo in coda;
  * **richiesta di passaggio**: il titolare riceve la richiesta e ha un
    periodo di grazia per finire (es. stampa in corso), poi il server forza il
    distacco (`usbipd detach`);
  * **policy per dispositivo**: tempo massimo di possesso, grazia, rilascio
    per inattività, client ammessi;
  * API HTTP/JSON + dashboard web (`http://server:7340`).
* `lanusb client` — gira su ogni client:
  * `lanusb client use <dispositivo>`: chiede il lease, attende il turno,
    esegue `usbip attach`, mantiene l'heartbeat, e al termine/CTRL+C fa
    `usbip detach` e rilascia;
  * in futuro: icona nella tray, attach automatico all'avvio di un programma
    (es. software di stampa o tethering), notifiche "X chiede la stampante".

### 2.3 Condivisione a livello di classe (contemporaneità vera)

* **Stampanti DNP e SL-D800** — la strada affidabile è: driver del produttore
  installato **solo sul server**, stampante condivisa via spooler Windows
  (o IPP). Tutti i client stampano *insieme*; lo spooler serializza i job.
  La modalità A (lease) resta per gli strumenti che vogliono la USB diretta:
  utility di manutenzione SL-D800, firmware/stato DNP, ecc.
  Il coordinatore può **mettere in pausa la coda di stampa** mentre una
  client ha la stampante in lease, e riattivarla al rilascio, così le due
  modalità convivono senza conflitti.
* **Webcam** (Fase 6) — `cam-bridge` sul server cattura con Media Foundation,
  codifica (H.264 hardware / MJPEG) e trasmette in LAN; ogni client registra
  una **webcam virtuale** con `MFCreateVirtualCamera` (Windows 11, API ufficiale,
  **nessun driver kernel**). Risultato: la stessa webcam visibile in Zoom/OBS/
  software photobooth su più PC contemporaneamente.
* **Scanner** (Fase 7) — bridge **eSCL (scansione di rete standard)**: il server pilota lo
  scanner via WIA/TWAIN e lo espone come scanner di rete; Windows 11 supporta
  nativamente gli scanner eSCL, quindi i client non installano nulla.
  Scansioni contemporanee → coda.
* **Fotocamere (PTP)** — la sessione PTP è unica per natura. Due opzioni:
  lease (tethering da un client alla volta, passaggio automatico) oppure
  "ingest" sul server che scarica gli scatti in una cartella condivisa / hot
  folder visibile a tutti.

---

## 3. Scrivere un nostro driver? Non ora.

Da aprile 2026 Windows 11 (24H2+) applica una nuova policy di fiducia del
kernel: i driver nuovi devono passare per la certificazione **WHCP** (firma
tramite Partner Center/HDC, certificato EV, test HLK). Per uso interno esiste
il meccanismo "custom kernel signers" di App Control, oppure la modalità test
signing (che va contro Secure Boot): entrambi scomodi da gestire su più PC.

usbipd-win e usbip-win2 hanno già driver firmati: li riusiamo e concentriamo
il lavoro dove sta il valore (coordinamento, condivisione per classe).
Un driver nostro avrebbe senso solo se un dispositivo specifico non
funzionasse con loro (es. problemi di temporizzazione isocrona); in quel caso
si valuta un fork mirato e la firma WHCP.

---

## 4. Piano a fasi

| Fase | Contenuto | Stato |
|---|---|---|
Il piano dettagliato, con verifiche, test e diagnostica per ogni fase, è in
[`PIANO.md`](PIANO.md).

---

### macOS (M3/M4)

I Mac sono **client per classe**: stampa (IPP), scanner (eSCL), webcam
(Camera Extension CoreMediaIO) e l'app LanUSB. La redirezione USB grezza non
è realizzabile in modo supportato su macOS (nessuna API pubblica per un
controller USB virtuale).

Come **server** (dalla 0.4.3, da provare su un Mac vero) il Mac elenca i
dispositivi con `ioreg` (`backend/macos.rs`) e li offre solo in AutoShare:
`HostBackend::physical()` è falso, quindi «Usa in USB fisico» non compare.

## 5. Sicurezza

USB/IP non ha autenticazione: chiunque in LAN raggiunga la porta 3240 può
collegarsi a un dispositivo *condiviso*. Mitigazioni:
* il coordinatore tiene i dispositivi `bind` ma usbipd-win accetta il
  collegamento solo quando serve; `lanusb` forza il distacco di qualunque
  client non titolare del lease (rilevato da `ClientIPAddress` in `usbipd state`);
* firewall: porta 3240 chiusa alla rete sul server Windows;
* dalla 0.3.5 i client abbinati passano da un **tunnel cifrato** (porta
  7343, Noise NN + firme ed25519 dell'abbinamento) che il server apre
  solo per il titolare del dispositivo: vedi [RETE.md](RETE.md).
