# Le funzioni, una per una (dalla 0.4.5)

Tutto quello che si può fare oltre a collegare un dispositivo. Nella finestra di
LanUSB sta quasi tutto nella pagina **Strumenti**; con **Ctrl+K** si cercano
pagine, dispositivi e comandi.

Client e server vanno aggiornati tutti e due: una funzione che il server non
conosce ancora semplicemente non compare.

![Pagina «Strumenti»](img/pc-strumenti.png)

- [Stampare](#stampare) · [Ristampa](#ristampa) ·
  [Cabina foto](#cabina-foto) · [Scatto in studio](#scatto-in-studio) ·
  [Clienti con il telefono](#clienti-con-il-telefono) · [LanChoice](#lanchoice) · [Etichette](#etichette)
- [Scanner](#scanner) · [Webcam](#webcam) · [Dischi e schede](#dischi-e-schede)
- [Tra i PC](#tra-i-pc): invio di file, appunti condivisi, un mouse per più PC
- [Porte seriali](#porte-seriali) · [Prove e diagnosi](#prove-e-diagnosi) · [Avvisi ad altri programmi](#avvisi-ad-altri-programmi)
- [Riga di comando](#riga-di-comando)

## Stampare

![Finestra «Stampa foto»](img/pc-stampa-foto.png)

**Stampa foto…** (sulla scheda di una stampante in AutoShare) impagina sul
client, a 300 o 600 dpi, e al server manda fogli già pronti:

- una foto per foglio, 2, 4, 6 o 9 per foglio, misura a scelta in millimetri,
  poster su più fogli, provini con i nomi dei file;
- **fototessere** con le misure dei documenti (35 × 45, 51 × 51, 50 × 70…) e la
  guida per l'altezza del viso, che non si stampa;
- **strisce 5 × 15**, come nelle cabine;
- **calendario**: una foto al mese, da quando vuoi e per quanti mesi vuoi, con le
  feste italiane in rosso;
- **collage**: tutte le foto sullo stesso foglio, ognuna con le sue proporzioni;
- **istantanee** con il bordo bianco e la scritta sotto (o il nome del file), 88 × 107
  o 54 × 86 mm, con il contorno da ritagliare;
- «Migliora» (toglie velature e dominanti), luminosità, contrasto,
  saturazione, bianco e nero, logo, scritta, segni di taglio, correzione della
  misura per le stampanti che ingrandiscono;
- **foglio di prova** (in «Prova e misure della stampante»): colori, grigi,
  incarnati, testi piccoli, righelli e bordi numerati sulla carta scelta. Si
  misura il righello, si scrive il numero, e da lì fototessere e misure precise
  escono giuste anche sulle stampanti che ingrandiscono;
- formati preferiti da richiamare con un clic, foto incollate con Ctrl+V.

La carta si sceglie tra i formati che il driver della stampante dichiara.

**Stampa con LanUSB** (tasto destro in Esplora file) accetta più foto insieme
e può aprire «Stampa immagini» di Windows sul server oppure questa
impaginazione. Le foto vengono raddrizzate secondo l'orientamento scritto
dalla fotocamera e i profili colore (Adobe RGB, Display P3…) convertiti. I
file grandi passano a pezzi: se la rete cade si riprende da dove si era.

## Ristampa

![Le ultime stampe con l'anteprima](img/pc-ristampa.png)

In **Attività e code** → **Ristampa** si attiva una volta e si sceglie per quanto
tenere le stampe (da un giorno a tre mesi). Da lì in poi ogni stampa mandata con
LanUSB si ritrova con la sua anteprima: si cerca per nome, si scelgono le copie e
si ristampa con le stesse impostazioni, oppure si reimpagina.

Ognuno vede le proprie; un'opzione le mostra a tutti i PC abbinati. Le copie
stanno sul server, al massimo 4 GB, e si cancellano da sole; spegnendo la
funzione si cancellano subito. Non comprende le stampe fatte dai programmi con la
stampante in USB fisico o dalla finestra «Stampa immagini» di Windows.

## Cabina foto

![Cabina foto con il conto alla rovescia](img/pc-cabina.png)

In **Strumenti → Cabina foto**. Una webcam, un conto alla rovescia, da uno a quattro
scatti e la stampa: chi è davanti fa tutto con un tocco o con la barra
spaziatrice.

Si scelgono webcam, stampante, carta, sfondo, scritta, data, logo e colori
(naturale, vivace, morbido, bianco e nero). I fogli possono andare anche nella
cartella Download e nei file in comune, da dove li prendono i telefoni
autorizzati. La parte chiara dell'inquadratura è quella che finisce in stampa.
Si esce con Esc.

**Fondale e cornice**: con un telo verde o blu dietro alle persone si mette al suo
posto un'immagine tua, che si vede già mentre ci si mette in posa. La cornice è un
PNG trasparente sopra al foglio, o sopra ogni striscia: se ha altre proporzioni gli
angoli non si deformano. **GIF animata**: qualche fotogramma prima di ogni scatto,
salvata e scaricata insieme alle foto.

Con «Alla fine mostra un QR» chi è in posa inquadra il codice e si scarica
foglio e singole foto sul telefono, collegato alla stessa rete. Ogni giro di
scatti ha il suo collegamento, che nessun altro può indovinare e che si cancella
dopo un giorno; in **Clienti con il telefono** si possono togliere anche subito.

Per avere le due strisce già separate, sulle DNP e simili si accende il taglio
a metà («2 inch cut») nelle preferenze del driver.

## Scatto in studio

![Scatto in studio: foto grande, istogramma e scelte](img/pc-scatto.png)

La reflex o la mirrorless resta collegata al server con il cavo; si scatta con il
suo pulsante e **la foto compare subito grande sullo schermo** di uno o più PC.
Dalla scheda della fotocamera → **Scatto in studio**.

- Istogramma, zone bruciate segnate in rosso e nere in blu, griglia, clic per
  ingrandire al 100%.
- **Stella** (tasto S) sulle foto buone, poi **Stampa le scelte**: si apre
  l'impaginazione, fototessere comprese. **A un cliente…** gliele fa vedere e
  scegliere sul telefono con un QR.
- **Salva tutte in una cartella**: ogni nuovo scatto finisce da solo su quel PC.
- Si scatta anche dal PC (barra spaziatrice) e si cambiano ISO, tempo, diaframma
  e bilanciamento del bianco, se la fotocamera lo permette.
- Negativo e JPEG dello stesso scatto contano come una foto sola.

**Il cliente guarda su un tablet**: sul tablet autorizzato, **Guarda → Foto in
studio**. Ogni scatto compare da solo a tutto schermo; il cliente scorre con il
dito e mette il **cuore** a quelle che vuole. I cuori sono le stelle sul PC, da
stampare con un clic.

Con la fotocamera collegata al server serve `gphoto2` (`sudo apt install gphoto2`,
su Linux e Mac). Le foto restano anche sulla scheda della
macchina, se lei le salva lì; sul server si tengono al massimo sette giorni.

**Con Windows, o con qualsiasi fotocamera**: da **Strumenti → Scatto in studio**
scegli **Una cartella di questo PC**, quella in cui salva il
programma della fotocamera (NX Tether, EOS Utility, Imaging Edge) o l'invio
Wi‑Fi. Ogni foto nuova compare da sola, con gli stessi strumenti.

## Clienti con il telefono

![Pagina «Clienti»: ordini divisi per cliente](img/pc-clienti.png)

In **Strumenti → Clienti con il telefono**. Il cliente inquadra un
QR con la fotocamera: nessuna app, nessun abbinamento, pagina nella sua lingua
(italiano, inglese, tedesco, francese, spagnolo, portoghese, olandese,
polacco).

- **Ricevi foto**: il cliente sceglie le foto (anche tante insieme, e PDF),
  scrive nome e richieste, preme «Ho finito». Al PC che ha creato il QR arriva
  un avviso; le foto sono divise per cliente, con **Stampa…** e **Scarica**. Se
  il Wi‑Fi cade un momento, l'invio riprende da dove era.
- **Ordine**: scrivi i formati, uno per riga, anche con il prezzo («10×15 = 0,30»).
  Il cliente sceglie formato e copie, per tutte o foto per foto, e vede il totale
  da pagare al banco (LanUSB non incassa niente). Sul PC l'ordine è diviso per
  formato: **Stampa…** apre la stampa con le copie già impostate. Se tra i tuoi
  formati salvati ce n'è uno con lo stesso nome, imposta anche carta e
  impaginazione.
- **Numero e «Pronto»**: ogni ordine ha un numero di tre cifre a caso, uguale sul
  telefono e sul PC. Due ordini non hanno mai lo stesso numero: torna libero dopo
  48 ore. Quando premi **Pronto**, la pagina del cliente dice che può ritirare.
- **Cartello**: un PDF A4 da mettere sul banco, con il QR della pagina e, se vuoi,
  quello per entrare nel Wi‑Fi.
- **Modifica…**: titolo, formati, prezzi, scritta e permesso di scaricare si
  cambiano anche dopo: il codice resta lo stesso e chi ha già la pagina aperta
  vede le novità da solo. Gli ordini già mandati tengono il prezzo che avevano.
- **Foto troppo piccole**: se una foto ha pochissimi punti per il formato scelto, il
  cliente lo legge prima di mandarla e tu la vedi segnata nell'ordine.

**Il cartello stampato resta valido.** Il codice di un cartello senza scadenza non
cambia mai, nemmeno dopo un aggiornamento o un ripristino dal backup. Lo rendono
inutile solo due cose: eliminare quel cartello, oppure il server che cambia
indirizzo di rete. Per la seconda, nel router si riserva al server sempre lo stesso
indirizzo; LanUSB ricorda l'indirizzo stampato e avvisa se è cambiato.

**Clienti senza il tuo Wi‑Fi.** Con un indirizzo pubblico il QR funziona anche con i
dati del telefono, in HTTPS. Si imposta in «Clienti senza il tuo Wi‑Fi», è spento di
serie e serve un servizio esterno sul server: **Cloudflare Tunnel** (con un dominio
tuo) o **Tailscale Funnel** (per un negozio il piano gratuito non è previsto). Da
fuori si raggiunge solo la pagina dei clienti: dispositivi, file e impostazioni no.

**Wi‑Fi per i clienti** (dalla 0.4.9). Il server accende una rete sua con la scheda
Wi‑Fi interna o con una chiavetta Wi‑Fi USB, così il cliente non entra in quella del
negozio. In «Wi‑Fi per i clienti» scegli nome, password e quale cartello si apre, poi
stampi il **cartello con i due QR**: uno fa entrare nella rete, l'altro apre la pagina.

- Di solito la pagina si apre da sola appena il telefono entra. In quella finestrina
  qualche telefono non lascia scegliere le foto: la pagina spiega come passare al
  browser.
- Da quella rete si raggiunge **solo la pagina dei clienti**: niente internet, niente
  dispositivi, niente impostazioni di LanUSB.
- **Windows** non permette reti senza password: la mette da solo il QR, il cliente non
  la scrive. La scheda la sceglie Windows; se ce ne sono due e prende quella
  sbagliata, disattiva l'altra.
- **Debian e Linux**: rete anche **senza password** e scelta della scheda. Servono
  NetworkManager, `dnsmasq-base` e `nftables` (o `iptables`).
- Una scheda che collega già il server a internet può rallentare o cadere: meglio il
  server con il cavo, o una chiavetta Wi‑Fi in più.
- Se Windows non riesce ad accenderla, puoi accendere tu l'«Hotspot mobile» di Windows
  con lo stesso nome e la stessa password: LanUSB lo riconosce, ma in quel caso i
  telefoni possono arrivare anche a internet.
- Non disponibile su Mac.

Regole: senza l'indirizzo pubblico il telefono deve stare sulla rete del server;
apre solo chi ha il QR;
ogni cliente vede solo le sue cose e non può entrare nel resto di LanUSB; si
accettano solo foto, video e PDF, fino a 2 GB l'uno. Le foto ricevute si
cancellano da sole dopo i giorni che scegli (la pagina lo dice al cliente),
quelle consegnate alla scadenza del QR. Nella rete locale la pagina viaggia in HTTP, senza
cifratura, come quella dei telefoni sulla porta 7340: usa un Wi‑Fi protetto da
password. Le foto HEIC degli
iPhone diventano JPEG sul telefono quando il browser lo permette; le altre si
scaricano, ma dal browser non si stampano.

![Il telefono del cliente: scelta delle foto, ordine, numero, consegna](img/telefono-cliente.png)

Se il cliente può soltanto guardare, si può mettere una **scritta sopra le
anteprime** (per esempio il nome del negozio): la aggiunge il server, quindi non si
toglie dal telefono, e in cambio le foto si vedono anche a tutto schermo. Gli
originali restano puliti e non escono finché non lo si permette. Se il cliente non può
scaricare, sopra ogni foto ci sono anche il suo nome e il numero dell'ordine, e la
pagina si sfoca quando la lascia. Una pagina web non può vietare gli screenshot:
questo serve a renderli inutili, non impossibili.

**Schermo dei numeri**: su un monitor al banco, a tutto schermo, i numeri degli ordini
in preparazione e quelli pronti da ritirare, senza nomi, con un suono quando ne arriva
uno. Sotto c'è il QR per mandare le foto. Si chiude con Esc.

## LanChoice

![LanChoice: gli eventi, le cartelle e le scelte dei clienti](img/pc-lanchoice.png)

Dalla 0.4.15, in **Strumenti → LanChoice**. È tutto quello che va dal server verso i
clienti: le tue foto, evento per evento, da scegliere sui tablet dello studio. Le foto che
i clienti mandano a te restano in [Clienti con il telefono](#clienti-con-il-telefono).

1. **Una volta sola**: premi **Aggiungi un tablet…** e inquadra il QR con l'iPad (o un
   tablet Android). Per averlo a tutto schermo, su iPad tocca Condividi → «Aggiungi alla
   schermata Home». In attesa mostra il nome del negozio; toccando il nome del tablet, in
   basso, si leggono i passaggi per tenerlo acceso e non far uscire il cliente (Accesso
   guidato).
2. **Nuovo evento…**: scegli la cartella delle foto e di chi sono, poi nome, giorno,
   formati e prezzi.
3. **Manda al tablet…**: scegli il cliente e il tablet. Si apre da solo.

### Le foto restano dove sono

LanChoice **legge le foto dalla loro cartella, senza copiarle**: un NAS, un altro PC
(`\\NAS\Foto`), un'unità di rete o un disco del server. Non le sposta e non le modifica.

- **Cartelle…** (dal PC server) dice a LanUSB dove cercare. Per una cartella di rete servono
  quasi sempre **nome utente e password** del NAS o del PC: il server LanUSB lavora anche
  senza nessuno collegato a Windows, quindi non usa il tuo accesso. Basta un utente di sola
  lettura. La password resta sul server, in un file leggibile solo agli amministratori; entra
  però nel backup della configurazione, che va tenuto da parte come una chiave.
- **Una cartella per ogni cliente e una uguale per tutti**: scegliendo la cartella
  dell'evento, per ogni sottocartella dici se è *uguale per tutti* («Chiesa»), *di un solo
  cliente* o *ha dentro una cartella per cliente* («Individuali»). Ognuno vede la sua e
  quelle uguali per tutti, mai quelle degli altri.
- Foto e cartelle aggiunte dopo **compaiono da sole**. Accanto a un RAW con il suo JPEG si
  vede una foto sola.
- Sul server stanno solo le **anteprime**, piccole, fino allo spazio che decidi (500 MB di
  partenza): si rifanno da sole e le più vecchie si cancellano.
- **NAS spento?** Le scelte già fatte sono al sicuro sul server; le foto tornano da sole
  quando la cartella risponde. Per **Scarica** e **Stampa…** l'originale deve esserci. Non
  rinominare foto e cartelle mentre un cliente sceglie: le scelte vanno per nome.
- Se preferisci, in «Nuovo evento…» puoi ancora **copiare le foto** da questo PC.
- **Linux**: per le cartelle Windows serve `cifs-utils` (con il .deb arriva da solo).
  **Mac**: collega prima la cartella nel Finder, poi scrivi `/Volumes/` e il nome.

### Gli eventi durano quanto vuoi

- **Senza scadenza** di partenza: restano anche per anni. Se la vuoi, si mette in
  **Modifica…**.
- **Cerca** per nome dell'evento o del cliente; ordina per data, per nome, per ultimi creati
  o **nel tuo ordine**, trascinandoli (o con le frecce ↑ e ↓).
- **Disattiva** mette da parte un evento senza perdere niente: non si apre sui tablet e lo
  ritrovi in «Disattivati». **Attiva** lo rimette com'era.
- **Elimina** toglie l'evento e le scelte, mai le foto nelle tue cartelle.

### Le tue foto non escono dal negozio

Dal telefono di un cliente l'evento non si apre, e gli originali non si scaricano in nessun
caso: il server li rifiuta. I file comprati glieli dai tu, con **Scarica** accanto alla sua
scelta. Se per un lavoro vuoi comunque farle vedere sul telefono, spunta «Può guardarle
anche dal suo telefono»: lì uno screenshot non si può impedire.

### La scelta sul tablet

![La scelta delle foto su un iPad](img/tablet-scelta.png)

**L'ordine e i gruppi li decidi tu** (dalla 0.4.14). Sotto le foto dell'evento premi
**Ordina e dividi…**, per quelle uguali per tutti o per quelle di un cliente:

- **Trascina** una foto dove vuoi. Un clic la seleziona, con Maiusc ne prendi una fila, e
  le sposti tutte insieme; si può fare anche con ← e → o con «Sposta in…».
- **Per nome**, **per ora di scatto** (anche con due macchine, se hanno l'orologio
  giusto) o **al contrario**. «Annulla l'ultima» torna indietro.
- **Nuovo gruppo**: seleziona le foto, premilo e scrivi il nome («Chiesa»,
  «Ristorante»). I gruppi si spostano su e giù; **Sciogli** toglie il gruppo, non le foto.
- **Dividi dove c'è una pausa di…** 5, 15, 30 o 60 minuti: fa i gruppi da solo, con
  l'orario come nome, da cambiare se vuoi.

Ogni sottocartella è già un gruppo. L'ordine lo ricorda LanUSB: nella tua cartella non cambia niente.

Il cliente trova le foto in quell'ordine, con il titolo dei gruppi, sul tablet e sul
telefono; lo segue anche il riepilogo, e lo ZIP ha una cartella per gruppo. Puoi cambiare
idea mentre sta scegliendo: il tablet si aggiorna e le sue scelte restano. Le foto aggiunte
dopo, una per una, finiscono in fondo.

Il cliente guarda ogni foto a tutto schermo e risponde **Sì**, **Forse** o **No**:
si passa da soli alla prossima. Ingrandisce con due dita o due tocchi, **confronta**
due foto affiancate con lo stesso ingrandimento, aggiunge **copie** in più formati e
una **nota** sulla singola foto. In basso vede quante ne ha scelte e quanto spende. Alla
fine rivede tutto, lascia i contatti, conferma e riceve il numero.

Dalla 0.4.13, sotto ogni foto:

- **Bianco e nero**: un tocco e la vede com'è, un altro e torna a colori.
- **Ritaglia**: sposta il riquadro e tira gli angoli per farti capire l'inquadratura che
  vuole. Sceglie **orizzontale** o **verticale**; le proporzioni restano sempre quelle
  della foto. L'originale non si tocca: sul PC vedi la foto come la vuole lui, la stampi
  già così, e in **Scarica** trovi gli originali più una cartella «come le vuole il
  cliente». Accanto c'è il link all'originale.

- **Dal PC la vedi crescere**: quante ne ha scelte, quante in forse, il conto. Alla
  conferma arriva l'avviso.
- **Più famiglie, lo stesso evento**: ogni invio è una scelta a parte sulle stesse foto.
- **Più persone, lo stesso ordine** (dalla 0.4.13): in «Manda al tablet…» spunta un
  tablet per ognuno. Papà, mamma e figlia scelgono insieme: ogni tablet manda solo le
  foto che tocca e vede in un paio di secondi quelle degli altri. Sulla stessa foto vale
  l'ultimo tocco. La conferma di uno chiude l'ordine per tutti, e prima lo chiede.
- **Foto già sul tablet** (dalla 0.4.16): appena mandi il lavoro, il tablet carica da solo
  tutte le anteprime e poi tutte le foto a tutto schermo, mentre il cliente sta già
  scegliendo. Dopo si sfogliano senza attese, anche se il Wi‑Fi cade. Dal PC vedi «carica
  le foto, 45%» e poi «foto già sul tablet». Quelle uguali per tutti restano pronte anche
  per il cliente dopo, per la giornata.
- **Non si perde niente**: la scelta si salva sul server a ogni tocco. Se il tablet si
  spegne riparte da lì; con **Riprendi sul tablet** il cliente finisce un altro giorno.
- **Torna libero da solo** un minuto dopo la conferma, senza le foto del cliente di
  prima. Lo liberi tu con **Libera**, o tenendo premuto due secondi il logo in alto.
- La scritta sopra le foto, se il lavoro ne ha una, si può togliere solo per il tablet.
  Meglio lasciarla: resta anche se qualcuno fotografa lo schermo.
- Al tablet arrivano copie ridotte, mai l'originale. Per bloccare anche gli screenshot su
  iPad usa l'**Accesso guidato** e, nelle sue opzioni, spegni il tasto laterale e quelli del
  volume. Sui tablet Android dipende dal modello.
- Il tablet deve stare sul Wi‑Fi del negozio: da fuori, e dal Wi‑Fi dei clienti, questa
  pagina non si apre. Un tablet perso si toglie con **Togli** e non vede più niente.

### Listini, dati del cliente e riepilogo stampato

Dalla 0.4.13, in alto nella pagina:

- **Foto comprese**: per un servizio con un numero di foto («40 comprese, 5 € ognuna in
  più») il cliente vede quante ne ha scelte e il costo di quelle in più.
- **Listini…**: scrivi i tuoi, oppure **Carica da Excel…** (.xlsx o .csv). Nel file c'è un
  foglio per listino, con il formato in una colonna e il prezzo in un'altra; le righe
  «Foto comprese» e «Foto in più» dicono quante ne include il servizio. Prima di salvare
  vedi che cosa ha capito. **Scarica un esempio Excel** dà un file già pronto da riempire.
- **Insieme costano meno**: due prodotti sulla stessa foto con un prezzo loro. La stampa
  15×20 costa 5 €, il file digitale 5 €, tutti e due 7 €: lo dici come **prezzo insieme**
  (7), come **sconto** (3) o come **quanto costa il secondo** quando si aggiunge (2). Il
  primo può essere «Qualsiasi altro»: il file aggiunto a una stampa qualunque. Il conto è
  foto per foto: la stampa di una e il file di un'altra restano a prezzo pieno. In Excel
  è una riga «15×20 + File digitale» con 7,00; anche «-3,00» e «+2,00» vanno bene.
- Un formato che si chiama «file» o «digitale» conta una volta sola per foto e, al posto
  di **Stampa…**, ha **Scarica**.
- Un listino riempie un lavoro nuovo, o vale **per un solo cliente**: lo scegli in «Manda
  al tablet…» o in **Dati del cliente…**, e il conto cambia subito. Il cliente tiene una
  copia dei prezzi: modificare il listino dopo non cambia gli ordini già presi.
- **Dati del cliente…**: nome, telefono, e‑mail e indirizzo li scrivi tu, o li scrive lui
  alla fine. Telefono ed e‑mail non sono obbligatori.
- **Riepilogo…**: un PDF con numero d'ordine, contatti, miniatura e **numero di file di
  ogni foto**, formati, copie, bianco e nero, ritagli, note e totale. Ce n'è una copia per
  te, con l'elenco dei file da cercare e lo spazio per la firma, e una per il cliente
  nella sua lingua. È un promemoria, non un documento fiscale.
- **Riepilogo stampato…**: qui metti l'intestazione del negozio e, se vuoi, la stampante
  del server su cui le due copie **si stampano da sole** alla conferma.

**Quando si vedono i prezzi** lo scegli per ogni lavoro: *solo alla fine* (di base per le
foto da guardare: il cliente sceglie con calma e vede il conto intero prima di
confermare), *sempre*, o *mai* (il totale glielo dici tu; i prezzi non arrivano nemmeno
al suo tablet, e nella sua copia del riepilogo non ci sono). Che una foto sia «in più»
rispetto a quelle comprese si vede comunque.

**Foto scelte e poi tolte.** Sotto la scelta di ogni cliente vedi quelle che aveva preso e
poi tolto, in che formato, da quale tablet e quando: a volte basta parlarne. Il cliente non
ha questo elenco davanti, ma nelle note sui suoi dati legge che il negozio lo vede.

Anche chi sceglie dal proprio telefono può lasciare i contatti e aprire il PDF. Bianco e
nero e ritaglio per ora sono solo sui tablet del negozio.

**Dati dei clienti.** Nome, contatti, scelte e copie delle foto stanno solo sul server
LanUSB del negozio, e non entrano nei backup. Si cancellano con **Elimina**, oppure da soli
alla scadenza del lavoro o dopo i giorni scelti per le foto ricevute. Il cliente legge
come li usi sotto i suoi dati; il testo lo cambi in «Riepilogo stampato…». Gli obblighi di
legge restano del negozio: se tieni i dati per altro, scrivilo lì.

## Etichette

![Etichette su foglio A4, da una tabella](img/pc-etichette.png)

In **Strumenti → Etichette**: testo, **QR**, **Code 128** ed **EAN-13/EAN-8**, una per
volta su una stampante di etichette o su fogli A4 adesivi (24, 21, 14 o 65 per
foglio, anche partendo da un foglio già iniziato).

- **Da una tabella**: si incolla da Excel o si trascina un CSV. La prima riga dà
  i nomi, che si usano tra graffe: `{nome}`, `{prezzo}`, `{codice}`. Una colonna
  «copie» dice quante stamparne di ognuna.
- **Numerate**: `{n}` è il numero, `{n:4}` lo scrive con quattro cifre (0001).

Le barre cadono sempre su punti interi della stampante; un codice non valido o
troppo lungo per l'etichetta viene segnalato prima di stampare. «Salva in PDF»
dà un file con le misure esatte.

## Scanner

La finestra **Scansione** ha profili pronti (documento, foto, pellicola…),
l'anteprima con il ritaglio trascinabile, il riconoscimento dell'originale sul
piano e, per i documenti, un **PDF di più pagine** da ordinare, ruotare e
ripulire prima di salvarlo.

## Webcam

In **Guarda live**:

- ingrandimento, rotazione, specchio, fermo immagine, griglie, confronto con
  una foto, note disegnate sopra, aiuto per la messa a fuoco, finestrella in
  primo piano;
- **webcam virtuale inquadrata**: ingrandisci e sposta, e Zoom, Teams o OBS
  vedono la stessa inquadratura; «pausa» lascia agli altri l'ultima immagine;
- **time-lapse sul server**: un'immagine ogni tot secondi;
- **solo i movimenti**: il server scrive da 2 secondi prima a 5 dopo ogni
  movimento e avvisa con una notifica. Serve una webcam che manda immagini
  MJPEG, cioè quasi tutte. Se nell'inquadratura passano altre persone, avvisale.

**Strumenti → Regia** mostra tutte le webcam del server insieme.

## Dischi e schede

![Galleria delle foto di una scheda](img/pc-galleria.png)

- **Galleria**: la pagina di un disco condiviso mostra le foto in anteprima
  (anche i RAW, usando l'immagine che contengono); da lì si stampano
  direttamente.
- **Importa foto…**: copia foto e video di una scheda in cartelle per giorno,
  senza doppioni, anche da sola appena la scheda viene inserita, con rimozione
  sicura alla fine. Dalla scheda non cancella mai niente.
- **Copia di sicurezza**: tiene una copia delle cartelle scelte su un disco del
  server. Un file modificato o cancellato resta nelle versioni precedenti per
  il tempo scelto.

![Prova del disco: velocità di scrittura e lettura](img/pc-disco.png)

**Prova il disco** (nella pagina del disco) misura la velocità vera di
chiavette e schede, in scrittura e in lettura, e dice se bastano per il video
4K. Provando tutto lo spazio libero scopre le **chiavette false**, che dichiarano
più di quello che tengono, e quelle che si stanno rovinando. Scrive solo nello
spazio libero e alla fine cancella i suoi file; se la chiavetta serve ad altro
(USB fisico, rimozione sicura) la prova si ferma da sola.

## Tra i PC

**Invia a un PC** e **Appunti condivisi** sono nella pagina **Condivisi**; il mouse
unico ha la sua pagina in **Strumenti**.

**Invia a un PC**: file, foto, testi e link arrivano nella cartella
Download → LanUSB dell'altro PC con una notifica. Se è spento li trova quando
si riaccende, entro 7 giorni. In Windows c'è anche «Invia a → LanUSB».

![Appunti condivisi: con chi e cosa è appena passato](img/pc-appunti.png)

**Appunti condivisi**: quello che copi su un PC si incolla sugli altri, subito:
testo, testo formattato, immagini, file e cartelle. Va acceso su ogni PC, che
sceglie con chi condividere; passa solo tra chi si è scelto a vicenda, cifrato,
e il server non salva niente. Le password copiate da un gestore di password non
partono, se il programma le segnala come riservate.

![Un mouse e una tastiera per più PC: chi sta da che parte](img/pc-mouse.png)

**Un mouse e una tastiera per più PC** (in **Strumenti**): spingi il puntatore contro il bordo
dello schermo e continui sul PC accanto.

- Sul PC con il mouse accendi la voce e scegli chi gli sta a destra, a
  sinistra, sopra o sotto.
- Sull'altro PC accendi la stessa voce e scegli chi lo può comandare. Senza
  questo permesso non succede niente.
- **Ctrl+Alt+Home** riporta sempre mouse e tastiera al loro PC.
- Se tra chi può comandarlo scegli un **telefono**, nella sua pagina compare
  «Comanda»: diventa tavoletta, tastiera, telecomando per le presentazioni e, su
  Android, lettore di codici a barre ([come](TELEFONI.md#dalla-044)).

Funziona su Windows e su Linux con X11; non con Wayland, né su Mac. Windows non
lascia comandare la schermata di accesso, le richieste di amministratore e le
finestre dei programmi aperti come amministratore.

### Programmi sul telefono

Dalla 0.4.9, in **Strumenti** su qualunque PC, server o client: accendi la voce,
tocca i programmi aperti da mostrare e i telefoni e i tablet autorizzati li vedono
dal vivo in **Guarda → Programmi**.

- Parte **solo la finestra** dei programmi scelti: mai il desktop né le altre
  finestre. Su Windows si vede intera anche se un altro programma le sta davanti;
  su Linux la parte coperta può restare nera.
- Dal telefono si guarda e basta: non esiste un modo per cliccare o scrivere.
- La cattura parte quando qualcuno guarda e si ferma da sola una decina di secondi
  dopo; sul PC si legge quali programmi sono guardati in quel momento.
- Un programma **ridotto a icona** non si disegna: il telefono resta sull'ultima
  immagine, o lo dice se si apre in quel momento. Lascialo aperto, anche dietro ad
  altre finestre.
- I client non ancora aggiornati e i Mac non possono trasmettere.
- Le immagini passano dal server cifrate e non vengono salvate.

## Porte seriali

![Console seriale con il grafico dei valori](img/pc-seriale.png)

Arduino, ESP32, bilance, strumenti di misura, stampanti 3D: la porta può restare
sul server e la vedono **più PC insieme**, senza installare driver. Dalla scheda
del dispositivo → **Console seriale**.

- **Testo** dal vivo, con l'ora di ogni riga o in esadecimale.
- **Grafico** dei numeri che arrivano: basta che la scheda scriva `temp:22.5
  umid:48`, oppure numeri separati da virgole o spazi. Si nasconde una linea con
  un clic e si salvano i valori in una tabella.
- **Comandi** con la freccia su per quelli di prima, e pulsanti rapidi tuoi per
  ogni dispositivo. Si vede quale PC ha scritto cosa.
- Tutte le velocità, anche 250000 e quelle fuori elenco, e **Riavvia la scheda**.
- Da terminale: `lanusb serial CH340 --baud 9600`.

**Attenzione**: aprire la porta riavvia molte schede. Non farlo durante una
stampa 3D. Per i programmi (Arduino IDE, PrusaSlicer, LightBurn) serve invece
**Usa in USB fisico**: la porta passa a quel PC e la console condivisa si chiude.

## Prove e diagnosi

- **Prova della rete**: ritardo, stabilità e velocità verso il server, con un
  consiglio su cosa ci si può fare.
- **Accensione a distanza** (Wake on LAN) dei PC abbinati e del server.
- **Riavvia dispositivo**: come staccare e riattaccare il cavo, senza alzarsi.
  Non si può mentre qualcuno lo usa.
- **Statistiche**: quanto e da chi è usato ogni dispositivo. Con «Costo delle
  stampe…» si scrive quanto costa una stampa su ogni stampante e si vede la spesa
  per giorno, per dispositivo e per PC.
- **Avvisami**: se un dispositivo è occupato o scollegato, una notifica quando si può
  usare, senza mettersi in coda. Vale una volta sola, per un giorno.
- **Gruppi, note e orari**: nelle impostazioni di un dispositivo si scrive il gruppo
  («Sala pose», «Banco»), una nota che vedono tutti («Carta lucida nel cassetto») e,
  se serve, i giorni e le ore in cui è condiviso. Fuori orario i client lo vedono ma
  non lo possono prendere (chi lo sta già usando finisce con calma); il server sì, sempre.
- **Riconosciuti da soli** anche tastiere MIDI, tavolette grafiche, Stream Deck,
  lettori di codici, gruppi di continuità e chiavette Zigbee, Z-Wave e SDR, con il
  consiglio su come usarli. Non vengono tolti per inattività.
- Prove per microfoni e controller dalla loro scheda.
- **Prova tastiera, mouse e lettore** (Strumenti): quanti tasti insieme
  riconosce la tastiera, quante volte al secondo arriva davvero il mouse,
  pulsanti che fanno doppio clic da soli, e per i lettori di codici a barre
  cosa leggono, se mandano Invio alla fine e se la cifra di controllo torna.
- **Quando collegarlo da solo**: a ogni accesso, a certe ore o quando si apre
  un programma.

## Avvisi ad altri programmi

Dalla pagina **Server** si scelgono gli avvenimenti (stampa finita, stampante
che chiede attenzione, dispositivo preso o lasciato, movimento davanti a una
webcam…) e un indirizzo da chiamare: Home Assistant, ntfy, Discord, Slack,
Telegram o un programma tuo.

## Riga di comando

```
lanusb send BANCO-1 foto.jpg            manda un file a un PC
lanusb send BANCO-1 --text "pronto"     manda un testo
lanusb clipboard on --with BANCO-1      appunti condivisi
lanusb nettest                          prova della rete
lanusb wake BANCO-1                     accende un PC
lanusb import scheda --eject            importa le foto e toglie la scheda
lanusb disk-test SanDisk --all          velocità e capacità vera di una chiavetta
lanusb reprint                          elenca le ultime stampe
lanusb reprint sposi --copies 2         ne ristampa una
lanusb restart webcam                   riavvia un dispositivo
lanusb serial CH340 --baud 9600         console seriale
```

`lanusb COMANDO --help` spiega tutte le opzioni.
