# AutoShare: uso contemporaneo da più client, tipo per tipo

Dalla 0.3.5 **il server decide solo se un dispositivo è condiviso**; il
modo di usarlo lo sceglie **ogni client**, volta per volta:

* sul server: **Condiviso** (predefinito) o **Non condiviso**;
* sul client, per un dispositivo condiviso:
  * **USB fisico**: il dispositivo passa intero a quel client (USB/IP),
    con coda, «Urgente» e passaggio automatico basati su richieste,
    lavoro in corso e uso reale. Funziona con qualunque dispositivo e
    programma;
  * **AutoShare**: il server tiene il dispositivo e lo offre a tutti i
    client **insieme**, con un servizio studiato per quel tipo
    (scansione, stampa, webcam, file). Se un client lo sta usando in USB
    fisico, l'AutoShare si mette in pausa a lavoro finito e riparte al
    rilascio.

**Quando nessun client lo usa in USB fisico, il dispositivo resta sul
server**, disponibile in AutoShare a tutti, senza fare nulla: non serve
rilasciarlo né cambiare impostazioni. Sulla scheda del dispositivo il
client vede «Libero, sul server», «In USB fisico su …» o «Non condiviso»
e i pulsanti dei servizi disponibili. Il server può togliere il USB
fisico a un dispositivo («I client possono usarlo in USB fisico» nelle
impostazioni), per esempio a una stampante che deve restare sempre in coda.

Le versioni precedenti avevano la scelta «USB fisico / AutoShare» sul
server: aggiornando, entrambe diventano «Condiviso» e la scelta passa ai
client. Da riga di comando: `lanusb settings NOME --mode shared` oppure
`--mode disabled`; `physical` e `auto-share` restano accettati come
sinonimi di `shared`.

## Principi comuni

1. **Il server fa il lavoro sul dispositivo, i client chiedono.**
   Ogni richiesta (scansione, stampa, comando) porta le impostazioni scelte
   da chi la manda.
2. **Una coda equa per dispositivo**, visibile da tutti: chi, cosa, con quali
   impostazioni, stato, tempo stimato. A turno tra client (chi manda 50
   lavori non blocca chi ne manda 1), priorità per client, annullamento
   dei propri lavori.
3. **Flussi in tempo reale** (video, input) distribuiti a tutti gli iscritti;
   i **comandi** che cambiano lo stato del dispositivo (zoom della webcam,
   impostazioni della fotocamera) li dà un client alla volta, con lo
   stesso passaggio automatico del USB fisico.
4. **Risultato mostrato sul client** che ha chiesto (anteprima nella
   app LanUSB) e salvato dove indicato.
5. **Funziona con i programmi esistenti** dove possibile: stampante di
   sistema, webcam virtuale, scanner di rete standard.

---

## Scanner (Epson Perfection V700 e altri)

![Finestra «Scansione»](img/pc-scansione.png)

**Come funziona**

1. Nella app LanUSB il client apre lo scanner: le opzioni arrivano dal
   server (piano o pellicole/diapositive con l'unità per trasparenti,
   risoluzioni, colore/grigi/bianco e nero, 8 o 16 bit, area, formato file).
2. **Anteprima** veloce a bassa risoluzione, che passa davanti alle
   scansioni lunghe: si sceglie l'area sull'anteprima.
3. **Scansiona**: la richiesta va in coda con le impostazioni scelte.
4. Il server esegue in ordine:
   * Windows: **WIA** (driver Epson già installato sul server);
   * Debian 13 e macOS: **SANE** (`epson2`/`epsonscan2`), su Mac in
     alternativa Image Capture.
5. Il file (TIFF 16 bit, PNG, JPEG, PDF) torna al client: compare
   nella galleria della app e viene salvato nella cartella scelta, pronto
   da aprire nel programma di fotoritocco.

**Il punto delicato: l'originale va messo sul vetro.** Lo scanner fa una
cosa per volta e qualcuno deve posizionare foto o pellicole. Ogni lavoro
può quindi richiedere la conferma **"originale posizionato"**: la coda si
ferma su quel lavoro finché chi l'ha chiesto (o l'operatore accanto allo
scanner) non conferma. Lavori in serie (striscia di pellicola, più
fotogrammi) = un solo lavoro con più file.

**Risoluzioni e formati veri (dalla 0.4.3).** Il server chiede al driver
(WIA o SANE) che cosa sa fare lo scanner: risoluzioni fino a quella ottica,
grandezza del vetro, 16 bit per colore, piano, pellicole, alimentatore. La
finestra «Scansiona…» propone solo quelle, e le stesse vanno in rete con
eSCL: prima si dichiaravano sempre 600 dpi e 8 bit. Se il driver non
risponde restano le risoluzioni solite.

**Più foto sul vetro (dalla 0.4.3).** Con «Più foto sul vetro: salvale
separate e raddrizzate» basta una scansione: il server trova le foto, le
raddrizza e ne fa un file ciascuna (in PDF: un documento, una foto per
pagina). Si scaricano tutte insieme in uno ZIP o una alla volta. Da riga di
comando: `lanusb scan V700 --photos --dpi 600 --format jpg --out cartella`.

* Lasciare almeno mezzo centimetro tra una foto e l'altra: se si toccano
  escono insieme.
* Foto con il **bordo bianco** su coperchio bianco: il bordo si confonde con
  il fondo e può essere tagliato. Appoggiare sopra un foglio scuro.
* Solo dal piano, a colori o in grigi. Se non si trova nessuna foto arriva la
  scansione intera.

**Scanner di rete senza driver (eSCL, dalla 0.3.9).** Nelle impostazioni
del dispositivo si attiva «Anche come scanner di rete senza driver»: il
server annuncia lo scanner nella rete locale (mDNS, `_uscan._tcp`) e lo
espone con il protocollo standard eSCL. Così lo trovano da soli, senza
driver e senza la app LanUSB:

* Windows 10/11: Impostazioni → Bluetooth e dispositivi → Stampanti e
  scanner → **Aggiungi dispositivo**, poi Scanner di Windows, Paint, Word;
* macOS: **Acquisizione Immagine** e Anteprima;
* Debian e altri Linux: Simple Scan / Document Scanner (sane-airscan);
* telefoni e tablet con un'app di scansione di rete (Mopria Scan e simili).

Le scansioni entrano nella **stessa coda** delle postazioni, a nome
«eSCL <indirizzo>»; sul piano non si chiede la conferma (chi usa eSCL ha
appena premuto «Scansiona» davanti allo scanner). Risponde solo alla rete
locale (indirizzi privati, link-local e Tailscale) e solo per gli scanner con
l'opzione attiva; è spenta finché non la si attiva, perché chi scansiona così
non si fa riconoscere come le postazioni abbinate.

**Multifunzione (dalla 0.3.9).** Una stampante con scanner (e spesso fax e
lettore di schede) viene riconosciuta dalle interfacce USB: accanto a quella
di stampa c'è l'interfaccia del produttore che porta la scansione (HP,
Epson, Canon, Brother), oppure IPP sulla USB. La scheda del dispositivo
mostra «Multifunzione: stampa · scansione · lettore di schede» e la
**scansione AutoShare** è offerta anche sulle multifunzione, con la stessa
coda e le stesse impostazioni degli scanner; la stampa resta sulla coda di
stampa del server. Stampa e scansione hanno **code separate**: una
postazione scansiona mentre un'altra stampa, senza aspettare che la stampa
finisca (ognuna resta un lavoro alla volta). Le stampanti fotografiche (DNP,
SureLab) non diventano scanner anche se hanno l'interfaccia del produttore.

---

## Stampanti (DNP DS620, Epson SureLab SL-D800 e altre)

![Finestra «Stampa automatica»](img/pc-stampa-automatica.png)

**Stampante in USB fisico (dalla 0.4.3).** Resta collegata al PC che l'ha
presa finché non la rilascia o la chiede un altro: non si stacca più da sola
dopo 10 minuti, e mentre passa una stampa non viene tolta. Durante il
prestito la coda AutoShare del server è in pausa: se lì aspettano stampe di
altri e la stampante è ferma da 10 minuti, torna al server. Il tempo si
cambia in Impostazioni del dispositivo → «Rilascio se fermo e nessuno
aspetta» (0 = mai). Se il server si riavvia durante il prestito, la coda
riparte da sola.

Tre modi di mandare lavori, **una sola coda** sul server:

| Ingresso | Per chi | Impostazioni |
|---|---|---|
| **Stampante di sistema** sul client, con il driver del produttore | Windows: qualsiasi programma, compreso il software originale DNP ed Epson SureLab Order Controller | Quelle del driver scelte dal client (formato, lucido/opaco, taglio 2×6, copie, profilo colore) viaggiano con il lavoro e il server stampa esattamente con quelle |
| **IPP (stampa di rete standard)** | Mac, Debian, PC senza driver | Formato, copie, qualità + **preset LanUSB** del produttore (es. "DS620 15×20 opaco") che il server traduce nelle impostazioni del driver |
| **Cartelle calde** (hot folder) | Flussi photo lab, software che esporta in cartella | **Fatto (0.4.2)**: una cartella del client per stampante, con copie e preset; le foto lasciate lì si stampano in ordine |

**«Stampa con LanUSB»** (dalla 0.3.5; dalla 0.3.11 si attiva per ogni
client in Impostazioni → Scorciatoie, o `lanusb shortcuts --print-menu true`):
clic destro su una foto (JPEG,
PNG, TIFF, BMP, GIF) in Esplora file di Windows (su Windows 11 anche nel
menu breve, oltre che sotto «Mostra altre opzioni») o in "Apri con" su
Debian. LanUSB copia la foto nella cartella di scambio del client sul
server e apre **la finestra «Stampa immagini» di Windows del server** in
una finestra flottante sul client: stampante, formato, qualità, tipo di
carta, copie, «Adatta immagine al fotogramma» e Opzioni sono quelli veri
del driver sul server. Si comanda con mouse e tastiera come un'App
remota; la finestra si chiude da sola quando la stampa è partita o si
annulla. Serve un server Windows con LanUSB 0.3.5 o successiva. Da riga
di comando: `lanusb gui --print foto.jpg`. L'installer aggiunge la voce
e la disinstallazione la toglie.

I nomi dei file vengono adattati a quello che Windows accetta: le
lettere accentate e gli altri caratteri restano, mentre `: * ? " < > |`,
i caratteri di controllo, il punto o lo spazio finale e i nomi riservati
(CON, NUL, COM1…) vengono corretti prima dell'invio.

**La coda** (nella app, su ogni client):
* lavori di tutti con miniatura, client, impostazioni, copie, stato e
  tempo stimato;
* ordine a turni tra client, priorità, annullamento dei propri lavori;
  l'operatore del server può sospendere, riprendere e riordinare;
* **materiali**: nastro e carta rimanenti (dove il driver li espone;
  **dalla 0.3.9** la scheda della stampante mostra i livelli e gli avvisi
  — carta finita, coperchio aperto — che la coda di stampa del server
  riporta, letti da CUPS al massimo una volta al minuto; **dalla 0.3.10**
  anche su Windows: stato della coda (carta o nastro finiti, inceppamento,
  sportello aperto, spenta), livelli dal driver con la comunicazione
  bidirezionale di Windows (schema `\Printer.Consumables`, per i driver che
  la offrono) e, per le stampanti di rete su porta TCP/IP, livelli chiesti
  in IPP alla stampante; la coda di stampa di una stampante USB si trova da
  sola (stessa porta USB o modello nel nome) e si salva nelle impostazioni;
  `GET /api/v1/devices/K/supplies`; un avviso nuovo — carta finita,
  inceppamento, consumabile finito o quasi, coperchio aperto, stampante
  spenta — diventa un avvenimento `printer_alert` e una notifica per chi ha
  stampato per ultimo con LanUSB),
  avviso prima di accettare un lavoro più grande di quanto resta, pausa
  automatica e notifica a fine carta.

**Sul server**: Windows usa lo spooler (LanUSB lo osserva, lo riordina,
lo mette in pausa per i prestiti) e stampa i lavori IPP e cartelle calde
tramite il driver con le impostazioni del preset. Debian 13 e macOS usano
CUPS. Da verificare in Fase 0: driver DNP ed Epson per Debian e per macOS.

---

## Webcam (Futudent e altre)

![Guarda live](img/pc-live.png)

* **Video a tutti i client insieme**: il server cattura una sola
  volta; la distribuzione la decide la valutazione automatica del carico
  (inoltro diretto del flusso compresso, ripetitore sul client più
  potente, ricodifica dove c'è hardware libero; vedi `PIANO.md` Fase 6).
  Bassa latenza in LAN (obiettivo < 100 ms).
* **Webcam virtuale su ogni client**: i programmi (Futudent Recording
  Software, gestionale odontoiatrico, Zoom, OBS) la vedono come una webcam
  normale:
  * Windows 11: `MFCreateVirtualCamera` (senza driver kernel);
  * Windows 10: webcam virtuale DirectShow (vista dai programmi DirectShow,
    non da quelli solo Media Foundation);
  * macOS: Camera Extension;
  * Debian: `v4l2loopback`.
* **Comandi** (zoom, messa a fuoco, esposizione, bilanciamento, luce delle
  telecamere intraorali): li dà un client alla volta ("regia"), con
  passaggio automatico; gli altri vedono il risultato.
* **Scatto**: ogni client può chiedere un fotogramma alla massima
  risoluzione. Il **pulsante di scatto** sulla telecamera (tipico delle
  intraorali) viene inoltrato a tutti i client collegati, o solo a
  quella in regia (impostabile).

### Video adattivo, fino a 6K e 120 fps (dalla 0.3.11)

* **Modalità di cattura**: il server chiede alla webcam l'elenco delle
  modalità (DirectShow su Windows, V4L2 su Linux) e sceglie la più alta
  che dà almeno 24 fps, fino a **6144×3456** e **120 fps**; a parità
  preferisce l'MJPEG della webcam (nessuna ricodifica). Nelle
  impostazioni della webcam (GUI o `lanusb settings WEBCAM
  --video-mode 3840x2160@60`) si può scegliere «più immagini al secondo»
  o una modalità precisa.
* **Trasmissione adattiva**: per ogni client il server tiene una scala di
  gradini (originale, 2160p, 1440p, 1080p, 720p, 540p, 360p, 240p). Ogni
  secondo il client dice quante immagini mostra davvero e quanto tempo
  impiega a decodificarle; il server misura quante ne riesce a spedire.
  Se le immagini mostrate scendono sotto **24 fps** (o sotto la frequenza
  della webcam, se è più bassa) il server scende di un gradino
  (di due se è sotto la metà); dopo qualche secondo prova a risalire, e se
  il tentativo fallisce aspetta il doppio prima di riprovare. Il collo di
  bottiglia è indicato nella finestra: *limitato dalla rete*, *da questo
  PC* o *dal server*. Più client che guardano allo stesso gradino
  condividono la stessa codifica.
* **Codifiche** (scelte da sole; o fisse nelle impostazioni, `--video-codec`):

  | Codifica | Rete (1080p30) | CPU server | Quando |
  |---|---|---|---|
  | MJPEG originale | 30–80 Mbit/s | nessuna | rete veloce, nessun chip video |
  | H.264 | ~5 Mbit/s | chip video | quasi ovunque |
  | H.265 | ~3 Mbit/s | chip video | GPU dal 2016 circa |
  | AV1 | ~2,5 Mbit/s | chip video | GPU recenti (RTX 40, Arc, RDNA3) |

  All'avvio il server prova davvero i codificatori del chip video presenti
  (NVIDIA NVENC, Intel Quick Sync, AMD AMF, VAAPI su Linux, Media
  Foundation, V4L2 M2M sul Raspberry) e usa il migliore che sia il server
  sia il client sanno gestire nel chip video (AV1, poi H.265, poi H.264).
  Senza chip video si resta in MJPEG: la codifica col processore si usa
  solo se scelta esplicitamente nelle impostazioni. VP9 non conviene:
  pochi chip video lo codificano e AV1 lo supera. Su Windows l'ffmpeg
  incluso è in versione LGPL (niente x264/x265, che sono GPL): bastano i
  codificatori del chip video.
* **Latenza**: si spediscono singoli fotogrammi senza attesa (niente
  fotogrammi B, un fotogramma chiave al secondo); chi rimane indietro salta
  al fotogramma chiave successivo invece di accumulare ritardo.

### Registrare con OBS (dalla 0.3.11)

Due modi, sul client:

1. **Webcam virtuale** («Usa come webcam di questo PC»): in OBS
   *Sorgente → Dispositivo di acquisizione video → LanUSB Webcam* (su
   Linux il dispositivo v4l2loopback). Va bene anche per Zoom, Teams e i
   programmi di acquisizione.
2. **«Per OBS / registrazione»** (pulsante nella scheda della webcam, o
   `lanusb webcam WEBCAM --serve`): il client apre un piccolo servizio
   solo su `127.0.0.1` e mostra due indirizzi:
   * `http://127.0.0.1:PORTA/` per *Sorgente browser* (video adattivo, con
     H.264/H.265/AV1 decodificati da OBS stesso);
   * `http://127.0.0.1:PORTA/video.mjpeg` per *Sorgente multimediale*
     (anche VLC o `ffmpeg -i URL` per registrare senza OBS).

   La porta è fissa per ogni webcam (47800–47999), così la scena di OBS
   resta valida tra un avvio e l'altro. `…/snapshot.jpg` dà l'ultima
   immagine.

---

## Mouse e tastiere: trasmissione dell'input

Il mouse e la tastiera collegati al server comandano **tutte le
client collegati insieme**: muovendo il mouse il puntatore si muove su
tutte, e i tasti premuti arrivano a tutte.

* **Cattura** sul server: Windows Raw Input, Debian evdev (uso
  esclusivo), macOS IOHID.
* **Riproduzione** sui client: Windows `SendInput`, Debian `uinput`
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
* **Destinazione**: tutti i client, un gruppo, o solo quella scelta;
  si cambia con una combinazione sul dispositivo stesso.
* **Sicurezza** (è come avere le mani su tutti i PC):
  * solo client abbinati, e solo se su ognuno è stato acconsentito;
  * indicatore sempre visibile su ogni client;
  * tasto di emergenza locale per fermare la ricezione;
  * registro delle sessioni.

  Windows non permette l'input remoto sulla schermata di accesso e sulle
  richieste UAC: è corretto così.
* Vale anche per pedali, telecomandi e lettori di codici a barre (che sono
  tastiere USB).
* Bassa latenza (obiettivo < 10 ms in LAN), trasporto UDP.

---

## Fotocamere (PTP: Nikon, Canon, Sony, Fujifilm e altre)

**Dalla 0.3.9**, con la fotocamera condivisa sul server, la scheda
«Foto e scatto…» del client permette di:

* vedere le foto e i video sulla scheda (i più recenti prima) e
  **scaricarli**: il file passa dalla fotocamera al client mentre lo si
  legge, senza restare in memoria sul server;
* **scattare** dal client: la foto (il JPEG se la fotocamera salva
  RAW+JPEG) arriva subito al client e resta anche sulla scheda;
* chiedere un'**anteprima** (un fotogramma) o aprire il **mirino dal
  vivo**, visibile da tutte le postazioni insieme come una webcam (sulle
  reflex alza lo specchio). Mentre qualcuno guarda dal vivo la fotocamera è
  occupata: scatto ed elenco lo dicono; chiuso l'ultimo mirino, il server la
  libera subito.
* usare il mirino come **webcam** di una postazione («Usa come webcam di
  questo PC» o `lanusb webcam NOME --to virtual`): Zoom, Teams, OBS o il
  programma di acquisizione la vedono come «LanUSB Webcam»; intanto la
  fotocamera è occupata come con il mirino aperto;
* cambiare le **impostazioni di scatto** («Impostazioni»): programma di
  esposizione, ISO, tempo, diaframma, compensazione, bilanciamento del
  bianco, messa a fuoco, qualità e formato, dove salvare la foto, con il
  livello della batteria. Si mostrano solo quelle che la fotocamera offre e
  si scelgono solo i valori che dà lei.

Il lavoro lo fa **gphoto2**, che va installato sul server
(`sudo apt install gphoto2`, `brew install gphoto2`): LanUSB lo avvia come
programma esterno, non include la sua libreria; se manca, la Diagnostica lo
segnala e lo installa con un clic. Un comando alla volta per
fotocamera. Se la fotocamera è in **USB fisico** su una postazione, la
scheda lo dice: in quel momento la usa il programma di quella postazione
(Nikon NX Tether, EOS Utility, Lightroom, Capture One, digiCamControl).
Sul desktop Linux gvfs tende a prendersi la fotocamera: LanUSB lo spiega
nell'errore (chiudere il file manager o `pkill -f gvfs-gphoto2`).

Da riga di comando (anche per automazioni e photobooth):
`lanusb camera NOME list`, `lanusb camera NOME get --last 5 -o Foto`,
`lanusb camera NOME get --new -o Foto` (solo le foto che nella cartella
mancano ancora: per scaricare a fine servizio senza doppioni),
`lanusb camera NOME shoot -o scatto.jpg`,
`lanusb camera NOME settings iso=400 shutterspeed=1/250`.

API: `GET /api/v1/devices/K/camera` (modello e file),
`GET …/camera/file?path=…`, `POST …/camera/capture`,
`GET …/camera/preview`, `GET …/camera/live` (MJPEG; `?once=1` una sola
immagine), `GET …/camera/settings` e `PUT …/camera/settings`
(`{"iso":"400"}`).

Più avanti: scarico automatico in una cartella condivisa.

## Chiavette e lettori di schede

* Il server monta il dispositivo e lo condivide come **cartella di rete**
  (sola lettura di default, lettura e scrittura su richiesta), con
  espulsione sicura coordinata.
* Sul client i file si aprono nella finestra «Apri file» oppure con
  **«Collega come unità»**: il disco compare tra le unità del PC come
  un'unità di rete mappata (lettera di unità su Windows, volume nel Finder
  su macOS, posizione di rete GVfs su Linux) e i programmi aprono e salvano
  direttamente lì. Da riga di comando: `lanusb drive NOME [--letter Z]`.
  * Come funziona: il server offre il disco in WebDAV
    (`/api/v1/devices/K/dav/V`) solo ai client abbinati e ammessi;
    LanUSB del client apre un inoltro su `127.0.0.1` che aggiunge
    l'accesso, e il sistema collega quell'indirizzo. Si scollega quando si
    preme «Scollega unità» o si chiude LanUSB.
  * Windows: usa il servizio WebClient (incluso in Windows 10/11). La
    Diagnostica controlla che sia acceso e alza il limite di 50 MB per file
    (fino a 4 GB, il massimo di Windows); la disinstallazione rimette i
    valori di prima.
* Per i lettori di schede del laboratorio: importazione automatica in una
  cartella condivisa.

## Audio

* **Microfoni**: trasmessi ai client come microfono virtuale (fase
  successiva).
* **Cuffie e altoparlanti**: solo USB fisico.

## Lettori di smart card (firma digitale, CNS, CIE, token)

Riconosciuti dalla classe USB (CCID, 0x0B) **dalla 0.3.9**: solo USB
fisico, una postazione alla volta. Le smart card hanno tempi di risposta
stretti: in rete locale cablata funzionano, su Wi‑Fi instabile o VPN lente
la firma può interrompersi. La scheda del dispositivo lo ricorda.

## Altri dispositivi

Solo USB fisico con passaggio automatico. Nelle impostazioni AutoShare è
disattivato, con la spiegazione del perché.

---

## Piattaforme

| Funzione | Server Windows | Server Debian 13 | Server macOS | Client Windows | Client Debian 13 | Client macOS |
|---|---|---|---|---|---|---|
| USB fisico | ✅ usbipd-win | ✅ kernel | ❌¹ | ✅ usbip-win2 | ✅ kernel (`vhci-hcd`) | ❌² |
| Scanner AutoShare | ✅ WIA | ✅ SANE | ✅ SANE / Image Capture | ✅ app + eSCL | ✅ app + eSCL | ✅ app + eSCL |
| Stampa AutoShare | ✅ spooler | ✅ CUPS | ✅ CUPS³ | ✅ stampante / IPP | ✅ IPP | ✅ IPP (stampa di rete standard) |
| Webcam AutoShare | ✅ Media Foundation | ✅ V4L2 | ✅ AVFoundation | ✅ webcam virtuale | ✅ v4l2loopback | ✅ Camera Extension⁴ |
| Trasmissione input | ✅ Raw Input | ✅ evdev | ✅ IOHID⁵ | ✅ SendInput | ✅ uinput | ✅ eventi di sistema⁵ |
| Fotocamere | ✅ WPD | ✅ libgphoto2 | ✅ libgphoto2 | ✅ app | ✅ app | ✅ app |
| App LanUSB (Tauri) | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |

1. macOS non lascia cedere un dispositivo ad altri PC. Dalla 0.4.3 il
   server su Mac elenca i dispositivi collegati (`ioreg`) e li offre solo
   in AutoShare; compilato e provato con dati d'esempio, non ancora su un
   Mac vero.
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

## Chiavi di licenza (dalla 0.4)

Chiavi hardware Sentinel/SafeNet (HASP, HL, SRM, SL), Wibu CodeMeter e
Feitian ROCKEY: riconosciute da sole (produttore USB o nome) e marcate
«🔑 Chiave di licenza». Si usano solo in **USB fisico**, un PC alla volta,
perché il programma protetto deve vedere la chiave come se fosse collegata.

- Passaggio solo con preavviso: chi chiede la chiave aspetta che chi la usa
  la lasci, o al massimo 5 minuti di preavviso (il programma protetto va
  chiuso prima, altrimenti può perdere il lavoro). Nessun rilascio per
  inattività: la chiave non manda traffico anche quando il programma la usa.
- Chi la tiene ha fino a 60 minuti dopo una richiesta e può chiedere una
  proroga di 15 minuti.
- Le chiavi «di rete» (licenze multiple) vanno invece lasciate sul server con
  il loro gestore di licenze (Sentinel License Manager, CodeMeter Runtime):
  i PC le trovano in rete senza LanUSB.

Si può scegliere a mano l'uso «Chiave di licenza» nelle impostazioni del
dispositivo (`lanusb settings DEV --usage license`).
