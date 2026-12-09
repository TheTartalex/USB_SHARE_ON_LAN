# Gaming: controller, volanti, VR e streaming di giochi

LanUSB riconosce da solo controller, volanti, pedaliere, joystick da
simulazione e visori VR. Li tratta in modo diverso dai dispositivi
d'ufficio: restano pronti e non si staccano per inattività.

## Dispositivi riconosciuti

Il server li riconosce dal produttore e dal modello. Se non bastano, li
riconosce dal nome. Nella finestra di LanUSB compare l'etichetta della
categoria; da riga di comando la vedi con `lanusb devices`.

| Categoria | Esempi |
|---|---|
| Controller | DualShock 3/4, DualSense ed Edge, controller Xbox (360, One, Series, Elite, adattatore wireless), Switch Pro e Joy-Con, Steam Controller, Logitech F310/F710, 8BitDo, Hori, PDP, PowerA |
| Volanti e simulazione | Logitech Driving Force, G25, G27, G29, G920, G923; Fanatec, Thrustmaster, Moza, VKB, Virpil, Saitek/Logitech Flight; e dal nome: pedaliere, cambi, HOTAS, cloche, button box |
| VR | HTC Vive, Oculus/Meta (Rift, Quest via cavo), Valve Index (lighthouse, visore, controller), Pimax, Bigscreen Beyond, tracker |

Il riconoscimento vale solo per dispositivi di input, audio o generici. Una
tastiera o una chiavetta non diventano mai «controller».

## Uso «Gaming»

I dispositivi riconosciuti usano il profilo **Gaming**:

- **Non vengono rilasciati per inattività.** Un controller fermo durante un
  filmato o un menu non passa a un altro PC.
- **Sul server Linux l'autosospensione USB è disattivata** (`power/control =
  on`). Così il controller non «si addormenta» e non perde il primo input.
- Se un altro PC lo chiede mentre è in uso, vale la regola del server: coda
  o passaggio immediato. Il controller non viene mai portato via per
  inattività.

Puoi cambiare il profilo di ogni dispositivo dalla finestra (⚙ → **Uso**)
oppure da riga di comando sul PC server:

```sh
lanusb settings "DualSense" --usage gaming     # sempre pronto
lanusb settings "DualSense" --usage standard   # come un dispositivo qualunque
lanusb settings "DualSense" --usage auto       # torna al riconoscimento automatico
```

## Preferiti «solo durante lo streaming»

Se giochi in streaming dal PC di casa (Moonlight con Sunshine o Apollo,
Parsec, Steam Remote Play), il controller deve stare sul PC che esegue il
gioco **solo mentre giochi**. Il resto del tempo deve restare libero per gli
altri PC.

Nella finestra di LanUSB premi **☆ Solo in streaming** sul controller. Da
riga di comando:

```sh
lanusb favorites --add "DualSense" --stream-only
```

Il dispositivo si collega in USB fisico quando inizia lo streaming e si
rilascia quando finisce.

### Come LanUSB sa che stai giocando in streaming

- **Sunshine e Apollo: da solo.** LanUSB guarda se la porta video del
  servizio è aperta: 47998, oppure la porta `port` di `sunshine.conf` più 9.
  Non serve configurare niente.
- **Altri programmi: con un segnale.** Parsec, Steam Remote Play, Playnite e
  gli altri si segnalano con due comandi:

  ```sh
  lanusb stream on --provider parsec     # inizio
  lanusb stream off                      # fine
  lanusb stream                          # stato
  ```

  `--minutes 240` spegne il segnale da solo dopo 4 ore, utile se il
  programma non sa lanciare un comando alla fine.

#### Esempio: «Prep commands» di Sunshine/Apollo

Anche se Sunshine si riconosce da solo, puoi rendere l'inizio istantaneo con
i *prep command* dell'applicazione (Do / Undo):

```
Do:   "C:\Program Files\LanUSB\lanusb.exe" stream on --provider sunshine
Undo: "C:\Program Files\LanUSB\lanusb.exe" stream off
```

#### Esempio: Playnite

Nelle impostazioni di Playnite → Script, imposta lo script globale
«Prima di avviare un gioco» a `& "C:\Program Files\LanUSB\lanusb.exe" stream
on --provider playnite`, e quello «Dopo la chiusura del gioco» a `...
stream off`.

Il segnale si può dare anche dall'[API di automazione](HOMELAB.md)
(`POST /api/v1/stream`) o dall'assistente tramite MCP (strumento `stream`).

## VR

- I visori consumano molto: collega il visore o il suo hub a una porta USB
  3 del server che dà almeno 900 mA, o usa un hub alimentato.
- I visori HTC compaiono a volte una seconda volta come «HTC Boot» durante
  gli aggiornamenti firmware: è normale, si ricollega da solo.
- USB/IP aggiunge qualche millisecondo. Per il tracking e il video del
  visore conviene la rete cablata (Gigabit) tra server e PC di gioco. Wi-Fi
  sconsigliato.

## Limiti noti

- **Audio del DualSense e del DualShock 4** (cuffie nel jack del
  controller): usa trasferimenti isocroni, che con USB/IP sono poco
  affidabili. L'audio può gracchiare o mancare. La parte controller
  funziona sempre.
- **Vibrazione e grilletti adattivi** passano senza problemi: per il PC di
  gioco il controller è collegato davvero in USB.
- **Controller wireless con dongle** (Xbox Wireless Adapter, 8BitDo,
  Logitech): si condivide il dongle. I controller abbinati lo seguono.
- **Bluetooth**: un controller abbinato in Bluetooth al server non è un
  dispositivo USB e non si può condividere.
