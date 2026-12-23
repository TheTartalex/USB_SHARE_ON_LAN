# Pacchetto dei log (dalla 0.4.3)

Un solo file ZIP con i log del server e di **tutti i client accesi**, da
guardare quando qualcosa non va. Si crea da uno qualunque dei PC.

## Crearlo

- Finestra di LanUSB, sul server o su un client: «Impostazioni» →
  «Pacchetto dei log» → **Crea pacchetto dei log…**
- Riga di comando: `lanusb logs pack` (anche su un server Debian senza
  finestra; `--out FILE`, `--no-send`).

Il server chiede i log a tutti i client in ascolto e aspetta al massimo
mezzo minuto. Nello ZIP:

| Cartella | Contenuto |
|---|---|
| `LEGGIMI.txt` | chi ha risposto e chi no (PC spenti o con una versione prima della 0.4.3) |
| `server/` | log del servizio, diagnostica, impostazioni dei dispositivi |
| `pc-NOME/` | log di quel client (ultime 72 ore), diagnostica, versione |

Il server tiene gli ultimi 5 pacchetti in `log-pacchetti`, nella cartella dei
dati.

## Inviarlo da solo

Il server può caricare ogni pacchetto in un repository **privato** di
GitHub. Si imposta una volta, solo sul server (pagina «Server» → «Invio dei
log»):

1. crea un repository privato, per esempio `LanUSB-log`;
2. crea un token *fine-grained* («Settings» → «Developer settings» →
   «Fine-grained tokens») con «Only select repositories» → solo quel
   repository, e permesso «Contents» → «Read and write»;
3. scrivi repository e token e premi «Prova e salva»: LanUSB controlla che
   il repository sia privato e che il token possa scriverci.

Senza finestra: `lanusb logs dest NOME/LanUSB-log --auto daily` (il token
viene chiesto dopo, così non resta nella cronologia dei comandi);
`lanusb logs dest --remove` lo toglie.

Da lì ogni pacchetto creato, da qualunque PC, viene anche inviato. Con
«Invio automatico» il server ne crea e manda uno ogni giorno o ogni
settimana. Quando il token scade l'invio si ferma: il motivo si legge
nella finestra del pacchetto e nel log del server.

## Riservatezza

- Prima di lasciare il PC i log vengono ripuliti: **nomi utente nei
  percorsi, indirizzi e-mail e token**.
- Restano nomi dei PC, indirizzi della rete locale, nomi dei dispositivi e
  dei lavori di stampa: servono a capire i problemi. Per questo un
  repository **pubblico viene rifiutato**, e il controllo si ripete a ogni
  invio.
- Il token sta solo sul server, in un file leggibile solo dagli
  amministratori (`log-invio.json`). Nessuna API lo restituisce; non entra
  nei backup né nei pacchetti.
- Un client manda i suoi log solo al server a cui è abbinato.
- Il server può togliere ai client la creazione del pacchetto e le
  impostazioni dei dispositivi: pagina «Server» → «Impostazioni dei
  dispositivi dai client».
