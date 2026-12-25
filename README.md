# LanUSB: condivisione di dispositivi USB in rete locale (USB over LAN)

![LanUSB: webcam, scanner, stampante e chiavetta collegati a un server e usati da tre PC della rete](docs/img/copertina.png)

**LanUSB** condivide i dispositivi USB di un PC con gli altri computer della
rete locale: stampanti fotografiche (DNP, Epson SureLab SL-D800), scanner,
webcam, fotocamere, chiavette e dischi USB, microfoni, chiavi di licenza.
Server e client per Windows 10/11 e Debian 13, client per Mac (server su
Mac in prova: solo AutoShare), con passaggio
automatico tra client e uso contemporaneo dove il tipo di dispositivo lo
consente.

**[Scarica l'ultima versione](https://github.com/TheTartalex/USB_SHARE_ON_LAN/releases/latest)**
(installer per Windows, pacchetti Debian e Raspberry Pi, pacchetto Mac) ·
[Come si installa](docs/INSTALLAZIONE.md)

> **In English.** LanUSB shares USB devices over the local network (USB over
> IP, USB over Ethernet, USB over network) between Windows, Debian Linux,
> Raspberry Pi and Mac (client). A device can be attached to one Windows or
> Linux client as a real USB device (USB/IP, with automatic hand-over) or
> used by several clients at once: DNP and Epson photo printers, network scanners, live webcams and
> virtual webcam, cameras, USB drives. The program is in English on
> non-Italian systems.
> [Download the latest release](https://github.com/TheTartalex/USB_SHARE_ON_LAN/releases/latest).

## A cosa serve

- Usare da un altro PC una **stampante USB** collegata al server, con coda di
  stampa comune e stampa automatica da una cartella (hot folder).
- **Scanner USB in rete** per più computer, anche con il programma del
  produttore aperto a distanza.
- **Webcam USB in rete**: vista dal vivo, registrazione, webcam virtuale per
  Zoom, Teams e OBS.
- Collegare un dispositivo USB a distanza **come se fosse inserito nel PC**
  (USB/IP, su Windows e Linux), comprese le chiavi di licenza USB.
- Condividere **chiavette e dischi USB** come unità di rete.

## Documentazione

- [Architettura](docs/ARCHITETTURA.md)
- [Piano di avanzamento, verifiche e test](docs/PIANO.md)
- [Le funzioni, una per una](docs/FUNZIONI.md)
- [AutoShare per tipo di dispositivo](docs/AUTOSHARE.md)
- [App remota: programmi del produttore aperti dai client](docs/APP-REMOTA.md)
- [Riconoscimento automatico di dispositivi e programmi](docs/RICONOSCIMENTO.md)
- [Installazione, disinstallazione e aggiornamenti automatici](docs/INSTALLAZIONE.md)
- [Rete: ricerca dei server, identità dei PC, abbinamento e approvazione](docs/RETE.md)
- [Gaming: controller, volanti, VR e streaming di giochi](docs/GAMING.md)
- [Stampanti 3D, laser e CNC](docs/STAMPANTI_3D_LASER.md)
- [Homelab: installazione in una riga, Docker, API di automazione e MCP](docs/HOMELAB.md)
- [Telefoni e tablet: pagina web con file condivisi, webcam e microfono del telefono](docs/TELEFONI.md)
- [Pacchetto dei log di tutti i PC e invio automatico](docs/LOG.md)
- [Licenze dei componenti e permessi](docs/LICENZE.md)

Il server sceglie solo se un dispositivo è **condiviso**; ogni client
sceglie come usarlo: **USB fisico** (un client alla volta, passaggio
automatico) o **AutoShare** (più client insieme). Quando nessuno lo usa in
USB fisico il dispositivo resta sul server, disponibile a tutti.

Stato: servizio, riga di comando, **interfaccia grafica** (`lanusb gui`,
collegamento «LanUSB»), installer/disinstallatori e aggiornamenti automatici
pronti. Funzionano: USB fisico con passaggio automatico, ricerca dei
server e abbinamento con approvazione, AutoShare con coda di scansioni e
stampe, webcam condivisa (video MJPEG a più client), **App remota dal
vivo** (finestra del programma sul client, con mouse e tastiera; una
client alla volta comanda). Dalla 0.3.9: multifunzione (stampa e
scansione insieme), scanner di rete standard (eSCL) per tutti gli scanner
AutoShare, livelli di inchiostro e nastro con avvisi, fotocamere (foto,
scatto, mirino dal vivo, impostazioni), trasferimenti riprendibili e
compressi, meno memoria e CPU sul server. Provato con dispositivi simulati e, per la
cattura delle finestre, su X11 vero; le parti solo Windows sono compilate e
controllate ma vanno provate su un PC Windows. Cosa manca: vedi
`docs/PIANO.md`.

## Novità della 0.4

- **Telefoni e tablet** ([TELEFONI.md](docs/TELEFONI.md)): una pagina web del
  server, solo in rete locale, aperta dal browser del telefono. Il telefono
  chiede l'accesso e il server lo accetta (anche come ospite a tempo).
  Poi può scambiare file grandi con il server e i PC, guardare webcam e
  ascoltare microfoni del server, e mandare fotocamera e microfono, che
  diventano una webcam e un microfono virtuali per tutti i PC.
- **Chiavi di licenza hardware** (Sentinel e simili,
  [AUTOSHARE.md](docs/AUTOSHARE.md)): riconosciute da sole, solo in USB
  fisico, con prestito a un client alla volta.
- **Pagina «Condivisi»** nella finestra: la stessa cartella di file dei
  telefoni.
- **Installer più semplice**: scegliendo Client non si scrive più il nome del
  server; si sceglie dopo, dalla ricerca nella finestra.

**0.4.1** (correzioni): «Stampa con LanUSB» compare una sola volta nel menu
di Windows 11, con l'icona di LanUSB; le finestre dei programmi remoti e di
«Stampa immagini» non restano più ferme su «Collegamento al server…»: se il
server non si raggiunge mostrano il motivo e riprovano da sole.

**Prossima versione** (0.4.5, già nel codice), funzioni nuove, spiegate in
[FUNZIONI.md](docs/FUNZIONI.md):

- **Stampa**: fototessere, più foto per foglio, strisce, **calendari, collage e
  istantanee**, provini, poster,
  correzione automatica, logo; più foto insieme dal tasto destro; foglio di
  prova con righelli e correzione della misura.
- **Ristampa** delle ultime stampe con un clic, con le anteprime.
- **Scatto in studio**: la fotocamera collegata al server e ogni foto subito
  grande sullo schermo, e sul tablet del cliente che sceglie con un cuore.
- **Cabina foto**: webcam, conto alla rovescia, striscia e stampa, sfondo al posto
  del telo verde, cornice, GIF animata, e un QR per portarsi via le foto sul telefono.
- **Schermo dei numeri** per il monitor del banco: ordini in preparazione e pronti.
- **Gruppi, note e orari** dei dispositivi: ordinati per stanza, con un avviso per
  tutti e condivisi solo quando vuoi; e **Avvisami** quando uno occupato si libera.
- **Clienti con il telefono**: un QR sul banco e mandano le foto da stampare. Niente app.
- **LanChoice**: gli eventi con le tue foto, lette dal NAS o dal disco **senza copiarle**.
  Quelle della chiesa per tutti, le individuali solo per il loro cliente; senza scadenza,
  da cercare, riordinare e mettere da parte (dalla 0.4.15).
- **iPad del negozio**: mandi le foto della cerimonia al tablet, il cliente dice sì,
  forse o no, confronta e conferma; tu vedi la scelta e il conto (dalla 0.4.12). Prova
  il bianco e nero, ritaglia, scrive note; la famiglia sceglie insieme su più tablet.
  L'ordine e i gruppi («Chiesa», «Ristorante») li decidi tu.
- **Listini e riepilogo**: prezzi da Excel, anche diversi per ogni cliente, e un PDF con i
  numeri delle foto, formati, copie, contatti e totale, per te e per il cliente.
- **Console seriale** per Arduino, bilance e stampanti 3D, da più PC insieme,
  con il grafico dei valori.
- **Etichette** con QR e codici a barre, anche in serie da una tabella.
- **Appunti condivisi** tra i PC: testo, immagini, file e cartelle, subito.
- **Un mouse e una tastiera per più PC**, passando dal bordo dello schermo; anche
  il **telefono** può fare da mouse, tastiera, lettore di codici e scanner di
  documenti (foto del foglio, pagina raddrizzata, PDF).
- **Invio di file e testi** da un PC all'altro, anche se è spento.
- **Webcam**: strumenti nella live, inquadratura per la webcam virtuale,
  time-lapse, registrazione solo dei movimenti con avviso.
- **Scanner**: anteprima con ritaglio, profili, PDF di più pagine.
- **Dischi**: galleria con anteprime (anche RAW), importazione delle foto da una
  scheda, copie di sicurezza con le versioni precedenti, prova della velocità e
  della capacità vera (scopre le chiavette false).
- **Rete e dispositivi**: prova della rete, di tastiere, mouse, lettori di
  codici e controller, accensione a distanza, riavvio di un
  dispositivo, statistiche con il costo delle stampe, avvisi ad altri programmi, ricerca con Ctrl+K.

Nella stessa versione: **pacchetto dei log** di
tutti i PC in un solo ZIP, creato dal server o da un client e, se si vuole,
inviato da solo a un repository privato ([come](docs/LOG.md)); **Impostazioni
dei dispositivi anche dai client**, che aprono e cambiano quelle del server
([regole](docs/RETE.md#impostazioni-dei-dispositivi-dai-client-dalla-043));
scanner con **risoluzioni vere e più foto in una scansione**; stampanti in USB
fisico che restano collegate finché non si rilasciano; niente più indirizzo in
basso a sinistra passando sui collegamenti, su Windows. Grafica rifatta:
**modellini 3D** dei dispositivi senza foto, che girano al passaggio del mouse;
**tema chiaro, scuro o come Windows**, scelto PC per PC; pulsanti
animati; un'**apertura** che mostra i dispositivi collegarsi al server ed entra
nella finestra vera (solo alla prima apertura dopo l'accensione del PC o dopo
«Esci», non quando si richiama la finestra); impostazioni semplificate, con un pulsante «i» che spiega ogni voce;
filtro e attività recente nella pagina Dispositivi, elenco dei dispositivi nel
menu dell'icona, Diagnostica con le ultime 24 ore; installer e aggiornamenti
con la nuova grafica. **Rilascia** è arancione e chiede conferma solo se in
quel momento stanno passando dati. **Schermo virtuale** più affidabile su
Windows con più schede video, e una spiegazione chiara se non compare. Il
**server su Mac** elenca i dispositivi collegati e condivide stampanti,
scanner, webcam e dischi (niente USB fisico: macOS non lo permette).

**0.4.2** (code di stampa): in «Attività e code» si vede la coda di stampa
del server per ogni stampante, con i documenti mandati da tutte le postazioni
e il motivo per cui sono fermi (stampante spenta o scollegata, carta finita,
coda in pausa). Un documento bloccato si può eliminare da qualsiasi
postazione, anche se l'ha mandato un'altra; «Sblocca» riprende la coda,
rimanda in stampa i documenti fermi per un errore passato e toglie quelli
rimasti «in eliminazione». Quando la stampante torna collegata, i documenti
rimasti in errore ripartono da soli. Una stampa AutoShare ferma non blocca
più la coda per mezz'ora: si vede il motivo e si può annullare.
Su Debian «LanUSB» compare nell'elenco delle applicazioni e il ruolo
(client, server, entrambi) si cambia con `sudo dpkg-reconfigure lanusb`.
Webcam con server poco potente: in automatico si sceglie al massimo il Full
HD (non più le modalità da foto da 13 megapixel) e, se il server non riesce
a ridurre le immagini, manda quelle originali e le riduce il client (per
un'ora le visioni nuove partono già così).
PC usato solo come server (Debian): `sudo lanusb system server-only on`
spegne i servizi che non servono (aggiornamenti dei programmi in background,
firmware, modem, ricerca di stampanti in rete, indicizzazione dei file,
calendario del desktop); restano stampa, rete, Bluetooth, SSH e aggiornamenti
di sicurezza. Con `--no-desktop` dal prossimo avvio parte senza desktop.
`sudo lanusb system server-only off` rimette tutto com'era (anche la
disinstallazione lo fa); `lanusb system server-only` mostra cosa è spento.
Guarda live: **schermo intero** (pulsante o doppio clic) e **Registra**, che
chiede dove salvare. «Sul server (SSD interno)» registra le immagini
originali della webcam (file MKV, senza ricodifica, quindi senza carico sul
server); alla fine il file arriva da solo nella cartella Download del client
e resta nell'elenco «Registrazioni sul server» per scaricarlo di nuovo o
eliminarlo. La registrazione sul server continua anche chiudendo la
finestra e si ferma da sola se lo spazio libero scende sotto 1 GB.
Le registrazioni sul server si eliminano da sole dopo 30 giorni e, quando il
disco è pieno oltre il 50%, dalle più vecchie finché torna sotto (mai quelle
in corso o finite da meno di un'ora).
«Su questo PC» registra ciò che si vede (MP4, o WebM se il sistema non ha
l'H.264). Qualità: «Automatica» oppure una risoluzione scelta a mano, che
resta fissa anche se gli fps calano. «Immagine…» regola luminosità,
contrasto, saturazione, nitidezza, esposizione e messa a fuoco direttamente
sulla webcam (server Debian; le regolazioni restano salvate) e cambia la
modalità di cattura (per esempio più risoluzione a meno fps); con un server
Windows le regolazioni di luminosità, contrasto e saturazione si applicano
sull'immagine nel client. Qualità automatica: se mancano solo 1-2 fps tiene
la qualità più alta, scende solo dopo 3 secondi di rallentamento e, appena
la rete o il server tornano liberi, risale subito alla qualità di prima.
**USB fisico da un server Debian a un client Windows**: un dispositivo
rimasto in errore dopo una caduta del collegamento (il server rifiutava ogni
nuovo tentativo) viene rimesso a posto da solo; il client Windows non lascia
più in giro tentativi del driver che si accavallano ai suoi e aspetta fino a
5 secondi che il dispositivo compaia; il risparmio energetico USB resta
spento anche quando il dispositivo si riavvia. Nel log del server ci sono la
velocità USB del dispositivo e, alla caduta, i messaggi del kernel («dal
kernel: …»). Una webcam USB 3 che manda immagini non compresse può superare
da sola la rete gigabit: in USB fisico conviene una porta o un cavo USB 2.
**Stampa automatica da una cartella**: per ogni stampante AutoShare si
sceglie una cartella del client («Stampa automatica…»), con copie e preset.
Le foto lasciate lì si stampano da sole, in ordine, e passano in «Stampate»;
quelle rifiutate o fallite in «Non stampate». Si accende solo su una cartella
senza foto; con il server spento le foto aspettano.
**Registro del client**: tutte le operazioni fatte dal client e gli errori,
con il motivo, per le ultime 72 ore («Diagnostica» → «Registro del client»;
file in `logs` nella cartella dati dell'utente).
Stampanti DNP e Citizen su un server Debian: se manca il driver, la
diagnostica propone di installare Gutenprint.

![Pagina per telefoni: file condivisi, webcam del server, fotocamera del telefono](docs/img/telefoni.png)

## Schermate

Con dispositivi, PC e reti di esempio.

| Dispositivi | Tema scuro |
|---|---|
| ![Dispositivi](docs/img/pc-dispositivi.png) | ![Tema scuro](docs/img/pc-notte.png) |
| **Strumenti** | **Scatto in studio** |
| ![Strumenti](docs/img/pc-strumenti.png) | ![Scatto in studio](docs/img/pc-scatto.png) |
| **Cabina foto** | **Clienti con il telefono** |
| ![Cabina foto](docs/img/pc-cabina.png) | ![Clienti con il telefono](docs/img/pc-clienti.png) |
| **LanChoice** | **La scelta su un iPad** |
| ![LanChoice](docs/img/pc-lanchoice.png) | ![La scelta su un iPad](docs/img/tablet-scelta.png) |
| **Stampa foto** | **Etichette** |
| ![Stampa foto](docs/img/pc-stampa-foto.png) | ![Etichette](docs/img/pc-etichette.png) |
| **Console seriale** | **Un mouse e una tastiera per più PC** |
| ![Console seriale](docs/img/pc-seriale.png) | ![Un mouse e una tastiera per più PC](docs/img/pc-mouse.png) |
| **Guarda live** | **Impostazioni di un dispositivo, con la «i» che spiega ogni voce** |
| ![Guarda live](docs/img/pc-live.png) | ![Impostazioni di un dispositivo, con la «i» che spiega ogni voce](docs/img/pc-impostazioni-dispositivo.png) |
| **Scansione** | **Stampa automatica da una cartella** |
| ![Scansione](docs/img/pc-scansione.png) | ![Stampa automatica da una cartella](docs/img/pc-stampa-automatica.png) |
| **Programmi del server** | **Attività e code** |
| ![Programmi del server](docs/img/pc-programmi.png) | ![Attività e code](docs/img/pc-attivita.png) |
| **Internet e Wi‑Fi del server** | **File condivisi** |
| ![Internet e Wi‑Fi del server](docs/img/pc-internet.png) | ![File condivisi](docs/img/pc-condivisi.png) |
| **Client, telefoni e tablet** | **Fotocamera e microfono di un telefono tra i dispositivi** |
| ![Client, telefoni e tablet](docs/img/pc-telefoni.png) | ![Fotocamera e microfono di un telefono tra i dispositivi](docs/img/pc-telefono-dispositivi.png) |
| **Impostazioni del server** | **Diagnostica** |
| ![Impostazioni del server](docs/img/pc-server.png) | ![Diagnostica](docs/img/pc-diagnostica.png) |
| **Aggiornamenti** | **Impostazioni e tema** |
| ![Aggiornamenti](docs/img/pc-aggiornamenti.png) | ![Impostazioni e tema](docs/img/pc-impostazioni.png) |

Lingue: italiano, inglese, tedesco, francese, spagnolo, portoghese, olandese e
polacco (finestra, icona vicino all'orologio, notifiche, telefoni, installer).
Si parte da quella del sistema, inglese se non c'è, e si cambia in
**Impostazioni → Lingua**. L'aiuto della riga di comando è in italiano e in
inglese. `LANUSB_LANG=de` (o `it`, `en`, `fr`, `es`, `pt`, `nl`, `pl`) la forza.
Le traduzioni sono in [`crates/lanusb-core/lingue`](crates/lanusb-core/lingue):
una riga per testo, inglese, tabulazione, traduzione; le controlla
`node .github/scripts/lingue.js`.

Avvio automatico: nelle **Impostazioni** dell'interfaccia (o con
`lanusb system autostart none|client|server|both`) si sceglie se all'avvio
partono il client, il server, entrambi o nessuno. Vale anche su un PC
installato con un solo ruolo: scegliendo l'altro, LanUSB aggiunge quello che
manca senza reinstallare. A parte si può far aprire la finestra a ogni accesso.

## Struttura

- `crates/lanusb-core`: arbitro dei passaggi automatici, impostazioni per
  dispositivo, riconoscimento dei dispositivi, backend USB/IP (Windows
  usbipd-win, Debian 13, client usbip-win2), sonde di attività, code di
  stampa (Windows/CUPS), pianificatore dei flussi video.
- `crates/lanusb`: servizio server con API HTTP, client e riga di comando.
- `packaging/windows`: installer NSIS con disinstallatore (voce in "App installate").
- `packaging/debian`: pacchetto `.deb` (debconf, servizi systemd, rimozione completa).
- `packaging/macos`: pacchetto `.pkg` con "Disinstalla LanUSB.app".
- `.github/workflows`: prove a ogni modifica; pacchetti e release a ogni nuova versione su `main`.
- `assets/icon`: icona (proposta A1): SVG per ogni misura, PNG, `lanusb.ico`,
  glifi per la tray di Windows e la barra menu del Mac.

## Prova rapida (dispositivi simulati)

```sh
cargo run -- server --backend mock --bind 127.0.0.1:7340 --data-dir ./demo
cargo run -- devices
cargo run -- use V700 --name Banco-1 --mock-client
cargo run -- identify V700
cargo run -- settings DS620 --mode shared --printer-queue "DNP DS620"
cargo run -- gui            # finestra di LanUSB (o --no-window per l'indirizzo)
cargo test
```

Build per Windows da Linux: `cargo build --release --target x86_64-pc-windows-gnu`.

Pacchetti in locale:

```sh
makensis -DVERSION=0.1.0 -DBINDIR=../../target/x86_64-pc-windows-gnu/release packaging/windows/lanusb.nsi
sh packaging/debian/build-deb.sh target/release/lanusb 0.1.0 amd64 dist
sh packaging/macos/build-pkg.sh 0.1.0 dist     # su un Mac
```
