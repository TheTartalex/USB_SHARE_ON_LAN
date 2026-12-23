# Riconoscimento automatico dei dispositivi e dei programmi

Obiettivo: collegato un dispositivo, LanUSB capisce da solo **come
comunica** (marca, modello, protocollo, driver installato), **quali
programmi lo usano** e quindi **come condividerlo**, e lo spiega in
italiano. Funziona anche con dispositivi mai visti: il catalogo aiuta, ma
non serve.

Codice: `crates/lanusb-core/src/recognize.rs`, `catalog.rs`, `software.rs`.
Da riga di comando: `lanusb identify "V700" --server pc-lab`.

## Le fonti, dalla più affidabile

1. **Driver e servizi del sistema legati al dispositivo**
   * Windows: classe e servizio di ogni nodo PnP USB (`Win32_PnPEntity`),
     anche per singola interfaccia (`MI_00`, `MI_01`...). Esempi:
     `usbscan` + classe *Image* = scanner WIA; `usbvideo` + *Camera* =
     webcam; `usbprint` = stampante; *WPD* = fotocamera PTP/telefono;
     `VBoxUsb` = in mano a usbipd (condiviso). Un servizio diverso da
     quelli di Windows indica un **driver del produttore** (lo si mostra
     con il nome).
   * Debian: driver del kernel legato a ogni interfaccia (`uvcvideo`,
     `usblp`, `usb-storage`, `snd-usb-audio`, `usbhid`, `usbip-host`).
   * macOS: registro IOKit (`ioreg`), fase successiva.
2. **Cosa il sistema sa già usare**: code di stampa (Windows
   `Get-Printer`, CUPS `lpstat -v` con l'URI `usb://...?serial=`),
   scanner WIA (Windows) e SANE (`scanimage -L`, Debian/macOS).
3. **Descrittori USB** (classe / sottoclasse / protocollo per interfaccia):

   | Descrittore | Significato | Condivisione |
   |---|---|---|
   | 07/01/04 | stampante **IPP-over-USB** | stampa senza driver (AutoShare) |
   | 07/xx/xx | stampante con lingua del produttore | serve il driver sul server |
   | 0E | webcam UVC | video (AutoShare) |
   | 06/01/01 | fotocamera PTP/MTP | tethering |
   | 08 | archiviazione | cartella di rete |
   | 03/01/01, 03/01/02 | tastiera, mouse | trasmissione input |
   | 01 | audio | microfono virtuale / USB fisico |
   | FF | protocollo del produttore (es. scanner Epson) | serve il driver o il suo programma |

4. **Catalogo** di marche (Vendor ID) e modelli: es. 04B8:012C = Epson
   Perfection V700/V750 (scanner con protocollo Epson, backend SANE
   `epson2`); Vendor 1452 = DNP (stampanti a sublimazione); 04B8 + "SL-D8"
   = SureLab SL-D800.
5. Parole nella descrizione (ultima risorsa).

## Cosa produce

Per ogni dispositivo: marca, modello, tipo e motivo, protocolli, driver,
"il sistema lo usa tramite…", **modalità consigliata e perché**, modi
AutoShare possibili (coda scanner, coda di stampa, video, input, cartella,
tethering, **App remota**), programmi del catalogo installati sul
server, avvisi pratici. Esempi:

* **V700 su Windows con Epson Scan**: classe *Image*, servizio `usbscan`,
  WIA presente → consigliato **AutoShare** (coda scanner); App remota
  possibile con Epson Scan / SilverFast se installati.
* **V700 su Debian senza backend**: protocollo del produttore, nessuno
  scanner SANE → **USB fisico** + avviso "installa il backend SANE
  epson2".
* **DNP DS620 con coda CUPS o Windows**: coda trovata (dal nome del
  driver o dal numero di serie nell'URI) → **AutoShare** (coda di stampa).
  Senza coda: USB fisico + "installa il driver DNP sul server".
* **Stampante IPP-over-USB**: AutoShare anche senza driver.
* **Webcam UVC (Futudent, Logitech...)**: USB fisico oggi, video a più
  client con AutoShare; App remota per il programma di registrazione.

Quando il dispositivo è condiviso in USB/IP i driver locali spariscono:
LanUSB ricorda l'ultimo profilo visto e lo usa nel frattempo.

## Programmi: catalogo + programmi installati

Ogni voce del catalogo ha: tipo di dispositivo, marca, **ruolo** e nomi
dei processi.

* **Server** (Epson Scan, Hot Folder DNP, Order Controller, Futudent
  Recording Software...): se è aperto, il dispositivo è "in uso" (il
  passaggio automatico aspetta).
* **Manutenzione** (SureLab Maintenance Tool): in uso mentre è aperto.
* **Residente** (Epson Event Manager, monitor di stato DNP): sempre aperto,
  **ignorato** (altrimenti il dispositivo sembrerebbe sempre occupato).
* **Generico** (OBS, Fotocamera di Windows, Zoom, Photoshop, Lightroom):
  conta solo se il sistema conferma l'uso (es. Windows dice che la webcam
  è in uso e da chi).

I nomi esatti degli eseguibili cambiano tra versioni: per questo LanUSB
legge anche i **programmi installati** (Windows: registro "Programmi e
funzionalità", con l'eseguibile server; Debian: `dpkg`; macOS:
/Applications) e prende l'eseguibile vero dal sistema. Le voci segnate
"da verificare" nel codice si confermano in Fase 0 sui PC del laboratorio.

### Programmi nel catalogo (prima versione)

| Dispositivi | Programmi |
|---|---|
| Scanner Epson | Epson Scan (V700/V750), Epson Scan 2, Epson ScanSmart, Epson Event Manager (residente) |
| Scanner, tutte le marche | SilverFast, VueScan, NAPS2, Fax e scanner di Windows, XSane, Scansione documenti (Debian), Acquisizione Immagine (Mac) |
| Scanner Canon | IJ Scan Utility, CaptureOnTouch, CapturePerfect |
| Scanner Fujitsu/PFU (fi, ScanSnap) | PaperStream Capture, ScanSnap Home |
| Stampanti DNP | Hot Folder Print, Status Monitor (residente), Tomo (kiosk), NexLab |
| Epson SureLab | Order Controller (e LE), Maintenance Tool, Epson Print Layout, Epson Photo+ |
| Canon | SELPHY Photo Layout, Professional Print & Layout |
| Foto, tutte le marche | Darkroom Core/Booth, Breeze DSLR Remote Pro, Qimage, Lightroom, Photoshop |
| Webcam / telecamere | Futudent Recording Software, OBS Studio, Fotocamera di Windows, Zoom, Teams |
| Telecamere dentali | Dürr VistaSoft, Sidexis, Romexis, Carestream CS Imaging |
| Fotocamere (tethering) | Canon EOS Utility e EOS Webcam Utility, Nikon NX Tether, Sony Imaging Edge, FUJIFILM X Acquire e X Webcam, Capture One, digiCamControl |

Programmi del laboratorio confermati: Epson SureLab Order Controller
(SL-D800), Futudent Recording Software (telecamere Futudent), Epson Scan
(V700), software DNP.

**Programmi "sempre aperti" sui PC di stampa**: Order Controller e Hot
Folder DNP restano aperti tutto il giorno, quindi hanno ruolo *Generico*:
per le stampanti conta la coda di stampa (lavori presenti = in uso), non
il programma aperto. Altrimenti la stampante risulterebbe sempre
occupata.

### Note dalla ricerca

* **Futudent Recording Software**: programma Windows per le telecamere
  Futudent; Futudent consiglia Windows 11 64 bit per la registrazione 4K e
  indica di controllare firewall/antivirus e il permesso "Fotocamera" di
  Windows se la telecamera non compare.
  ([installazione](https://futudent.com/support/installing-futudent-recording-software-on-windows-pc/),
  [requisiti PC](https://futudent.com/support/requirements-for-supporting-pc/),
  [FAQ](https://futudent.com/frequently-asked-questions/))
* **Epson SureLab SL-D800**: driver e Maintenance Tool dal sito Epson; su
  Windows 11 la funzione "Windows Ready Print" può interferire con
  l'installazione del driver Epson (Epson indica di disattivarla e
  reinstallare). Order Controller è il software ordini Epson per SureLab
  (versione LE per una stampante).
  ([supporto SL-D800](https://www.epson.co.uk/support/sc/epson-surelab-sl-d800/s/s1717),
  [Windows 11 Epson](https://epson.com/faq/SPT_WIN11-NS~faq-0000d66-windows11),
  [Order Controller](https://epson.com/p/C12C843926),
  [Order Controller LE](https://www.epson.co.uk/en_GB/products/options/commercial-equipment/surelab-ordercontroller-le/p/19537))
* **DNP DS620**: DNP indica il driver per Windows 7/8/10, con possibili
  problemi di installazione su Windows 11; Hot Folder Print è indicato
  come alternativa affidabile allo spooler; compatibili anche Tomo e
  NexLab. Da provare in Fase 0 sul PC del laboratorio.
  ([bollettino driver DNP](https://manuals.plus/m/17f9ceee3dd61f562c5ee2c313b7009499b4685dcbcaca7dced62708b1799f77),
  [Hot Folder Printing](https://support.fotomaster.com/articles/dnp-hot-folder-printing-arm-devices-surface-pro-11))
* **Canon / PFU**: CaptureOnTouch (Canon imageFORMULA, via TWAIN),
  IJ Scan Utility (multifunzione Canon), PaperStream Capture e driver
  PaperStream IP (fi Series).
  ([Canon](https://www.canon-europe.com/desktopscanners/scanner_software/),
  [PaperStream IP](https://www.pfu.ricoh.com/global/scanners/fi/psip/index.html))
* **Fujifilm ASK-300**: driver Windows fino a Windows 10 64 bit secondo
  Fujifilm. ([specifiche](https://fujifilm.com/us/en/business/photofinishing/photo-printer/ask300/specifications))

## Immagine del dispositivo (dalla 0.3.12)

Nella finestra ogni dispositivo può mostrare la sua **immagine vera**, come
le stampanti e gli scanner nelle impostazioni di Windows. Il server la
cerca una volta per dispositivo, in quest'ordine:

1. la foto scelta in «Impostazioni…» → «Immagine del dispositivo» (PNG,
   JPEG, WebP, GIF o ICO, al massimo 4 MB), salvata nella cartella dei dati
   del server (`immagini/`) e vista da tutte le postazioni;
2. **Windows**: l'icona fotografica del produttore che Windows scarica per
   «Dispositivi e stampanti» (`%ProgramData%\Microsoft\Windows\DeviceMetadataCache`),
   trovata per VID e PID; dalle icone ICO si prende l'immagine più grande;
3. **Debian**: l'icona della stampante salvata da CUPS per le code
   driverless (`/var/cache/cups/CODA.png`);
4. **Debian**: l'icona data dalla stampante stessa in IPP (`printer-icons`)
   se è collegata con IPP-over-USB (ipp-usb).

Senza nessuna di queste si vede il modellino 3D del tipo (sotto). API:
`GET /api/v1/devices/{key}/image`; `PUT` (corpo: l'immagine) e `DELETE`
dal PC del server e, dalla 0.4.3, dai client abbinati se il server lo
permette. Nell'elenco dei dispositivi il campo `image` è un
segno che cambia quando cambia l'immagine.

### Modellini 3D (dalla 0.4.3)

![Modellini nella pagina Dispositivi](img/pc-dispositivi.png)

I produttori non pubblicano modelli 3D in un formato leggibile dai
programmi, quindi li abbiamo disegnati noi: 27, senza marchi dei produttori
(il Bluetooth ha il suo simbolo). La scelta la fa `models.js` dal nome
(DNP DS620/DS820, Epson SureLab D700/D800, stampante a sublimazione, minilab, telecamera a manipolo, microfono,
mouse…), poi dalla categoria riconosciuta (volante, visore, stampante 3D,
laser, chiave di licenza…), poi dal tipo.

Sono immagini rese prima, non grafica 3D calcolata sul PC: funzionano anche
sui server senza scheda video. Per ogni modello c'è l'immagine ferma e una
striscia con il giro completo (30 fotogrammi), scaricata solo al primo
passaggio del mouse. Si rifanno con `packaging/grafica/modelli.py`
(Blender).
