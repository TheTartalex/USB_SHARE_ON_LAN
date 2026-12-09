# Installazione, disinstallazione e aggiornamenti

## Windows 10 / 11 (64 bit)

**Installare**: `LanUSB-Setup-<versione>-x64.exe`, come amministratore.
L'installer chiede:

1. **Ruolo**: Postazione, PC principale o Entrambi;
2. nome del **PC principale** (per le postazioni);
3. "non andare in sospensione con l'alimentazione collegata" (principale,
   attivo di base);
4. cartella (predefinita `C:\Program Files\LanUSB`).

Senza finestre (per installarlo su molti PC):
`LanUSB-Setup-x.y.z-x64.exe /S /ROLE=client /SERVER=pc-lab`.

**Senza Internet**: l'installer contiene già tutto quello che serve
(usbipd-win, usbip-win2, ffmpeg in versione LGPL, il filtro della webcam
virtuale e il driver dello schermo virtuale), preso dalle fonti ufficiali
quando si crea la versione. Anche le riparazioni della Diagnostica usano
questi file. winget si usa solo se un file manca (versioni di sviluppo).

Che cosa fa, **annotando ogni modifica con lo stato di prima**
(`lanusb system changes` le elenca):

| Modifica | Dove | Quando |
|---|---|---|
| File del programma | `C:\Program Files\LanUSB` | sempre |
| Voce "LanUSB" in Impostazioni › App / Programmi e funzionalità | registro `HKLM\…\Uninstall\LanUSB` | sempre |
| Regola del firewall "LanUSB" (in entrata, tutti i tipi di rete ma solo dalla rete locale, solo per `lanusb.exe`) | Windows Defender Firewall | sempre |
| Eccezione di Microsoft Defender per `lanusb.exe` e `lanusbw.exe` (mai cartelle, mai disattivazioni) | Defender | sempre (se c'era già, resta com'era) |
| Attività pianificate `\LanUSB\Servizio` (all'avvio, come sistema) e `\LanUSB\Agente` (all'accesso di ogni utente) | Utilità di pianificazione | sempre |
| usbipd-win (principale) / usbip-win2 (postazioni), dagli installer inclusi | programmi | solo se non c'erano già |
| ffmpeg (`C:\Program Files\LanUSB\ffmpeg.exe`) | file del programma | principale |
| Webcam virtuale «LanUSB Webcam» (filtro DirectShow, 64 e 32 bit) | registro dei componenti | postazioni |
| Sospensione selettiva USB spenta; "consenti al computer di spegnere il dispositivo" tolto su hub USB e schede di rete | risparmio energetico | principale |
| Niente sospensione né ibernazione con l'alimentazione collegata | risparmio energetico | principale, se scelto |
| Driver dello schermo virtuale (firmato) | driver | solo attivando "Nascosto" per un'App remota |

**Non tocca mai**: SmartScreen, Controllo account utente, aggiornamenti di
Windows, impostazioni generali di firewall e antivirus.

Inoltre, **mentre almeno un dispositivo è condiviso**, il servizio del
principale impedisce la sospensione del PC (blocco temporaneo che sparisce
da solo quando non serve più).

**Disinstallare**: Impostazioni › App › LanUSB › Disinstalla (o Pannello
di controllo › Programmi e funzionalità). Il disinstallatore è
`C:\Program Files\LanUSB\Disinstalla LanUSB.exe` (anche `/S` per farlo
senza finestre). Fa, in quest'ordine:

1. ferma servizio e agente;
2. **annulla tutte le modifiche annotate, in ordine inverso, rimettendo i
   valori di prima** (firewall, eccezioni, attività, risparmio energetico,
   registro, programmi e driver installati da LanUSB). Quello che c'era già
   prima di LanUSB resta com'era;
3. cancella icone delle App remote (desktop e menu Start) e dati di
   **tutti gli utenti** del PC, `C:\ProgramData\LanUSB` (impostazioni,
   registri, aggiornamenti scaricati), i file del programma e la voce in
   "App installate".

LanUSB non scrive file di log su disco: i messaggi vanno solo al
servizio in esecuzione.

## Debian 13

```sh
sudo apt install ./lanusb_<versione>_amd64.deb      # chiede ruolo e principale
sudo sh /usr/share/lanusb/disinstalla.sh            # rimozione completa
```

**Senza Internet**: `lanusb-offline-debian13_<versione>_amd64.tar.gz`
contiene il pacchetto e tutte le dipendenze (usbip, ffmpeg, xdotool, Xvfb,
sane-utils, cups-client…) prese da Debian 13:

```sh
tar xzf lanusb-offline-debian13_<versione>_amd64.tar.gz
sudo sh lanusb-offline-debian13_<versione>_amd64/installa.sh
```

**Disinstallare con le dipendenze**: `disinstalla.sh` toglie LanUSB e poi
i programmi che apt aveva installato *per LanUSB* (dal registro di apt),
solo se nessun altro programma li usa; quelli che c'erano già prima
restano. Va bene sia dopo l'installazione normale sia dopo quella senza
Internet. La webcam virtuale (v4l2loopback, facoltativa) richiede Internet
perché si compila per il kernel in uso: si attiva da Diagnostica → Ripara.

Installa il programma (`/usr/bin/lanusb`), i servizi systemd `lanusb`
(tutti i ruoli) e `lanusb-usbipd` (principale), l'agente per le sessioni
grafiche e, se `ufw` o `firewalld` sono attivi, le porte 7340/tcp (e
7343/tcp e 7341/udp sul principale, 7342/udp sulla postazione: vedi
[RETE.md](RETE.md)). Durante la condivisione: niente sospensione
(`systemd-inhibit`) e niente sospensione automatica USB sui dispositivi
condivisi (valore di prima rimesso subito dopo).

La rimozione (`remove` o `purge`) annulla le modifiche annotate e cancella
`/etc/lanusb`, `/var/lib/lanusb`, icone e dati di tutti gli utenti, le
risposte di debconf. `disinstalla.sh` toglie anche le dipendenze portate da LanUSB. **Provato**: dopo `dpkg --purge` il confronto del file
system con quello di prima dell'installazione non mostra differenze.

## macOS (M3/M4, anche Intel)

`LanUSB-<versione>-macos.pkg` installa `LanUSB.app`, il servizio e
l'agente (launchd) e **"Disinstalla LanUSB.app"** in Applicazioni. Non ha
dipendenze esterne: si installa anche senza Internet. Il Mac è
una postazione: il principale si indica dalla app o con
`sudo /Applications/LanUSB.app/Contents/MacOS/lanusb system setup --role client --server pc-lab`.
Durante la condivisione (Mac come principale): `caffeinate`.

**Disinstallare**: aprire "Disinstalla LanUSB" (chiede la password
dell'amministratore). Rimette il sistema com'era e cancella app, servizi,
dati, impostazioni, icone e registri di tutti gli utenti, e la ricevuta del
pacchetto.

## Aggiornamenti automatici

* Le versioni nascono dal ramo **`main`** del repository GitHub: quando
  cambia il numero di versione in `Cargo.toml`, GitHub Actions crea i
  pacchetti dei tre sistemi, l'elenco delle impronte `SHA256SUMS.txt` e la
  release `v<versione>`.
* Il **principale** controlla le release (di base ogni 6 ore; si spegne o
  cambia dalle impostazioni del principale: `lanusb update settings`):
  * scarica i pacchetti di tutti i sistemi e **verifica le impronte**
    (pacchetto rovinato o manomesso = scartato);
  * modalità **automatica**: installa quando nessuno sta usando i
    dispositivi e si riavvia;
  * modalità **chiedi**: finestra "È disponibile LanUSB x.y.z ·
    Aggiornare adesso?", un clic e parte.
* Le **postazioni si allineano da sole** alla versione del principale
  (anche all'indietro, conta che siano uguali): ogni minuto confrontano la
  versione, scaricano il pacchetto **dal principale** in rete locale (non
  serve internet), verificano l'impronta, lo installano senza finestre; il
  servizio si riavvia e l'agente aperto si rilancia da solo con la nuova
  versione entro un minuto.
* Su Windows l'installer avviato dall'aggiornamento si rilancia subito come
  attività pianificata temporanea (`LanUSB-Aggiornamento`, si cancella da
  sola): così non viene chiuso insieme al servizio che ferma. Fino alla
  0.3.3 succedeva proprio questo e l'aggiornamento non arrivava in fondo.
  La correzione sta nell'installer nuovo, quindi anche un PC con la 0.3.1 o
  la 0.3.3 passa da solo alla 0.3.4 (al prossimo controllo, o subito con
  «Controlla adesso» nella pagina Aggiornamenti).
* Dopo ogni aggiornamento si rifà la configurazione del sistema con il
  ruolo salvato (`lanusb system setup` senza `--role`): firewall e
  programmi necessari introdotti dalla nuova versione arrivano anche a chi
  aggiorna.
* Repository **privato**: serve un token GitHub *fine-grained* in sola
  lettura ("Contents: Read-only" su questo repository), salvato solo sul
  principale in un file leggibile solo dagli amministratori e mai mostrato
  dalle API: `lanusb update settings --token github_pat_…`. Con il
  repository **pubblico** il token non serve.

Comandi sul principale: `lanusb update status`, `lanusb update check`,
`lanusb update install`, `lanusb update settings --enabled false`,
`--ask true`, `--every-hours 12`, `--anytime true`.
