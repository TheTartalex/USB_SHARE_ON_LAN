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
programma in modo separato.

#### Principale Windows 10/11 Pro: schermo virtuale

LanUSB aggiunge al principale un **monitor simulato** (driver *Indirect
Display*, lo stesso tipo usato dai programmi di streaming e dai visori VR):
per Windows è un monitor collegato in più, ma non esiste fisicamente e chi
è al principale non lo vede. Il programma (Epson Scan, Order Controller,
Futudent...) si apre lì; LanUSB cattura le sue finestre e le manda alle
postazioni.

**Driver: già pronto e firmato, niente firma nostra.** Si usa
[Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver)
(licenza MIT, pacchetti x64/ARM64 firmati tramite SignPath con certificato
della SignPath Foundation). Lo installa l'installer di LanUSB solo se si
attiva "Nascosto" su un dispositivo; si rimuove con LanUSB. Alternative
valutate in `LICENZE.md`.

**Come lavora**:

* **Posizione**: lo schermo virtuale sta **in diagonale** rispetto ai
  monitor veri, attaccato solo per l'angolo: il mouse di chi lavora al
  principale non ci finisce sopra per sbaglio. Risoluzione e scala dello
  schermo virtuale seguono la postazione che comanda (testo nitido).
* **Finestre fuori posto**: se un dialogo o un messaggio d'errore del
  programma si apre sul monitor vero, LanUSB lo riporta subito sullo
  schermo virtuale, centrato sulla sua finestra.
* **Barra delle applicazioni**: i pulsanti del programma sono tolti dalla
  barra e da Alt+Tab del principale, così chi ci lavora non li apre per
  errore.
* **Input senza disturbare** (il punto delicato: Windows Pro ha un solo
  mouse e una sola tastiera per sessione):
  * *Messaggi alle finestre* (predefinito): clic e tasti della postazione
    arrivano direttamente alle finestre del programma, il testo nei campi
    con UI Automation. Mouse, tastiera e finestra attiva di chi è al
    principale **non vengono toccati**. Funziona con i programmi Windows
    classici, come quelli del laboratorio (da confermare nella prova).
  * *Input vero* (solo per i programmi che non accettano i messaggi):
    LanUSB lo usa **solo quando chi è al principale è fermo** da qualche
    secondo, poi rimette finestra attiva e mouse com'erano. Se il
    principale è in uso, la postazione vede "principale in uso, un
    attimo…".
  * La scelta è automatica alla prima apertura e si può forzare nelle
    impostazioni del programma.
* **Appunti**: quelli della postazione vengono passati al programma solo
  al momento dell'incolla, e ripristinati subito: gli appunti di chi è al
  principale non cambiano.
* **Sessione bloccata**: se il principale viene bloccato (Win+L) o va in
  sospensione, Windows ferma la grafica e le postazioni vedono "principale
  bloccato". Per i PC del laboratorio: niente sospensione, blocco schermo
  con screensaver invece del blocco della sessione (impostazioni proposte
  dall'installer).
* **Più programmi insieme**: ogni programma ha il suo schermo virtuale; più
  postazioni possono usare programmi diversi in parallelo (ad esempio una
  Epson Scan e una Order Controller). Lo **stesso** programma si comanda
  una postazione alla volta (regia), come in Specchio.

Se il driver non è installato o non parte, LanUSB ripiega su Specchio e lo
dice nelle impostazioni.

Alternative valutate e **scartate** per Windows:

* desktop virtuali di Windows (Visualizzazione attività): le finestre sugli
  altri desktop sono nascoste dal sistema e non si possono catturare;
* trucchi per forzare più sessioni su Windows Pro: vietati dalla licenza e
  segnalati dagli antivirus;
* tecniche da "desktop nascosto": sono quelle dei programmi di controllo
  remoto malevoli, gli antivirus le bloccano (vedi `PIANO.md` §4);
* macchina virtuale "PC di servizio" con Hyper-V: scartata per spazio
  (+60 GB, +4–8 GB di RAM) e prestazioni del principale;
* Windows Server con Servizi Desktop remoto: costo delle licenze e
  compatibilità dei driver delle stampanti/scanner da verificare.

#### Principale Debian 13

Sessioni grafiche senza schermo, una per postazione, anche **più
postazioni insieme**: per i programmi Linux (VueScan, XSane, Simple
Scan...). Non servono macchine virtuali: è una funzione normale di Linux.

#### Principale macOS

Solo Specchio: macOS non permette sessioni grafiche nascoste né monitor
simulati senza estensioni firmate Apple.

## Da un sistema all'altro

Il visore delle App remote fa parte della app LanUSB su **Windows, macOS
e Debian**, con lo stesso protocollo: qualunque postazione apre i
programmi di qualunque principale.

| Programma \ Postazione | Windows | Mac | Debian |
|---|---|---|---|
| **Windows** (principale Windows, Specchio o schermo virtuale) | ✅ | ✅ | ✅ |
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
* **DPI diversi**: sullo schermo virtuale di Windows e nelle sessioni nascoste di Debian LanUSB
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
   Specchio o Nascosto, cartelle della postazione sì/no, icona sul desktop
   sì/no, postazioni ammesse. Si può aggiungere qualsiasi altro programma
   con "Sfoglia…".
3. Sulle postazioni compaiono **da sole** le icone (vedi sotto). Nessuna
   installazione sulle postazioni oltre a LanUSB.

## Icone sulle postazioni

Ogni postazione abbinata riceve dal principale l'elenco dei programmi
offerti (solo quelli a cui è ammessa) e crea **le icone da sola**:

* **Windows**: collegamento nel menu Start (cartella "LanUSB") e, se
  scelto, sul **desktop**; Windows 10 e 11 allo stesso modo.
* **Debian**: voce nel menu applicazioni (`.desktop`) e sul desktop.
* **macOS**: piccola app in `~/Applications/LanUSB` (compare in Launchpad e
  si può mettere nel Dock).

Nome: **"Epson Scan · V700 (PC-Lab)"**, con l'**icona vera del programma**
presa dal principale (dall'eseguibile o dal catalogo) e un piccolo
contrassegno LanUSB. Doppio clic: si apre la finestra del programma dal
principale (se il principale è spento, un messaggio chiaro invece di un
errore).

Le icone si **tengono aggiornate da sole**: programma aggiunto sul
principale → icona nuova; tolto, rinominato o postazione non più ammessa →
icona tolta o rinominata. LanUSB tocca solo le icone che ha creato lui
(le riconosce da un elenco suo), mai quelle dell'utente; se l'utente ne
sposta una in un'altra cartella, la lascia dov'è.

## Limiti onesti

* Le finestre di **Controllo account utente** (UAC) e la schermata di
  accesso di Windows non si possono comandare da remoto (protezione di
  Windows): i programmi vanno configurati per partire senza richiedere
  diritti di amministratore.
* Su Windows Pro **una postazione alla volta comanda** lo stesso programma
  (una sola sessione). In Specchio chi è al principale lo vede; con lo
  schermo virtuale no, ma i programmi che non accettano i messaggi alle
  finestre aspettano che chi è al principale sia fermo qualche secondo.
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
   cartelle della postazione, salvataggio sulla postazione), icone sulle
   postazioni.
2. **Nascosto**: schermo virtuale su principale Windows, sessioni senza
   schermo su principale Debian.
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
| T-98 | Schermo virtuale: Epson Scan, Order Controller, Hot Folder DNP, Futudent comandati da una postazione mentre al principale si lavora in Photoshop | chi è al principale non vede nulla e non perde mouse, tastiera né finestra attiva |
| T-99 | Schermo virtuale: messaggio d'errore del programma | compare sulla postazione, mai sul monitor del principale |
| T-100 | Icone: programma aggiunto, rinominato, tolto, postazione esclusa | le icone sulle postazioni seguono entro un minuto; quelle dell'utente non vengono toccate |
