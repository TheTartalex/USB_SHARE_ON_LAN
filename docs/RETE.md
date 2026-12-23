# Rete: ricerca dei server, identità, abbinamento

## In breve

- Ogni PC con LanUSB ha un **identificativo fisso** (es. `6JSE-X57R-CVT2-CEAT`):
  - nasce dalla chiave crittografica del PC, creata all'installazione;
  - **non dipende dall'indirizzo IP né dal nome**, quindi non cambia se il DHCP assegna un indirizzo diverso;
  - cambia solo reinstallando da zero, e in quel caso il PC va riapprovato.
- I client **trovano da sole** i server nella rete.
- Un client può usare un server **solo dopo che il server l'ha approvata**.
- Un client si **ricollega sempre all'ultimo server** usato. Se il server ha cambiato indirizzo, lo ritrova in rete dal suo identificativo.

## Ricerca automatica

- Il client manda una domanda in broadcast sulla **porta UDP 7341**, su ogni scheda di rete.
- I server rispondono alla **porta UDP 7342** del client con nome, identificativo, porta e versione.
- La risposta è **firmata** con la chiave del server sulla sfida casuale della domanda. Così non si può falsificare né riutilizzare.
- La ricerca dura circa 1,5 secondi.
- Per vederla: `lanusb discover`.

La ricerca funziona nella stessa rete locale (stessa sottorete). I broadcast non attraversano i router. Se un server sta in un'altra sottorete, va indicato una volta per nome o indirizzo (`lanusb pair 192.168.2.10`); dopo, l'identificativo resta lo stesso.

## Scelta del server

Quando un comando o un'icona non indica il server, il client sceglie così:

1. il server **usato per ultimo**;
2. altrimenti l'**unico abbinato**;
3. altrimenti, se questo PC è anche server, **sé stesso**;
4. altrimenti il server indicato all'installazione;
5. altrimenti si ferma e **mostra i server trovati in rete** con i loro identificativi, perché l'utente scelga.

I client **non si abbinano mai da soli a più server**. L'installer non chiede il server (dalla 0.4): si sceglie dopo, nella pagina «Server» della finestra di LanUSB, che cerca i server in rete. Solo nelle installazioni senza finestre si può indicare con `/SERVER=nome`.

- **Server indicato con /SERVER:** il servizio chiede subito l'abbinamento a quel server.
- **Nessun server indicato e un solo server in rete:** il servizio chiede l'abbinamento a quello.
- **Nessun server indicato e più server in rete:** il servizio aspetta che l'utente scelga nella pagina «Server» (o con `lanusb pair <nome>`). Non disturba tutti i server.

Le icone delle App remote sul desktop puntano all'**identificativo** del server, non al suo indirizzo. Restano valide anche se il server cambia IP.

## Abbinamento e approvazione

1. Il client chiede l'abbinamento. Lo fa da sola dopo l'installazione, oppure con `lanusb pair`.
2. Sul server compare una finestra con:
   - nome del client;
   - identificativo;
   - indirizzo;
   - un **codice di 6 cifre**.

   Lo stesso codice compare sul client (`lanusb pair`). Se coincide, si sta approvando proprio quel PC.
3. **Accetta**: il client può usare i dispositivi. **Rifiuta**: non può collegarsi. Senza risposta la richiesta resta in attesa.
4. Dalla riga di comando del server:
   - `lanusb clients`: elenco con stato e codici;
   - `lanusb clients accept <nome|ID>`;
   - `lanusb clients reject <nome|ID>`: gli accessi in corso finiscono subito;
   - `lanusb clients remove <nome|ID>`: il client dovrà chiedere di nuovo;
   - `lanusb clients rename <nome|ID> <nuovo nome>`.

Il **nome del client** usato nelle regole dei dispositivi (client ammessi, priorità) è quello registrato sul server, non quello che il client dichiara a ogni richiesta. Un client non può fingersi un'altra cambiando il proprio nome.

Se un PC viene reinstallato, il client si ripresenta con un identificativo nuovo e lo stesso nome. Approvandola, la vecchia voce con lo stesso nome viene tolta.

## Presentazione reciproca (handshake)

A ogni collegamento:

1. Il client manda una sfida casuale. Il server la firma e ne restituisce una sua (`/api/v1/hello`).
2. Il client verifica:
   - la firma;
   - che la chiave sia **la stessa fissata al primo abbinamento**.

   Se all'indirizzo ricordato risponde un altro PC (impostore, o un indirizzo passato a un altro PC), non lo usa e cerca in rete quello vero.
3. Il client firma la sfida del server (`/api/v1/auth`). Il server verifica la firma con la chiave registrata e controlla che il client sia approvato.
4. Il server dà un **accesso temporaneo** con queste regole:
   - vale **solo dall'indirizzo** che l'ha ottenuto;
   - si rinnova a ogni richiesta e scade dopo 12 ore senza contatti;
   - si annulla subito se il client viene rifiutato o tolto;
   - se il server si riavvia, il client si ripresenta da solo.

Ogni richiesta alle API senza un accesso valido riceve "client non riconosciuto". Fanno eccezione presentazione e abbinamento, e le richieste dallo stesso PC del server (l'agente e la riga di comando locale).

## Tunnel USB/IP cifrato (dalla 0.3.5)

Il protocollo USB/IP (porta 3240) non è cifrato e non chiede chi si
collega. I client abbinati non lo usano più direttamente:

1. il client apre una connessione alla **porta TCP 7343** del server
   e i due PC concordano una chiave (protocollo Noise `NN`: X25519,
   ChaCha20-Poly1305, SHA-256);
2. ciascuno firma l'impronta della connessione con la propria chiave, quella
   fissata all'abbinamento: il client è sicura di parlare con il suo
   server (un PC che si spaccia per lui non ha la chiave), il server
   accetta solo client **approvate**;
3. il server controlla che il client abbia **in quel momento** il
   dispositivo (sessione e bus id) e che la prima richiesta USB/IP sia
   proprio l'importazione di quel dispositivo; solo allora apre il
   collegamento verso il demone USB/IP locale (127.0.0.1:3240);
4. sul client `usbip` si collega a una porta locale (127.0.0.1) che
   LanUSB inoltra nel tunnel (`usbip --tcp-port`);
5. quando il dispositivo passa a un altro client il server chiude il
   tunnel.

Su Windows il server **chiude la porta 3240 alla rete** con una regola
del firewall («LanUSB USB-IP solo tunnel», tolta alla disinstallazione): il
tunnel arriva da 127.0.0.1, che il firewall non filtra. Su Debian con `ufw`
o `firewalld` attivi si apre la 7343 al posto della 3240. Resta comunque il
controllo di sempre: un collegamento USB/IP che non è del titolare viene
staccato.

Un server aggiornato e un client ancora vecchia: il client si
allinea da sola entro un minuto; nel frattempo non può collegare in USB
fisico. Un server vecchio (che non offre il tunnel) e un client
nuova: si usa il collegamento diretto di prima.

## Fuori dal laboratorio: VPN (dalla 0.3.6)

LanUSB funziona anche attraverso una VPN, per esempio da casa verso il
laboratorio:

- **Tailscale**: basta che server e client siano nella stessa rete
  Tailscale. Il firewall di LanUSB accetta già i suoi indirizzi.
- **WireGuard o altre VPN**: sul server, da amministratore,
  `lanusb system setup --vpn-network 10.8.0.0/24` con la rete della VPN.
- La ricerca automatica non attraversa le VPN: il server si indica una volta
  per indirizzo (`lanusb pair 100.101.102.103`, oppure «Indica a mano…» nella
  pagina Server). Abbinamento, approvazione e tunnel cifrato restano gli
  stessi.
- Il USB fisico su VPN funziona, ma la latenza conta: per scanner e
  stampanti meglio AutoShare, che manda solo i risultati.

## Preferiti e «Scollega tutto» (dalla 0.3.6)

- **☆ Preferito** sulla scheda di un dispositivo (o `lanusb favorites --add
  NOME`): questo PC lo collega in USB fisico a ogni accesso e lo ricollega
  se cade (rete, server riavviato, passaggio a un altro client e ritorno).
  Tre tentativi ravvicinati, poi un nuovo giro ogni cinque minuti. I
  preferiti sono di ogni utente.
- **Scollega tutto**: pulsante nella pagina Dispositivi, voce nel menu
  dell'icona, una combinazione di tasti da qualunque programma (se scelta
  in Impostazioni → Scorciatoie, es. Ctrl+Alt+Maiusc+U) o
  `lanusb disconnect-all`. Rilascia tutti i dispositivi presi da questo PC
  e mette in pausa i preferiti fino al prossimo accesso o a «Riprendi i
  preferiti».

## Impostazioni dei dispositivi dai client (dalla 0.4.3)

![Impostazioni di un dispositivo aperte da un client](img/pc-impostazioni-dispositivo.png)

«Impostazioni…» c'è su ogni dispositivo anche nei client. Non è una
configurazione del client: apre quella **del server** e manda lì le
modifiche, che valgono per tutti.

- Solo client abbinati e approvati, mai i telefoni; nel log del server
  resta scritto quale client ha cambiato cosa.
- Un client escluso da un dispositivo non può cambiarne le impostazioni.
- I **programmi remoti** nuovi (o un altro eseguibile) si aggiungono solo
  dal PC server: un client non può far aprire al server un programma a sua
  scelta.
- Si spegne dal server, con effetto immediato: pagina «Server» → «Impostazioni
  dei dispositivi dai client».

## Limiti da sapere

- **Il traffico di controllo (porta 7340) non è cifrato:** l'abbinamento
  impedisce a un PC non approvato di usare il sistema, ma richieste e
  risposte (elenco dispositivi, code, file delle cartelle di scambio) si
  vedono in rete. Il traffico USB dei dispositivi invece passa dal tunnel
  cifrato. Su una rete condivisa con estranei conviene comunque una rete
  separata (VLAN) per i PC del laboratorio.
- **Debian come server senza firewall attivo:** la porta 3240 resta
  raggiungibile; vale il distacco dei collegamenti non autorizzati.
- **Chiave del PC:** sta in `identity.json` nella cartella dati di LanUSB.
  - È leggibile dagli utenti del PC, perché la riga di comando e l'agente la usano. L'unità di fiducia è quindi il PC, non il singolo utente.
  - La disinstallazione la cancella con il resto.

## File

| File | Dove | Contenuto |
|---|---|---|
| `identity.json` | ogni PC | chiave del PC (l'identificativo ne deriva) |
| `clients.json` | server | client: chiave, nome, stato, codice, ultimo indirizzo e contatto |
| `servers.json` | client | server abbinati: chiave fissata, nome, ultimo indirizzo, ultimo usato |

Cartella dati:

- Windows: `C:\ProgramData\LanUSB`;
- Debian: `/var/lib/lanusb`;
- macOS: `/Library/Application Support/LanUSB`.

## Ricerca dei server

1. Broadcast UDP sulla porta 7341 (risposta firmata sulla 7342).
2. Se nessuno risponde (router, switch o Wi-Fi che filtrano il broadcast):
   ricerca diretta dei PC della propria rete sulla porta 7340 (al più 1022
   indirizzi per scheda, 128 alla volta), con la stessa verifica della
   firma.
3. Altrimenti «Indica a mano…» con nome o indirizzo.

## Firewall

L'installazione apre queste porte e le richiude alla disinstallazione:

- **Windows:**
  - una regola per `lanusb.exe` e una per `lanusbw.exe` (servizio e agente);
  - valgono per ogni tipo di rete (nei laboratori Windows segna spesso la
    rete come «pubblica») ma accettano solo i PC della rete locale
    (`remoteip=localsubnet`), quelli della stessa rete **Tailscale**
    (100.64.0.0/10, fd7a:115c:a1e0::/48) e le reti VPN indicate con
    `lanusb system setup --vpn-network 10.8.0.0/24` (WireGuard e simili;
    ripetibile, ricordato per gli aggiornamenti); le regole delle versioni
    precedenti si aggiornano da sole all'aggiornamento o con «Ripara»;
  - sul server una regola di **blocco** della porta USB/IP 3240 dalla
    rete (si passa solo dal tunnel cifrato).
- **Debian, se ufw o firewalld sono attivi:**
  - server: 7340/tcp, 7343/tcp (tunnel USB/IP), 7341/udp;
  - client: 7340/tcp, 7342/udp.
