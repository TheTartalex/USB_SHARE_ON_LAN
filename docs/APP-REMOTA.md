# App remota: aprire dal client il programma del produttore

![Pagina «Programmi» sul client](img/pc-programmi.png)

Esempio: dal client si apre **Epson Scan**, ma il programma gira sul
Server, accanto al V700, e sul client compare solo la sua
finestra. Così funzionano i programmi proprietari che parlano solo con il
"loro" scanner, stampante o telecamera, senza spostare il dispositivo e
senza installarli sui client.

È un terzo modo di usare **AutoShare**, accanto ai servizi per tipo di
dispositivo (coda scanner, coda di stampa, video, input):

| | USB fisico | AutoShare (servizio) | AutoShare · App remota |
|---|---|---|---|
| Dove gira il programma | sul client | sul server (LanUSB) | sul server |
| Programma installato | su ogni client | nessuno | solo sul server |
| Più client | una alla volta | insieme, in coda | tutti vedono, uno comanda |
| Licenze del programma | una per client | – | una sola (quella del server) |

## Due varianti

### 1. Specchio (il programma è aperto sul server)

Il programma resta aperto e visibile sul server. I client che si
collegano ne vedono **una copia dal vivo**; **una sola alla volta comanda**
(la "regia"), le altre guardano. È il caso descritto: 2–3 client
collegati allo stesso Epson Scan aperto sul server.

* **La regia passa da sola**, con le stesse regole del passaggio
  automatico: chi chiede il comando lo ottiene quando chi ce l'ha è fermo
  da qualche secondo; se è in corso una scansione si aspetta la fine;
  "Urgente" e priorità come per gli altri dispositivi. Chi è seduto al
  server è un client come le altre: toccando mouse o tastiera
  riprende il comando.
* Tutti vedono cosa fa chi comanda (cursore e nome del client
  evidenziati), così non ci sono sorprese.

### 2. Nascosto (il programma non si vede sul server)

Il programma gira **senza comparire sullo schermo del server**: chi ci
lavora continua a usare il PC normalmente mentre dai client si usa il
programma in modo separato.

#### Server Windows 10/11 Pro: schermo virtuale

LanUSB aggiunge al server un **monitor simulato** (driver *Indirect
Display*, lo stesso tipo usato dai programmi di streaming e dai visori VR):
per Windows è un monitor collegato in più, ma non esiste fisicamente e chi
è al server non lo vede. Il programma (Epson Scan, Order Controller,
Futudent...) si apre lì; LanUSB cattura le sue finestre e le manda alle
client.

**Driver: già pronto e firmato, niente firma nostra.** Si usa
[Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver)
(licenza MIT, pacchetti x64/ARM64 firmati tramite SignPath con certificato
della SignPath Foundation). Lo installa l'installer di LanUSB solo se si
attiva "Nascosto" su un dispositivo; si rimuove con LanUSB. Alternative
valutate in `LICENZE.md`.

**Se non compare** (Diagnostica → «Schermo virtuale» → Installa): LanUSB
cerca l'uscita virtuale tra tutte quelle di Windows (con due schede video
sono anche più di 16), la collega solo se ha il suo monitor, e se manca
spegne e riaccende il driver e riprova. In **Desktop remoto di Windows** non
può comparire, perché quella sessione vede solo i suoi schermi: va installato
davanti al PC o con AnyDesk/RustDesk. Nel registro resta l'elenco delle
uscite viste.

**Come lavora**:

* **Posizione**: lo schermo virtuale sta **in diagonale** rispetto ai
  monitor veri, attaccato solo per l'angolo: il mouse di chi lavora al
  server non ci finisce sopra per sbaglio. Risoluzione e scala dello
  schermo virtuale seguono il client che comanda (testo nitido).
* **Mai il mouse o l'immagine lì** (dalla 0.4.10): lo schermo virtuale è nel
  desktop **solo mentre un programma nascosto è aperto**, poi LanUSB lo
  toglie. Mentre c'è, il puntatore che ci finisce sopra torna subito sul
  monitor vero, e così le finestre di chi lavora al server. Se da
  **Proietta** (Win+P) si sceglie «Solo secondo schermo» e resta acceso solo
  quello virtuale, LanUSB se ne accorge in un paio di secondi e rimette
  l'immagine sul monitor vero. Un server senza monitor non viene toccato.
* **Si può spegnere** (dalla 0.4.10): pagina **Server** → Generale →
  «Schermo virtuale per i programmi nascosti». Spento, Windows non lo vede
  più; i programmi nascosti si vedono sullo schermo del server (Specchio).
  Non disinstalla niente: si riaccende dallo stesso interruttore.
* **Finestre fuori posto**: se un dialogo o un messaggio d'errore del
  programma si apre sul monitor vero, LanUSB lo riporta subito sullo
  schermo virtuale, centrato sulla sua finestra.
* **Barra delle applicazioni**: i pulsanti del programma sono tolti dalla
  barra e da Alt+Tab del server, così chi ci lavora non li apre per
  errore.
* **Input senza disturbare** (il punto delicato: Windows Pro ha un solo
  mouse e una sola tastiera per sessione):
  * *Messaggi alle finestre* (predefinito): clic e tasti del client
    arrivano direttamente alle finestre del programma, il testo nei campi
    con UI Automation. Mouse, tastiera e finestra attiva di chi è al
    server **non vengono toccati**. Funziona con i programmi Windows
    classici, come quelli del laboratorio (da confermare nella prova).
  * *Input vero* (solo per i programmi che non accettano i messaggi):
    LanUSB lo usa **solo quando chi è al server è fermo** da qualche
    secondo, poi rimette finestra attiva e mouse com'erano. Se il
    server è in uso, il client vede "server in uso, un
    attimo…".
  * La scelta è automatica alla prima apertura e si può forzare nelle
    impostazioni del programma.
* **Appunti**: quelli del client vengono passati al programma solo
  al momento dell'incolla, e ripristinati subito: gli appunti di chi è al
  server non cambiano.
* **Sessione bloccata**: se il server viene bloccato (Win+L) o va in
  sospensione, Windows ferma la grafica e i client vedono "server
  bloccato". Per i PC del laboratorio: niente sospensione, blocco schermo
  con screensaver invece del blocco della sessione (impostazioni proposte
  dall'installer).
* **Più programmi insieme**: ogni programma ha il suo schermo virtuale; più
  client possono usare programmi diversi in parallelo (ad esempio una
  Epson Scan e una Order Controller). Lo **stesso** programma si comanda
  un client alla volta (regia), come in Specchio.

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
  (+60 GB, +4–8 GB di RAM) e prestazioni del server;
* Windows Server con Servizi Desktop remoto: costo delle licenze e
  compatibilità dei driver delle stampanti/scanner da verificare.

#### Server Debian 13

Sessioni grafiche senza schermo, una per client, anche **più
client insieme**: per i programmi Linux (VueScan, XSane, Simple
Scan...). Non servono macchine virtuali: è una funzione normale di Linux.

#### Server macOS

Solo Specchio: macOS non permette sessioni grafiche nascoste né monitor
simulati senza estensioni firmate Apple.

## Da un sistema all'altro

Il visore delle App remote fa parte della app LanUSB su **Windows, macOS
e Debian**, con lo stesso protocollo: qualunque client apre i
programmi di qualunque server.

| Programma \ Client | Windows | Mac | Debian |
|---|---|---|---|
| **Windows** (server Windows, Specchio o schermo virtuale) | ✅ | ✅ | ✅ |
| **Linux** (server Debian) | ✅ | ✅ | ✅ |
| **macOS** (server Mac, solo Specchio) | ✅ | ✅ | ✅ |

Sul client ogni finestra è una finestra nativa di quel sistema
(barra del titolo, Dock/barra delle applicazioni, Alt+Tab/Cmd+Tab). Le
scorciatoie vengono tradotte (Cmd+C sul Mac → Ctrl+C per un programma
Windows), il layout di tastiera del client viene rispettato.

## Ridimensionamento e DPI

* **Ridimensionare**: trascinando il bordo della finestra sulla
  client, il programma viene ridimensionato davvero sul server
  (non è uno zoom), nei limiti che il programma accetta: i dialoghi a
  dimensione fissa restano fissi, le finestre con dimensione minima non
  scendono sotto.
* **Spostare, ingrandire, ridurre a icona** come una finestra normale.
* **DPI diversi**: sullo schermo virtuale di Windows e nelle sessioni nascoste di Debian LanUSB
  imposta la scala di visualizzazione uguale a quella del client che
  comanda (100 %, 125 %, 150 %, 200 % Retina...): i testi sono nitidi,
  pixel per pixel. Chi guarda da uno schermo con scala diversa riceve
  l'immagine adattata con un filtro di qualità. Se il client sposta la
  finestra su un altro monitor con scala diversa, la scala si adatta.
* In Specchio la scala è quella del server: il client adatta
  l'immagine (ridotta se il server è un 4K e il client un portatile).
* Schermi grandi (4K, ultrawide): più finestre affiancate, nessun limite
  di dimensione oltre a quelli del programma.

## Finestre, popup e finestre di dialogo

* LanUSB segue **tutte le finestre del programma**, comprese quelle aperte
  da processi figli (es. l'interfaccia TWAIN): finestra principale, popup,
  messaggi, "Apri", "Salva con nome", anteprime.
* Sul client ogni finestra diventa **una finestra vera**, con il suo
  titolo e la sua icona nella barra delle applicazioni, nella stessa
  posizione relativa, sopra la sua finestra proprietaria. I dialoghi
  modali bloccano la finestra sotto, come sul server.
* Schermi diversi: se il server è un 4K e il client un 1366×768,
  le finestre vengono ridotte in proporzione (mai tagliate); su schermi
  più grandi si usa la scala del sistema del client.
* Video: cattura per finestra (Windows Graphics Capture), codifica H.264/
  HEVC in hardware dove c'è, solo le parti che cambiano; obiettivo
  < 50 ms in LAN.

## File: aprire, salvare, trascinare

**Cartelle del client nel server.** Quando un client apre
un'App remota, le cartelle che ha scelto di offrire ("Documenti",
"Scansioni", "Desktop"...) compaiono nel server sotto **«Client
Banco-1»**, visibili nelle finestre Apri e Salva del programma:

* Windows: cartella sincronizzata con le API di sistema per i file cloud
  (le stesse di OneDrive: nessun driver nostro). I file si scaricano solo
  quando il programma li apre.
* Debian (Xpra): trasferimento file di Xpra + cartella montata.

**Aprire un file del client**: nel dialogo "Apri" si sceglie
«Client Banco-1 › Documenti › foto.jpg»: il file viene letto dalla
client in quel momento.

**Salvare sul client**: se nel dialogo "Salva" si sceglie una
cartella del client, il file **viene scritto sul disco della
client**, non sul server (sul server resta solo il segnaposto
della cartella, poi rimosso). Opzione per programmi che salvano sempre
nella stessa cartella (es. le scansioni di Epson Scan): "i file salvati in
questa cartella vanno al client che ha la regia".

**Trascinare (drag and drop)**:

* dal client dentro la finestra del programma: il file viene copiato
  nella cartella del client e "rilasciato" nel punto esatto della
  finestra sul server (i programmi classici ricevono il rilascio come
  da Esplora risorse; per quelli che usano il trascinamento OLE, un
  piccolo aiutante di LanUSB sul server esegue il trascinamento vero);
* dal programma verso il client (es. trascinare la scansione sul
  desktop): sperimentale; in alternativa il comando **"Invia alla
  client"** nel menu della finestra.

**Appunti**: copia e incolla di testo, immagini e file tra client e
programma.

## Configurazione: quanti programmi per dispositivo?

Quanti se ne vuole. Nelle impostazioni del dispositivo (sul server) c'è
la sezione **App remote**:

1. LanUSB propone da solo i programmi **già installati sul server**
   adatti a quel dispositivo, riconosciuti dal catalogo (vedi
   `RICONOSCIMENTO.md`): per il V700 ad esempio Epson Scan, SilverFast,
   VueScan; per la DNP DS620 Hot Folder Print; per la Futudent il
   Futudent Recording Software.
2. Si spuntano quelli da offrire; per ognuno: nome del collegamento,
   Specchio o Nascosto, cartelle del client sì/no, icona sul desktop
   sì/no, client ammessi. Si può aggiungere qualsiasi altro programma
   con "Sfoglia…".
3. Sui client compaiono **da sole** le icone (vedi sotto). Nessuna
   installazione sui client oltre a LanUSB.

## Icone sui client

Ogni client abbinato riceve dal server l'elenco dei programmi
offerti (solo quelli a cui è ammessa) e crea **le icone da sola**, se
scelto nelle sue **Impostazioni → Scorciatoie** (dalla 0.3.11 di default
nessuna icona: «Programmi remoti nel menu Start» e «sul desktop», oppure
`lanusb shortcuts --apps-menu true --apps-desktop true`). I programmi si
aprono comunque dalla pagina Programmi della finestra di LanUSB.

* **Windows**: collegamento nel menu Start (cartella "LanUSB") e, se
  scelto, sul **desktop**; Windows 10 e 11 allo stesso modo.
* **Debian**: voce nel menu applicazioni (`.desktop`) e sul desktop.
* **macOS**: piccola app in `~/Applications/LanUSB` (compare in Launchpad e
  si può mettere nel Dock).

Nome: **"Epson Scan · V700 (PC-Lab)"**, con l'**icona vera del programma**
presa dal server (dall'eseguibile o dal catalogo) e un piccolo
contrassegno LanUSB. Doppio clic: si apre la finestra del programma dal
principale (se il server è spento, un messaggio chiaro invece di un
errore).

Le icone si **tengono aggiornate da sole**: programma aggiunto sul
server → icona nuova; tolto, rinominato o client non più ammesso →
icona tolta o rinominata. LanUSB tocca solo le icone che ha creato lui
(le riconosce da un elenco suo), mai quelle dell'utente; se l'utente ne
sposta una in un'altra cartella, la lascia dov'è.

## Limiti onesti

* Le finestre di **Controllo account utente** (UAC) e la schermata di
  accesso di Windows non si possono comandare da remoto (protezione di
  Windows): i programmi vanno configurati per partire senza richiedere
  diritti di amministratore.
* Su Windows Pro **un client alla volta comanda** lo stesso programma
  (una sola sessione). In Specchio chi è al server lo vede; con lo
  schermo virtuale no, ma i programmi che non accettano i messaggi alle
  finestre aspettano che chi è al server sia fermo qualche secondo.
* Licenze: alcuni programmi vietano l'uso da remoto o lo legano a un
  utente; va verificato programma per programma. Anche l'uso di Windows
  client ha regole di licenza: la variante Specchio (una persona comanda,
  altri guardano) è come l'assistenza remota.
* Gli antivirus guardano con sospetto cattura dello schermo e input
  simulato: eseguibili firmati, consenso esplicito sul server,
  indicatore sempre visibile, registro delle sessioni.

## Fasi

Fase **7b** di `PIANO.md`, in tre passi:

1. **Specchio** su server Windows (cattura per finestra, regia,
   cartelle del client, salvataggio sul client), icone sulle
   client.
2. **Nascosto**: schermo virtuale su server Windows, sessioni senza
   schermo su principale Debian.
3. **Trascinamento** e "Invia al client".

Test (in aggiunta alla matrice di `PIANO.md`):

| # | Prova | Atteso |
|---|---|---|
| T-90 | Epson Scan sul server, 3 client in Specchio | tutti vedono, uno comanda, la regia passa a fine scansione |
| T-91 | "Salva con nome" su cartella del client | il file è sul disco del client, non sul server |
| T-92 | Dialogo "Apri" sui file del client | il file si apre senza copiarlo a mano |
| T-93 | Popup di errore del programma (carta finita, coperchio aperto) | compare sul client che comanda e su chi guarda |
| T-94 | Trascinamento di 20 foto dal client in Hot Folder / programma | arrivano tutte, nell'ordine |
| T-95 | Server 4K, client 1366×768 | finestre ridotte, testo leggibile, niente tagli |
| T-96 | Persona al server tocca il mouse durante una sessione | riprende il comando, il client viene avvisato |
| T-97 | Antivirus server (Defender, ESET, Kaspersky, Bitdefender) | nessun blocco con l'eseguibile firmato |
| T-98 | Schermo virtuale: Epson Scan, Order Controller, Hot Folder DNP, Futudent comandati da un client mentre al server si lavora in Photoshop | chi è al server non vede nulla e non perde mouse, tastiera né finestra attiva |
| T-99 | Schermo virtuale: messaggio d'errore del programma | compare sul client, mai sul monitor del server |
| T-100 | Icone: programma aggiunto, rinominato, tolto, client esclusa | le icone sui client seguono entro un minuto; quelle dell'utente non vengono toccate |
