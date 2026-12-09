# Rete: ricerca dei principali, identità, abbinamento

## In breve

- Ogni PC con LanUSB ha un **identificativo fisso** (es. `6JSE-X57R-CVT2-CEAT`):
  - nasce dalla chiave crittografica del PC, creata all'installazione;
  - **non dipende dall'indirizzo IP né dal nome**, quindi non cambia se il DHCP assegna un indirizzo diverso;
  - cambia solo reinstallando da zero, e in quel caso il PC va riapprovato.
- Le postazioni **trovano da sole** i principali nella rete.
- Una postazione può usare un principale **solo dopo che il principale l'ha approvata**.
- Una postazione si **ricollega sempre all'ultimo principale** usato. Se il principale ha cambiato indirizzo, lo ritrova in rete dal suo identificativo.

## Ricerca automatica

- La postazione manda una domanda in broadcast sulla **porta UDP 7341**, su ogni scheda di rete.
- I principali rispondono alla **porta UDP 7342** della postazione con nome, identificativo, porta e versione.
- La risposta è **firmata** con la chiave del principale sulla sfida casuale della domanda. Così non si può falsificare né riutilizzare.
- La ricerca dura circa 1,5 secondi.
- Per vederla: `lanusb discover`.

La ricerca funziona nella stessa rete locale (stessa sottorete). I broadcast non attraversano i router. Se un principale sta in un'altra sottorete, va indicato una volta per nome o indirizzo (`lanusb pair 192.168.2.10`); dopo, l'identificativo resta lo stesso.

## Scelta del principale

Quando un comando o un'icona non indica il principale, la postazione sceglie così:

1. il principale **usato per ultimo**;
2. altrimenti l'**unico abbinato**;
3. altrimenti, se questo PC è anche principale, **sé stesso**;
4. altrimenti il principale indicato all'installazione;
5. altrimenti si ferma e **mostra i principali trovati in rete** con i loro identificativi, perché l'utente scelga.

Le postazioni **non si abbinano mai da sole a più principali**. All'installazione si può indicare il principale o lasciare il campo vuoto:

- **Principale indicato:** il servizio chiede subito l'abbinamento a quel principale.
- **Campo vuoto e un solo principale in rete:** il servizio chiede l'abbinamento a quello.
- **Campo vuoto e più principali in rete:** il servizio aspetta che l'utente scelga con `lanusb pair <nome>`. Non disturba tutti i principali.

Le icone delle App remote sul desktop puntano all'**identificativo** del principale, non al suo indirizzo. Restano valide anche se il principale cambia IP.

## Abbinamento e approvazione

1. La postazione chiede l'abbinamento. Lo fa da sola dopo l'installazione, oppure con `lanusb pair`.
2. Sul principale compare una finestra con:
   - nome della postazione;
   - identificativo;
   - indirizzo;
   - un **codice di 6 cifre**.

   Lo stesso codice compare sulla postazione (`lanusb pair`). Se coincide, si sta approvando proprio quel PC.
3. **Accetta**: la postazione può usare i dispositivi. **Rifiuta**: non può collegarsi. Senza risposta la richiesta resta in attesa.
4. Dalla riga di comando del principale:
   - `lanusb clients`: elenco con stato e codici;
   - `lanusb clients accept <nome|ID>`;
   - `lanusb clients reject <nome|ID>`: gli accessi in corso finiscono subito;
   - `lanusb clients remove <nome|ID>`: la postazione dovrà chiedere di nuovo;
   - `lanusb clients rename <nome|ID> <nuovo nome>`.

Il **nome della postazione** usato nelle regole dei dispositivi (postazioni ammesse, priorità) è quello registrato sul principale, non quello che la postazione dichiara a ogni richiesta. Una postazione non può fingersi un'altra cambiando il proprio nome.

Se un PC viene reinstallato, la postazione si ripresenta con un identificativo nuovo e lo stesso nome. Approvandola, la vecchia voce con lo stesso nome viene tolta.

## Presentazione reciproca (handshake)

A ogni collegamento:

1. La postazione manda una sfida casuale. Il principale la firma e ne restituisce una sua (`/api/v1/hello`).
2. La postazione verifica:
   - la firma;
   - che la chiave sia **la stessa fissata al primo abbinamento**.

   Se all'indirizzo ricordato risponde un altro PC (impostore, o un indirizzo passato a un altro PC), non lo usa e cerca in rete quello vero.
3. La postazione firma la sfida del principale (`/api/v1/auth`). Il principale verifica la firma con la chiave registrata e controlla che la postazione sia approvata.
4. Il principale dà un **accesso temporaneo** con queste regole:
   - vale **solo dall'indirizzo** che l'ha ottenuto;
   - si rinnova a ogni richiesta e scade dopo 12 ore senza contatti;
   - si annulla subito se la postazione viene rifiutata o tolta;
   - se il principale si riavvia, la postazione si ripresenta da sola.

Ogni richiesta alle API senza un accesso valido riceve "postazione non riconosciuta". Fanno eccezione presentazione e abbinamento, e le richieste dallo stesso PC del principale (l'agente e la riga di comando locale).

## Limiti da sapere

- **Il traffico non è cifrato:**
  - l'abbinamento impedisce a un PC non approvato di usare il sistema, ma non nasconde i dati in transito;
  - lo stesso vale per il protocollo USB/IP (porta 3240), che per sua natura non è cifrato.

  Per un laboratorio in una rete locale propria va bene. Su una rete condivisa con estranei serve una rete separata (VLAN) per i PC del laboratorio.
- **Porta USB/IP 3240:** il principale condivide un dispositivo solo alla postazione a cui l'ha assegnato. Se si collega un altro indirizzo, lo stacca subito: è un controllo già presente prima di questa versione.
- **Chiave del PC:** sta in `identity.json` nella cartella dati di LanUSB.
  - È leggibile dagli utenti del PC, perché la riga di comando e l'agente la usano. L'unità di fiducia è quindi il PC, non il singolo utente.
  - La disinstallazione la cancella con il resto.

## File

| File | Dove | Contenuto |
|---|---|---|
| `identity.json` | ogni PC | chiave del PC (l'identificativo ne deriva) |
| `clients.json` | principale | postazioni: chiave, nome, stato, codice, ultimo indirizzo e contatto |
| `servers.json` | postazione | principali abbinati: chiave fissata, nome, ultimo indirizzo, ultimo usato |

Cartella dati:

- Windows: `C:\ProgramData\LanUSB`;
- Debian: `/var/lib/lanusb`;
- macOS: `/Library/Application Support/LanUSB`.

## Ricerca dei principali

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
    (`remoteip=localsubnet`); le regole delle versioni precedenti, solo per
    reti private, si allargano da sole all'aggiornamento o con «Ripara».
- **Debian, se ufw o firewalld sono attivi:**
  - principale: 7340/tcp, 3240/tcp, 7341/udp;
  - postazione: 7340/tcp, 7342/udp.
