# Telefoni e tablet (dalla 0.4)

Una pagina web del server, aperta dal browser del telefono o del tablet, solo
in rete locale (o VPN privata/Tailscale). Non serve installare nessuna app.

![File condivisi, webcam del server e fotocamera del telefono](img/telefoni.png)

## Come si collega un telefono

1. Sul PC server: LanUSB → **Client** → sezione «Telefoni e tablet». C'è un
   QR code con l'indirizzo `http://<IP del server>:7340/m/`.
2. Il telefono inquadra il QR code, sceglie un nome e tocca «Chiedi l'accesso».
   Compare un codice di 4 cifre.
3. Sul server compare la richiesta (finestra di domanda e numero rosso su
   «Client»): se il codice è lo stesso, **Accetta** (per sempre) oppure
   **Ospite…** (accesso a tempo, per esempio 4 ore).

![Richiesta di accesso dal telefono e codice da confrontare](img/abbinamento.png)

![Sul server: QR code, impronta del certificato e telefoni (in attesa, ospite, accettato)](img/pc-telefoni.png)

Il telefono riceve un cookie valido solo per la pagina: può usare i file
condivisi e i flussi dal vivo, nient'altro dell'API (niente impostazioni,
niente USB, niente programmi remoti). «Rimuovi» o «Rifiuta» tolgono
l'accesso subito.

## Cosa si può fare

- **Condivisi**: file scambiati ad alta velocità con il server e le altre
  postazioni (cartella `condivisi` nella cartella dei dati del server).
  Caricamenti a blocchi da 16 MB che riprendono da dove si erano fermati;
  download riprendibili. Sui PC la stessa cartella è nella pagina «Condivisi».
- **Guarda**: webcam e microfoni condivisi dal server (AutoShare) e quelli
  degli altri telefoni.
- **Manda**: fotocamera (480p/720p/1080p, anteriore o posteriore, fino a 25
  immagini al secondo) e microfono del telefono. Diventano una webcam e un
  microfono del server: ogni PC li trova in «Dispositivi» come
  «Fotocamera – nome del telefono» e li usa come webcam e microfono virtuali
  (Teams, Zoom, OBS), con gli stessi comandi delle webcam USB.

![Fotocamera e microfono del telefono tra i dispositivi del server](img/pc-telefono-dispositivi.png)

![Pagina «Condivisi» sul PC](img/pc-condivisi.png)

### Dalla 0.4.5

- **Invia**: file, foto e testi a un PC preciso, e quelli che un PC manda al
  telefono; stampa delle foto; appunti condivisi con i PC che hanno scelto
  questo telefono.
- **Guarda → Foto in studio**: mentre si scatta con la fotocamera collegata al
  server, ogni foto compare a tutto schermo sul tablet del cliente, che mette il
  cuore a quelle che vuole (vedi
  [Scatto in studio](FUNZIONI.md#scatto-in-studio)).
- **Guarda → Dispositivi adesso**: quali dispositivi sono liberi, chi li sta usando,
  quanti aspettano e quali sono fuori orario.
- **Guarda → Programmi** (dalla 0.4.9): la finestra dei programmi che un PC ha
  scelto di mostrare, dal vivo e **solo da guardare**. Due dita o due tocchi
  ingrandiscono, un dito sposta l'immagine. Si scelgono sul PC, in LanUSB →
  Strumenti → «Programmi sul telefono» ([come](FUNZIONI.md#programmi-sul-telefono)).
- **Comanda**: il telefono fa da mouse e tastiera per un PC. Un dito muove il
  puntatore, un tocco è un clic, due dita sono la rotella o il tasto destro. Ci
  sono i tasti per presentazioni e musica e una casella per scrivere, anche
  con accenti ed emoji. Dove il browser legge i codici a barre (Chrome su
  Android), ▦ li legge uno dopo l'altro e li scrive nel programma aperto sul PC,
  seguiti da Invio, come un lettore da banco.

  La scheda compare solo se un PC lo permette: su quel PC, LanUSB → Strumenti →
  «Un mouse e una tastiera per più PC», si accende la voce e si tocca il nome del
  telefono sotto «Chi può comandare questo PC».

**Scansiona un documento** (in «Invia»): si fotografa il foglio, anche storto o con
l'ombra della mano; gli angoli si trovano da soli e si correggono col dito, con la
lente. La pagina esce dritta e pulita, a colori, in bianco e nero o com'è; se ne
aggiungono quante servono e parte **un solo PDF** verso i PC scelti, o nei file in
comune se non se ne sceglie nessuno. Con «Stampa le pagine» si fa una fotocopia sulla
stampante scelta più sotto. Raddrizzare e pulire avviene tutto nel telefono.
«Fotografa un foglio» apre la fotocamera dentro la pagina; «Scegli una foto» prende
quelle già fatte.

**Se la fotocamera o il microfono non partono** il telefono li sta negando al browser:
nelle impostazioni del telefono si permettono Fotocamera e Microfono al browser
(Chrome, Safari…), poi si tocca il simbolo a sinistra dell'indirizzo → Autorizzazioni
→ Consenti e si ricarica la pagina. Serve la pagina in HTTPS (qui sotto).

![Documento fotografato, angoli e pagine](img/telefono-documento.png)

## HTTPS e certificato

I browser danno fotocamera e microfono solo alle pagine in HTTPS. Il server
crea una sua autorità di certificazione (10 anni, in `portal/` nella
cartella dei dati) e un certificato per il nome del PC e i suoi indirizzi di
rete locale (rifatto da solo se gli indirizzi cambiano). La pagina in HTTPS
è sulla porta **7346**.
Dalla 0.4.13 quella porta si apre solo se c'è un telefono collegato, o quando
qualcuno apre la pagina dei telefoni: prima non c'è niente in ascolto.

Una volta per telefono:

- **Android**: scarica il certificato dalla pagina → Impostazioni → Sicurezza →
  Altre impostazioni → Installa da memoria (o «Crittografia e credenziali») →
  Certificato CA.
- **iPhone/iPad**: scarica il certificato → Impostazioni → Profilo scaricato →
  Installa; poi Generali → Info → Impostazioni certificati attendibili →
  attiva «LanUSB … CA».

L'impronta del certificato si vede sia sulla pagina del telefono sia nella
pagina «Client» del server: devono coincidere.

## Impostazioni

Nella pagina «Server»: porta della pagina HTTPS (di fabbrica 7346) e
interruttore «Pagina per telefoni e tablet». Il firewall si aggiorna da solo.

## Sicurezza

- Richieste di accesso solo da indirizzi di rete locale, VPN privata o
  Tailscale; al massimo 20 in attesa, scordate dopo un'ora.
- Cookie `HttpOnly`, `SameSite=Strict`; le modifiche portano un'intestazione
  che le pagine di altri siti non possono aggiungere.
- Le webcam e i microfoni del server seguono le stesse regole di «ammessi»
  dei client (il nome del telefono vale come nome del client).
