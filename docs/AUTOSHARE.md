# AutoShare: uso contemporaneo da più postazioni, tipo per tipo

Ogni dispositivo ha due modalità, scelte sul PC a cui è collegato:

* **USB fisico**: il dispositivo passa intero a una postazione alla volta
  (USB/IP), con passaggio automatico basato su richieste, lavoro in corso e
  uso reale. Funziona con qualunque dispositivo e programma.
* **AutoShare**: il PC a cui è collegato (il "principale") tiene il
  dispositivo e lo offre a tutte le postazioni **insieme**, con un servizio
  studiato per quel tipo di dispositivo. Quando serve, una postazione può
  prenderlo in prestito in USB fisico: l'AutoShare si mette in pausa a
  lavoro finito e riparte al rilascio.

## Principi comuni

1. **Il principale fa il lavoro sul dispositivo, le postazioni chiedono.**
   Ogni richiesta (scansione, stampa, comando) porta le impostazioni scelte
   da chi la manda.
2. **Una coda equa per dispositivo**, visibile da tutti: chi, cosa, con quali
   impostazioni, stato, tempo stimato. A turno tra postazioni (chi manda 50
   lavori non blocca chi ne manda 1), priorità per postazione, annullamento
   dei propri lavori.
3. **Flussi in tempo reale** (video, input) distribuiti a tutti gli iscritti;
   i **comandi** che cambiano lo stato del dispositivo (zoom della webcam,
   impostazioni della fotocamera) li dà una postazione alla volta, con lo
   stesso passaggio automatico del USB fisico.
4. **Risultato mostrato sulla postazione** che ha chiesto (anteprima nella
   app LanUSB) e salvato dove indicato.
5. **Funziona con i programmi esistenti** dove possibile: stampante di
   sistema, webcam virtuale, scanner di rete standard.

---

## Scanner (Epson Perfection V700 e altri)

**Come funziona**

1. Nella app LanUSB la postazione apre lo scanner: le opzioni arrivano dal
   principale (piano o pellicole/diapositive con l'unità per trasparenti,
   risoluzioni, colore/grigi/bianco e nero, 8 o 16 bit, area, formato file).
2. **Anteprima** veloce a bassa risoluzione, che passa davanti alle
   scansioni lunghe: si sceglie l'area sull'anteprima.
3. **Scansiona**: la richiesta va in coda con le impostazioni scelte.
4. Il principale esegue in ordine:
   * Windows: **WIA** (driver Epson già installato sul principale);
   * Debian 13 e macOS: **SANE** (`epson2`/`epsonscan2`), su Mac in
     alternativa Image Capture.
5. Il file (TIFF 16 bit, PNG, JPEG, PDF) torna alla postazione: compare
   nella galleria della app e viene salvato nella cartella scelta, pronto
   da aprire nel programma di fotoritocco.

**Il punto delicato: l'originale va messo sul vetro.** Lo scanner fa una
cosa per volta e qualcuno deve posizionare foto o pellicole. Ogni lavoro
può quindi richiedere la conferma **"originale posizionato"**: la coda si
ferma su quel lavoro finché chi l'ha chiesto (o l'operatore accanto allo
scanner) non conferma. Lavori in serie (striscia di pellicola, più
fotogrammi) = un solo lavoro con più file.

**In più**: il principale pubblica lo scanner anche come **scanner di rete
standard (eSCL)**, così anche Scanner di Windows, Acquisizione Immagine del
Mac e Simple Scan su Debian possono usarlo senza la app.

---

## Stampanti (DNP DS620, Epson SureLab SL-D800 e altre)

Tre modi di mandare lavori, **una sola coda** sul principale:

| Ingresso | Per chi | Impostazioni |
|---|---|---|
| **Stampante di sistema** sulla postazione, con il driver del produttore | Windows: qualsiasi programma, compreso il software originale DNP ed Epson SureLab Order Controller | Quelle del driver scelte dalla postazione (formato, lucido/opaco, taglio 2×6, copie, profilo colore) viaggiano con il lavoro e il principale stampa esattamente con quelle |
| **IPP / AirPrint** | Mac, Debian, PC senza driver | Formato, copie, qualità + **preset LanUSB** del produttore (es. "DS620 15×20 opaco") che il principale traduce nelle impostazioni del driver |
| **Cartelle calde** (hot folder) | Flussi photo lab, software che esporta in cartella | Una cartella di rete per preset: le foto lasciate lì si stampano in ordine |

**La coda** (nella app, su ogni postazione):
* lavori di tutti con miniatura, postazione, impostazioni, copie, stato e
  tempo stimato;
* ordine a turni tra postazioni, priorità, annullamento dei propri lavori;
  l'operatore del principale può sospendere, riprendere e riordinare;
* **materiali**: nastro e carta rimanenti (dove il driver li espone),
  avviso prima di accettare un lavoro più grande di quanto resta, pausa
  automatica e notifica a fine carta.

**Sul principale**: Windows usa lo spooler (LanUSB lo osserva, lo riordina,
lo mette in pausa per i prestiti) e stampa i lavori IPP e cartelle calde
tramite il driver con le impostazioni del preset. Debian 13 e macOS usano
CUPS. Da verificare in Fase 0: driver DNP ed Epson per Debian e per macOS.

---

## Webcam (Futudent e altre)

* **Video a tutte le postazioni insieme**: il principale cattura una sola
  volta; la distribuzione la decide la valutazione automatica del carico
  (inoltro diretto del flusso compresso, ripetitore sulla postazione più
  potente, ricodifica dove c'è hardware libero; vedi `PIANO.md` Fase 6).
  Bassa latenza in LAN (obiettivo < 100 ms).
* **Webcam virtuale su ogni postazione**: i programmi (Futudent Recording
  Software, gestionale odontoiatrico, Zoom, OBS) la vedono come una webcam
  normale:
  * Windows 11: `MFCreateVirtualCamera` (senza driver kernel);
  * Windows 10: webcam virtuale DirectShow (vista dai programmi DirectShow,
    non da quelli solo Media Foundation);
  * macOS: Camera Extension;
  * Debian: `v4l2loopback`.
* **Comandi** (zoom, messa a fuoco, esposizione, bilanciamento, luce delle
  telecamere intraorali): li dà una postazione alla volta ("regia"), con
  passaggio automatico; gli altri vedono il risultato.
* **Scatto**: ogni postazione può chiedere un fotogramma alla massima
  risoluzione. Il **pulsante di scatto** sulla telecamera (tipico delle
  intraorali) viene inoltrato a tutte le postazioni collegate, o solo a
  quella in regia (impostabile).

---

## Mouse e tastiere: trasmissione dell'input

Il mouse e la tastiera collegati al principale comandano **tutte le
postazioni collegate insieme**: muovendo il mouse il puntatore si muove su
tutte, e i tasti premuti arrivano a tutte.

* **Cattura** sul principale: Windows Raw Input, Debian evdev (uso
  esclusivo), macOS IOHID.
* **Riproduzione** sulle postazioni: Windows `SendInput`, Debian `uinput`
  (X11 e Wayland), macOS eventi di sistema (permesso Accessibilità).
* **Mouse**:
  * *relativo* (predefinito): stesso spostamento su ogni schermo, qualunque
    sia la risoluzione;
  * *proporzionale*: il puntatore resta nella stessa posizione in
    proporzione su tutti gli schermi (utile con applicazioni uguali
    aperte a tutto schermo).
* **Tastiera**: si trasmettono i codici fisici dei tasti (indipendenti dal
  layout); lo stato dei tasti modificatori resta allineato; alla
  disconnessione si rilasciano tutti i tasti premuti (mai tasti
  "incastrati").
* **Destinazione**: tutte le postazioni, un gruppo, o solo quella scelta;
  si cambia con una combinazione sul dispositivo stesso.
* **Sicurezza** (è come avere le mani su tutti i PC):
  * solo postazioni abbinate, e solo se su ognuna è stato acconsentito;
  * indicatore sempre visibile su ogni postazione;
  * tasto di emergenza locale per fermare la ricezione;
  * registro delle sessioni.

  Windows non permette l'input remoto sulla schermata di accesso e sulle
  richieste UAC: è corretto così.
* Vale anche per pedali, telecomandi e lettori di codici a barre (che sono
  tastiere USB).
* Bassa latenza (obiettivo < 10 ms in LAN), trasporto UDP.

---

## Fotocamere (PTP: tethering)

* Il principale tiene la sessione con la fotocamera: libgphoto2 su Debian e
  macOS, WPD/PTP su Windows.
* **Live view** a tutte le postazioni come per le webcam.
* **Comandi** (scatta, ISO, tempi, diaframma) da una postazione alla volta,
  con passaggio automatico; lo scatto si può chiedere da tutte (va in coda).
* **Foto scaricate una volta** sul principale e mandate a tutte le
  postazioni iscritte (o solo a chi ha scattato), più cartella condivisa.

## Chiavette e lettori di schede

* Il principale monta il dispositivo e lo condivide come **cartella di rete**
  (sola lettura di default, lettura e scrittura su richiesta), con
  espulsione sicura coordinata.
* Sulla postazione i file si aprono nella finestra «Apri file» oppure con
  **«Collega come unità»**: il disco compare tra le unità del PC come
  un'unità di rete mappata (lettera di unità su Windows, volume nel Finder
  su macOS, posizione di rete GVfs su Linux) e i programmi aprono e salvano
  direttamente lì. Da riga di comando: `lanusb drive NOME [--letter Z]`.
  * Come funziona: il principale offre il disco in WebDAV
    (`/api/v1/devices/K/dav/V`) solo alle postazioni abbinate e ammesse;
    LanUSB della postazione apre un inoltro su `127.0.0.1` che aggiunge
    l'accesso, e il sistema collega quell'indirizzo. Si scollega quando si
    preme «Scollega unità» o si chiude LanUSB.
  * Windows: usa il servizio WebClient (incluso in Windows 10/11). La
    Diagnostica controlla che sia acceso e alza il limite di 50 MB per file
    (fino a 4 GB, il massimo di Windows); la disinstallazione rimette i
    valori di prima.
* Per i lettori di schede del laboratorio: importazione automatica in una
  cartella condivisa.

## Audio

* **Microfoni**: trasmessi alle postazioni come microfono virtuale (fase
  successiva).
* **Cuffie e altoparlanti**: solo USB fisico.

## Altri dispositivi

Solo USB fisico con passaggio automatico. Nelle impostazioni AutoShare è
disattivato, con la spiegazione del perché.

---

## Piattaforme

| Funzione | Server Windows | Server Debian 13 | Server macOS | Client Windows | Client Debian 13 | Client macOS |
|---|---|---|---|---|---|---|
| USB fisico | ✅ usbipd-win | ✅ kernel | ⚠️ sperimentale¹ | ✅ usbip-win2 | ✅ kernel (`vhci-hcd`) | ❌² |
| Scanner AutoShare | ✅ WIA | ✅ SANE | ✅ SANE / Image Capture | ✅ app + eSCL | ✅ app + eSCL | ✅ app + eSCL |
| Stampa AutoShare | ✅ spooler | ✅ CUPS | ✅ CUPS³ | ✅ stampante / IPP | ✅ IPP | ✅ AirPrint |
| Webcam AutoShare | ✅ Media Foundation | ✅ V4L2 | ✅ AVFoundation | ✅ webcam virtuale | ✅ v4l2loopback | ✅ Camera Extension⁴ |
| Trasmissione input | ✅ Raw Input | ✅ evdev | ✅ IOHID⁵ | ✅ SendInput | ✅ uinput | ✅ eventi di sistema⁵ |
| Fotocamere | ✅ WPD | ✅ libgphoto2 | ✅ libgphoto2 | ✅ app | ✅ app | ✅ app |
| App LanUSB (Tauri) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

1. Solo dispositivi che macOS non riserva a sé (molti scanner e stampanti
   con interfaccia proprietaria); niente webcam, tastiere, mouse,
   chiavette.
2. Apple non permette a terzi di creare un controller USB virtuale.
3. Driver DNP/Epson per macOS da verificare.
4. Richiede firma Apple (Apple Developer Program).
5. Richiede i permessi macOS "Monitoraggio input" / "Accessibilità".

### Client Debian e server Mac: quanto complicano?

* **Client Debian 13: poco.** Il USB fisico usa lo stesso comando `usbip`
  già supportato dal codice; l'AutoShare usa le stesse tecnologie del
  server Debian; l'app Tauri gira su Linux; serve un pacchetto `.deb` in
  più e una riga in più nei test.
* **Server macOS: AutoShare sì, USB fisico solo in parte.** Stampa (CUPS),
  scanner (SANE/Image Capture), webcam (AVFoundation) e input (IOHID) sono
  servizi nativi del Mac: è un lavoro paragonabile a Debian. Il USB fisico
  invece non ha un equivalente di usbipd: si può fare solo in modo
  sperimentale per i dispositivi che macOS non usa già, quindi lo si
  propone come "non supportato" all'inizio.
* Costo complessivo stimato: circa +15–20 % sul progetto, soprattutto
  per prove e pacchetti, non per l'architettura, che resta la stessa.
