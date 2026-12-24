# Audio: microfoni, schede audio e schede di acquisizione (dalla 0.3.12)

Dispositivi: microfoni USB (Shure MV7/MV6, Rode, Blue Yeti…), schede
audio esterne (Focusrite Scarlett, Behringer, MOTU, Audient…), schede di
acquisizione video e audio (Elgato Cam Link/HD60, AVerMedia, chiavette HDMI
UVC), cuffie USB.

## Due modi, come per gli altri dispositivi

| | USB fisico (USB/IP) | AutoShare «Audio in rete» |
|---|---|---|
| Come arriva sul client | il dispositivo vero, con il suo driver (ASIO della Scarlett, software Shure Plus/MOTIV) | un flusso audio dal server; sul client un **microfono di LanUSB** |
| Più client insieme | no (uno alla volta) | sì, tutti ascoltano lo stesso flusso |
| Latenza | quella del dispositivo + rete | 40–120 ms (memoria tampone regolata da sola) |
| Ingressi multipli (Scarlett 18i20) | tutti, nel software del produttore | tutti i canali, scelti nel client |
| Pannelli di controllo (guadagno, phantom 48 V) | sì, sul client | no: si regolano sul server |

**Scelta automatica**: microfoni, cuffie e schede di acquisizione → AutoShare
(funziona con tutti i programmi e con più client). Schede audio
professionali (Focusrite, MOTU, RME, Audient, Universal Audio, Behringer
UMC, PreSonus) → **USB fisico** consigliato, perché il loro software di
controllo e l'ASIO servono sul PC dove si registra; AutoShare resta
disponibile per ascoltare o registrare gli ingressi in rete.

USB/IP con l'audio: i trasferimenti *isocroni* passano; su Debian il client
USB/IP del kernel li gestisce bene, su Windows dipende da usbip-win2. La
Diagnostica avvisa se il dispositivo arriva senza suono.

## AutoShare «Audio in rete» (nella 0.3.12)

### Server

* Su Windows il server è un servizio di sistema. Se da lì webcam o microfoni non si
  vedono, la cattura passa da un **aiutante nella sessione dell'utente** collegato a
  Windows: parte solo quando qualcuno guarda o ascolta e si chiude da solo. Se nessun
  utente è entrato in Windows, non è disponibile.
* Cattura con **ffmpeg**, come per le webcam: DirectShow (Windows,
  blocchi da 20 ms), ALSA (Debian: la scheda della porta USB, `plughw:N,0`,
  trovata da `/sys/class/sound`), AVFoundation (macOS). L'ingresso si
  sceglie da solo con le parole del nome USB; nelle impostazioni del
  dispositivo c'è «Ingresso audio» con l'elenco di quelli del server.
* **Una sola cattura** per ingresso e formato, condivisa da tutte le
  postazioni; si ferma 10 s dopo l'ultimo ascoltatore. Una postazione lenta
  salta i blocchi vecchi invece di accumulare ritardo.
* Formato in rete: **PCM** 16 o 24 bit, 8–192 kHz, 1–32 canali (48 kHz
  stereo = 1,5 Mbit/s); la postazione chiede quello della sua uscita, così
  non deve ricampionare.
* API:
  * `GET /api/v1/devices/{key}/audio?rate=48000&channels=2&bits=16` → WAV
    senza fine (lo aprono OBS, VLC, ffmpeg, i browser); con `format=pcm`
    solo i campioni (`audio/L16;rate=…;channels=…`);
  * `GET /api/v1/devices/{key}/audio/info` → ingressi del server, chi
    ascolta, ultimo errore, se è una scheda professionale.
* Il servizio «audio» compare per microfoni e schede audio, webcam con
  microfono e schede di acquisizione (non per i controller di gioco).

### Postazione

* **Ascolta** nella finestra di LanUSB (Web Audio, indicatore di livello,
  volume, ~80 ms di margine che si riallinea se la rete ritarda).
* **Usa come microfono di questo PC** (`lanusb audio DISPOSITIVO --to mic`):
  * **Debian/Ubuntu (PipeWire o PulseAudio)**: microfono «LanUSB Microfono»
    con `module-pipe-source`, senza driver; tolto quando si ferma. Se nessun
    programma lo usa, i campioni si scartano (niente ritardo che cresce).
  * **Windows**: si suona nell'uscita di un **cavo audio virtuale** già
    installato (VB-CABLE, Voicemeeter, Virtual Audio Cable, Virtual Audio
    Driver); nei programmi si sceglie il suo microfono (LanUSB dice quale).
    Senza cavo, LanUSB spiega cosa installare.
* **Altoparlanti** (`lanusb audio DISPOSITIVO`): Windows con WASAPI, Debian
  con `pacat` o `aplay`; `--to "nome uscita"` per un'uscita precisa.
* **Registrazione**: `lanusb audio DISPOSITIVO --to registrazione.wav`.
* **OBS**: «Per OBS / registrazione» dà l'indirizzo locale
  `http://127.0.0.1:PORTA/audio.wav` (Sorgente multimediale, togliendo
  «File locale»); per webcam e schede di acquisizione compare accanto agli
  indirizzi del video.

### Schede di acquisizione

Una scheda di acquisizione è una webcam (UVC) più un dispositivo audio
(UAC) nello stesso apparecchio. LanUSB la mostra come **un solo
dispositivo** con video e audio: il video segue la webcam (adattivo, chip
video), l'audio segue «Audio in rete». In OBS si aggiungono le due sorgenti.

## Da fare dopo la 0.3.12

* **Opus** per reti lente (VPN, Wi-Fi debole) e marca temporale nei blocchi
  per allineare audio e video delle schede di acquisizione al millisecondo.
* **Windows 11**: driver di microfono virtuale firmato incluso
  nell'installazione (Virtual Audio Driver di VirtualDrivers, MIT; parti di
  esempio Microsoft MS-PL), come per lo schermo virtuale. Su Windows 10 il
  driver firmato non si installa (servirebbe la firma di prova): lì restano
  i cavi già installati, l'ascolto nella finestra e OBS.
* **Uscite** (cuffie, casse della Scarlett): la postazione manda il suo
  audio al server (verso opposto).
* Scelta dei canali di una scheda a più ingressi (Scarlett 18i20) dalla
  postazione.
