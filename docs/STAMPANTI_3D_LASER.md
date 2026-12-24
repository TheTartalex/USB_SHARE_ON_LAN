# Stampanti 3D, laser e CNC

Una stampa 3D dura ore, un'incisione laser può durare decine di minuti.
Se il dispositivo passasse a un altro PC a metà, il pezzo andrebbe
perso. Per questo LanUSB riconosce stampanti 3D, laser, frese CNC e schede
seriali, e usa per loro il profilo **Lavori lunghi**.

## Dispositivi riconosciuti

| Categoria | Come la riconosce |
|---|---|
| Stampante 3D | Prusa (tutte), schede Klipper, e dal nome: Creality, Ender, Bambu, Anycubic, Elegoo, Artillery, Sovol, Flashforge, Voron, Marlin, Klipper… |
| Laser | Dal nome: «laser», «engraver», xTool, Ortur, Atomstack, Sculpfun, Creality Falcon, TwoTrees, OMTech, Ruida, Trocen… |
| CNC | Dal nome: «CNC», GRBL, Shapeoko, Carbide, Onefinity, «fresa», «spindle»… |
| Porta seriale | Chip USB-seriale delle schede maker: CH340/CH341/CH343/CH9102, CP210x, FTDI, PL2303, STM32 VCP, RP2040, ESP32-S2/S3, Teensy, Arduino, e ogni dispositivo CDC-ACM |

Tante stampanti e laser economici si presentano solo come «USB-SERIAL
CH340». Per LanUSB sono una **porta seriale**: il profilo è lo stesso
(Lavori lunghi). Puoi dare un nome più chiaro al dispositivo dalle
impostazioni.

## Profilo «Lavori lunghi»

- **Nessun rilascio per inattività.** Il dispositivo resta al PC che l'ha
  preso finché non lo scolleghi tu.
- **Attesa fino a 48 ore** se un altro PC lo chiede mentre lavora. Prima di
  passare di mano aspetta la fine del lavoro, anche quando il server è
  impostato su «passaggio immediato».
- **Lavoro in corso riconosciuto dal traffico.** Se passano dati verso la
  stampante (almeno 512 byte al minuto, in pratica il G-code che scorre),
  LanUSB considera il dispositivo occupato. Nella finestra compare «lavoro
  in corso (passano dati)». Funziona quando client e server sono abbinati e
  i dati passano dal tunnel cifrato di LanUSB.
- **Sul server Linux l'autosospensione USB è disattivata**, così la scheda
  non viene messa a riposo a metà stampa.

Cambiare il profilo (dalla finestra, ⚙ → **Uso**, oppure sul PC server):

```sh
lanusb settings "Prusa MK4" --usage long-jobs
lanusb settings "CH340" --usage standard     # se è solo un Arduino di prova
lanusb settings "CH340" --usage auto         # torna al riconoscimento automatico
```

## Porta COM

Dopo il collegamento LanUSB dice a quale porta è arrivato il dispositivo,
con una notifica e nel terminale:

- Windows: `COM5`
- Linux: `/dev/ttyACM0`, e il nome stabile
  `/dev/serial/by-id/usb-Prusa_Research_…`

Su Windows la porta può cambiare da un collegamento all'altro. Controlla la
notifica prima di premere «Connetti» nel programma.

## Programmi

Il dispositivo arriva sul PC come se fosse collegato con il cavo: i
programmi funzionano senza modifiche.

- **PrusaSlicer / OrcaSlicer / Cura**: scheda Stampante → porta seriale →
  scegli la COM indicata da LanUSB → Connetti.
- **LightBurn**: Dispositivi → scegli il laser o «Trova il mio laser»; la
  porta in basso nella finestra Laser deve essere quella indicata.
- **LaserGRBL / UGS / CNCjs / Candle**: scegli la porta COM e la velocità
  (di solito 115200) → Connetti.
- **OctoPrint / Klipper su un Raspberry**: installa LanUSB come client sul
  Raspberry (`--role client`, vedi [HOMELAB](HOMELAB.md)). Imposta come
  porta il nome `/dev/serial/by-id/…`, che non cambia.

## Solo guardare i dati

Per leggere le temperature o mandare un comando non serve prendere il
dispositivo: **Console seriale** lo apre sul server e lo vedono più PC insieme
(dalla 0.4.4, vedi [FUNZIONI](FUNZIONI.md#porte-seriali)). Aprire la porta
riavvia molte schede: **mai durante una stampa**.

## Rilasciare il dispositivo

**Prima scollega nel programma** (Disconnetti in LightBurn o PrusaSlicer),
poi rilascia in LanUSB. Il programma tiene la porta aperta. Se il
dispositivo sparisce mentre è connesso, alcuni programmi vanno in errore.

A stampa finita il dispositivo non si rilascia da solo: è voluto. Usa
**Rilascia** nella finestra, chiudi il comando `lanusb use` (Ctrl+C) oppure
usa `lanusb disconnect-all`. Puoi anche farlo
fare a Home Assistant quando la stampante dice di aver finito (vedi
[HOMELAB](HOMELAB.md)).

## Limiti noti

- Il riconoscimento del lavoro dal traffico vale solo per i dispositivi
  presi tramite un server abbinato (tunnel). Senza abbinamento resta solo
  l'attesa lunga.
- Su Windows LanUSB non cambia l'autosospensione USB del PC client. Se una
  scheda si scollega da sola, disattiva la «sospensione selettiva USB»
  nelle Opzioni risparmio energia.
- Le stampanti che stampano da rete o da scheda SD (Bambu in LAN, Prusa
  Connect) non hanno bisogno di LanUSB per stampare. Serve solo per il
  collegamento USB diretto.
