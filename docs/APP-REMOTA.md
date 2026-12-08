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
| Dove gira il programma | sulla postazione | sul principale (LanUSB) | sul principale (quello del produttore) |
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

### 2. In background (il programma non si vede sul principale)

Il programma si apre solo quando una postazione lo chiede e non compare
sullo schermo del principale.

* **Principale Windows Server** (con Servizi Desktop remoto): è la via
  ufficiale Microsoft (RemoteApp). Ogni postazione ha la sua sessione
  nascosta; LanUSB crea i collegamenti e porta automaticamente le cartelle
  della postazione nel principale. Richiede Windows Server e le licenze
  RDS: da valutare se il principale è un PC dedicato.
* **Principale Windows 10/11 Pro** (la configurazione del laboratorio):
  Windows permette una sola sessione
  utente attiva, quindi non esistono sessioni nascoste ufficiali. LanUSB
  apre il programma su uno **schermo virtuale** (driver video virtuale
  firmato, senza driver nostri) che non è collegato a nessun monitor: il
  programma non si vede, ma mouse e tastiera del PC sono condivisi. Va bene
  quando al principale non lavora nessuno nello stesso momento; se qualcuno
  lo sta usando, LanUSB usa la variante Specchio e lo avvisa.
* **Principale Debian 13**: Xpra, fatto apposta per questo (sessioni
  nascoste, più utenti, finestre singole sulle postazioni, trasferimento
  file). Solo per programmi Linux (VueScan, XSane, Simple Scan...): i
  programmi Windows del produttore richiedono un principale Windows.

Niente tecniche da "desktop nascosto": sono quelle dei programmi di
controllo remoto malevoli e gli antivirus le bloccano (vedi `PIANO.md` §4).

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
   Specchio o In background, cartelle della postazione sì/no, postazioni
   ammesse. Si può aggiungere qualsiasi altro programma con "Sfoglia…".
3. Sulle postazioni compaiono i collegamenti nel menu Start / Launchpad /
   menu applicazioni: **"Epson Scan · V700 (PC-Lab)"**. Nessuna
   installazione sulle postazioni oltre a LanUSB.

## Limiti onesti

* Le finestre di **Controllo account utente** (UAC) e la schermata di
  accesso di Windows non si possono comandare da remoto (protezione di
  Windows): i programmi vanno configurati per partire senza richiedere
  diritti di amministratore.
* Con Windows 10/11 Pro **due postazioni non possono comandare nello
  stesso istante** (una sola sessione, un solo mouse): ed è anche il
  limite del dispositivo, che fa una cosa per volta.
* Licenze: alcuni programmi vietano l'uso da remoto o lo legano a un
  utente; va verificato programma per programma. Anche l'uso di Windows
  client come "server di applicazioni" ha regole di licenza: la variante
  Specchio (una persona comanda, altri guardano) è come l'assistenza
  remota; per sessioni nascoste multiple la via corretta è Windows Server.
* Gli antivirus guardano con sospetto cattura dello schermo e input
  simulato: eseguibili firmati, consenso esplicito sul principale,
  indicatore sempre visibile, registro delle sessioni.

## Fasi

Fase **7b** di `PIANO.md`, in tre passi:

1. **Specchio** su principale Windows (cattura per finestra, regia,
   cartelle della postazione, salvataggio sulla postazione).
2. **In background**: schermo virtuale su Windows 11 Pro; RemoteApp su
   Windows Server; Xpra su Debian.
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
