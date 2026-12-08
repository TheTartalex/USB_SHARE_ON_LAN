# App remota: aprire dalla postazione il programma del produttore

Esempio: dalla postazione si apre **Epson Scan**, ma il programma gira sul
PC principale, accanto al V700, e sulla postazione compare solo la sua
finestra. Così funzionano i programmi proprietari che parlano solo con il
"loro" scanner, stampante o telecamera, senza spostare il dispositivo e
senza installarli sulle postazioni.

È un terzo modo di usare **AutoShare**, accanto ai servizi per tipo di
dispositivo (coda scanner, coda di stampa, video, input):

| | USB fisico | AutoShare (servizio) | AutoShare · App remota |
|---|---|---|---|
| Dove gira il programma | sulla postazione | sul principale (LanUSB) | sul principale |
| Programma installato | su ogni postazione | nessuno | solo sul principale |
| Più postazioni | una alla volta | insieme, in coda | tutte vedono, una comanda |
| Licenze del programma | una per postazione | – | una sola (quella del principale) |

## Due varianti

### 1. Specchio (il programma è aperto sul principale)

Il programma resta aperto e visibile sul principale. Le postazioni che si
collegano ne vedono **una copia dal vivo**; **una sola alla volta comanda**
(la "regia"), le altre guardano. È il caso descritto: 2–3 postazioni
collegate allo stesso Epson Scan aperto sul principale.

* **La regia passa da sola**, con le stesse regole del passaggio
  automatico: chi chiede il comando lo ottiene quando chi ce l'ha è fermo
  da qualche secondo; se è in corso una scansione si aspetta la fine;
  "Urgente" e priorità come per gli altri dispositivi. Chi è seduto al
  principale è una postazione come le altre: toccando mouse o tastiera
  riprende il comando.
* Tutti vedono cosa fa chi comanda (cursore e nome della postazione
  evidenziati), così non ci sono sorprese.

### 2. Nascosto (il programma non si vede sul principale)

Il programma gira **senza comparire sullo schermo del principale**: chi ci
lavora continua a usare il PC normalmente mentre dalle postazioni si usa il
programma in modo separato. **Possibile solo con principale Debian.**

#### Principale Windows 10/11 Pro: solo Specchio

Windows 10/11 Pro ha **una sola sessione utente alla volta**: due persone
non possono usare lo stesso Windows insieme con mouse e tastiera separati
(lo fa Windows Server con i Servizi Desktop remoto, a pagamento). Le
alternative sono state valutate e **scartate**:

* desktop virtuali di Windows (Visualizzazione attività): le finestre sugli
  altri desktop sono nascoste dal sistema e non si possono catturare;
* trucchi per forzare più sessioni su Windows Pro: vietati dalla licenza e
  segnalati dagli antivirus;
* tecniche da "desktop nascosto": sono quelle dei programmi di controllo
  remoto malevoli, gli antivirus le bloccano (vedi `PIANO.md` §4);
* macchina virtuale "PC di servizio" con Hyper-V: funzionerebbe, ma
  scartata per spazio (+60 GB, +4–8 GB di RAM) e prestazioni del
  principale.

Su un principale Windows quindi l'App remota usa **Specchio**: il programma
è visibile sul principale e le postazioni lo comandano a turno. Per il
lavoro in parallelo da più postazioni ci sono i servizi AutoShare (coda
scanner, coda di stampa, video), che non richiedono il programma del
produttore.

#### Principale Debian 13

Sessioni grafiche senza schermo, una per postazione, anche **più
postazioni insieme**: per i programmi Linux (VueScan, XSane, Simple
Scan...). Non servono macchine virtuali: è una funzione normale di Linux.

#### Principale macOS

Solo Specchio: macOS non permette sessioni grafiche nascoste.

## Da un sistema all'altro

Il visore delle App remote fa parte della app LanUSB su **Windows, macOS
e Debian**, con lo stesso protocollo: qualunque postazione apre i
programmi di qualunque principale.

| Programma \ Postazione | Windows | Mac | Debian |
|---|---|---|---|
| **Windows** (principale Windows, Specchio) | ✅ | ✅ | ✅ |
| **Linux** (principale Debian) | ✅ | ✅ | ✅ |
| **macOS** (principale Mac, solo Specchio) | ✅ | ✅ | ✅ |

Sulla postazione ogni finestra è una finestra nativa di quel sistema
(barra del titolo, Dock/barra delle applicazioni, Alt+Tab/Cmd+Tab). Le
scorciatoie vengono tradotte (Cmd+C sul Mac → Ctrl+C per un programma
Windows), il layout di tastiera della postazione viene rispettato.

## Ridimensionamento e DPI

* **Ridimensionare**: trascinando il bordo della finestra sulla
  postazione, il programma viene ridimensionato davvero sul principale
  (non è uno zoom), nei limiti che il programma accetta: i dialoghi a
  dimensione fissa restano fissi, le finestre con dimensione minima non
  scendono sotto.
* **Spostare, ingrandire, ridurre a icona** come una finestra normale.
* **DPI diversi**: nelle sessioni nascoste di Debian LanUSB
  imposta la scala di visualizzazione uguale a quella della postazione che
  comanda (100 %, 125 %, 150 %, 200 % Retina...): i testi sono nitidi,
  pixel per pixel. Chi guarda da uno schermo con scala diversa riceve
  l'immagine adattata con un filtro di qualità. Se la postazione sposta la
  finestra su un altro monitor con scala diversa, la scala si adatta.
* In Specchio la scala è quella del principale: la postazione adatta
  l'immagine (ridotta se il principale è un 4K e la postazione un portatile).
* Schermi grandi (4K, ultrawide): più finestre affiancate, nessun limite
  di dimensione oltre a quelli del programma.

## Finestre, popup e finestre di dialogo

* LanUSB segue **tutte le finestre del programma**, comprese quelle aperte
  da processi figli (es. l'interfaccia TWAIN): finestra principale, popup,
  messaggi, "Apri", "Salva con nome", anteprime.
* Sulla postazione ogni finestra diventa **una finestra vera**, con il suo
  titolo e la sua icona nella barra delle applicazioni, nella stessa
  posizione relativa, sopra la sua finestra proprietaria. I dialoghi
  modali bloccano la finestra sotto, come sul principale.
* Schermi diversi: se il principale è un 4K e la postazione un 1366×768,
  le finestre vengono ridotte in proporzione (mai tagliate); su schermi
  più grandi si usa la scala del sistema della postazione.
* Video: cattura per finestra (Windows Graphics Capture), codifica H.264/
  HEVC in hardware dove c'è, solo le parti che cambiano; obiettivo
  < 50 ms in LAN.

## File: aprire, salvare, trascinare

**Cartelle della postazione nel principale.** Quando una postazione apre
un'App remota, le cartelle che ha scelto di offrire ("Documenti",
"Scansioni", "Desktop"...) compaiono nel principale sotto **«Postazione
Banco-1»**, visibili nelle finestre Apri e Salva del programma:

* Windows: cartella sincronizzata con le API di sistema per i file cloud
  (le stesse di OneDrive: nessun driver nostro). I file si scaricano solo
  quando il programma li apre.
* Debian (Xpra): trasferimento file di Xpra + cartella montata.

**Aprire un file della postazione**: nel dialogo "Apri" si sceglie
«Postazione Banco-1 › Documenti › foto.jpg»: il file viene letto dalla
postazione in quel momento.

**Salvare sulla postazione**: se nel dialogo "Salva" si sceglie una
cartella della postazione, il file **viene scritto sul disco della
postazione**, non sul principale (sul principale resta solo il segnaposto
della cartella, poi rimosso). Opzione per programmi che salvano sempre
nella stessa cartella (es. le scansioni di Epson Scan): "i file salvati in
questa cartella vanno alla postazione che ha la regia".

**Trascinare (drag and drop)**:

* dalla postazione dentro la finestra del programma: il file viene copiato
  nella cartella della postazione e "rilasciato" nel punto esatto della
  finestra sul principale (i programmi classici ricevono il rilascio come
  da Esplora risorse; per quelli che usano il trascinamento OLE, un
  piccolo aiutante di LanUSB sul principale esegue il trascinamento vero);
* dal programma verso la postazione (es. trascinare la scansione sul
  desktop): sperimentale; in alternativa il comando **"Invia alla
  postazione"** nel menu della finestra.

**Appunti**: copia e incolla di testo, immagini e file tra postazione e
programma.

## Configurazione: quanti programmi per dispositivo?

Quanti se ne vuole. Nelle impostazioni del dispositivo (sul principale) c'è
la sezione **App remote**:

1. LanUSB propone da solo i programmi **già installati sul principale**
   adatti a quel dispositivo, riconosciuti dal catalogo (vedi
   `RICONOSCIMENTO.md`): per il V700 ad esempio Epson Scan, SilverFast,
   VueScan; per la DNP DS620 Hot Folder Print; per la Futudent il
   Futudent Recording Software.
2. Si spuntano quelli da offrire; per ognuno: nome del collegamento,
   Specchio o Nascosto (solo Debian), cartelle della postazione sì/no, postazioni
   ammesse. Si può aggiungere qualsiasi altro programma con "Sfoglia…".
3. Sulle postazioni compaiono i collegamenti nel menu Start / Launchpad /
   menu applicazioni: **"Epson Scan · V700 (PC-Lab)"**. Nessuna
   installazione sulle postazioni oltre a LanUSB.

## Limiti onesti

* Le finestre di **Controllo account utente** (UAC) e la schermata di
  accesso di Windows non si possono comandare da remoto (protezione di
  Windows): i programmi vanno configurati per partire senza richiedere
  diritti di amministratore.
* Su Windows Pro **una postazione alla volta comanda** il programma
  (Specchio, una sola sessione) e chi è al principale lo vede: per il
  lavoro in parallelo ci sono i servizi AutoShare.
* Licenze: alcuni programmi vietano l'uso da remoto o lo legano a un
  utente; va verificato programma per programma. Anche l'uso di Windows
  client ha regole di licenza: la variante Specchio (una persona comanda,
  altri guardano) è come l'assistenza remota.
* Gli antivirus guardano con sospetto cattura dello schermo e input
  simulato: eseguibili firmati, consenso esplicito sul principale,
  indicatore sempre visibile, registro delle sessioni.

## Fasi

Fase **7b** di `PIANO.md`, in tre passi:

1. **Specchio** su principale Windows (cattura per finestra, regia,
   cartelle della postazione, salvataggio sulla postazione).
2. **Nascosto** su principale Debian (sessioni senza schermo).
3. **Trascinamento** e "Invia alla postazione".

Test (in aggiunta alla matrice di `PIANO.md`):

| # | Prova | Atteso |
|---|---|---|
| T-90 | Epson Scan sul principale, 3 postazioni in Specchio | tutte vedono, una comanda, la regia passa a fine scansione |
| T-91 | "Salva con nome" su cartella della postazione | il file è sul disco della postazione, non sul principale |
| T-92 | Dialogo "Apri" sui file della postazione | il file si apre senza copiarlo a mano |
| T-93 | Popup di errore del programma (carta finita, coperchio aperto) | compare sulla postazione che comanda e su chi guarda |
| T-94 | Trascinamento di 20 foto dalla postazione in Hot Folder / programma | arrivano tutte, nell'ordine |
| T-95 | Principale 4K, postazione 1366×768 | finestre ridotte, testo leggibile, niente tagli |
| T-96 | Persona al principale tocca il mouse durante una sessione | riprende il comando, la postazione viene avvisata |
| T-97 | Antivirus principali (Defender, ESET, Kaspersky, Bitdefender) | nessun blocco con l'eseguibile firmato |
