# Homelab: installazione in una riga, Docker, API e assistenti

## Installazione in una riga (Debian, Ubuntu, Raspberry Pi OS)

```sh
curl -fsSL https://raw.githubusercontent.com/TheTartalex/USB_SHARE_ON_LAN/main/scripts/install.sh | sudo sh
```

Lo script:

1. scarica il pacchetto `.deb` dell'ultima versione per l'architettura del
   sistema (amd64, arm64, armhf);
2. ne verifica l'impronta con `SHA256SUMS.txt`;
3. lo installa con `apt` senza fare domande.

Opzioni (dopo `sh -s --`):

```sh
# Server (predefinito): condivide le USB di questa macchina
curl -fsSL …/install.sh | sudo sh -s -- --role server
# Client: usa le USB di un altro server (es. OctoPrint su un Raspberry)
curl -fsSL …/install.sh | sudo sh -s -- --role client --server nas.local
# Entrambi, versione precisa
curl -fsSL …/install.sh | sudo sh -s -- --role both --version 0.3.7
```

Gli aggiornamenti arrivano poi da soli, come per le altre installazioni
(vedi [INSTALLAZIONE](INSTALLAZIONE.md)).

## Docker

Nel repository c'è `docker/compose.yaml`:

```sh
git clone https://github.com/TheTartalex/USB_SHARE_ON_LAN
cd USB_SHARE_ON_LAN/docker
docker compose up -d --build
```

Il contenitore:

- usa la rete dell'host (`network_mode: host`), perché la ricerca dei
  server e USB/IP lavorano sulla rete locale;
- è `privileged` e vede `/dev/bus/usb` e `/lib/modules` (sola lettura);
- carica i moduli `usbip-host` e `vhci-hcd` del kernel dell'host e avvia
  `usbipd`. L'host deve avere quei moduli: `linux-tools`/`usbip` su
  Debian/Ubuntu, già presenti su Proxmox e Unraid recenti;
- tiene configurazione e abbinamenti nei volumi `lanusb-data` e
  `lanusb-config`.

Comandi dentro il contenitore:

```sh
docker compose exec lanusb lanusb devices
docker compose exec lanusb lanusb clients list
docker compose exec lanusb lanusb clients accept pc-officina
```

Su Proxmox installa LanUSB **sull'host** (pacchetto `.deb` o script) oppure
in una VM a cui passi il controller USB. Un container LXC non privilegiato
non può usare USB/IP.

## API di automazione

L'agente di LanUSB (quello che parte all'accesso sul PC client) apre
un'API HTTP locale. Serve a Home Assistant, Node-RED, script e assistenti
IA per collegare e scollegare dispositivi.

Indirizzo e token:

```sh
lanusb automation
# URL:   http://127.0.0.1:7344/api/v1/status
# Token: 3f9c…
```

- **Dalla 0.4.13 l'API parte solo se la usi**: la accende il primo `lanusb automation`,
  o il server MCP, entro pochi secondi. `lanusb automation --off` la spegne. Dove
  c'era già resta accesa per un mese; se in quel mese qualcuno la chiama, resta.
- Il token si crea da solo al primo avvio. Sta in `automation.json` nella
  cartella utente di LanUSB: `%LOCALAPPDATA%\LanUSB` su Windows,
  `~/.local/state/lanusb` su Linux, `~/Library/Application Support/LanUSB`
  su macOS. Il file è leggibile solo da te.
- Per default l'API risponde **solo da questo PC**. Per Home Assistant su
  un'altra macchina: `lanusb automation --lan on`.
- Nuovo token: `lanusb automation --new-token`.
- Se la porta 7344 è occupata usa la prima libera fino a 7363.
  `lanusb automation` mostra quella effettiva.

Ogni richiesta vuole l'intestazione `Authorization: Bearer <token>`.

| Metodo | Percorso | Corpo / parametri | Cosa fa |
|---|---|---|---|
| GET | `/api/v1/status` | — | Dispositivi collegati da qui, preferiti, streaming |
| GET | `/api/v1/devices` | `?server=nas` (facoltativo) | Dispositivi del server, con chi li usa |
| GET | `/api/v1/favorites` | — | Preferiti e se sono in pausa |
| POST | `/api/v1/favorites` | `{"device":"DualSense","on":true,"stream_only":true}` | Aggiunge o toglie un preferito |
| POST | `/api/v1/connect` | `{"device":"Prusa","server":"nas"}` | Collega in USB fisico (202) |
| POST | `/api/v1/disconnect` | `{"device":"Prusa"}` oppure `{"all":true}` | Scollega uno o tutti |
| GET | `/api/v1/stream` | — | Stato dello streaming di giochi |
| POST | `/api/v1/stream` | `{"active":true,"provider":"parsec","minutes":240}` | Segnala inizio o fine dello streaming |
| GET | `/api/v1/printer` | `?device=Epson&server=nas` | Stampante AutoShare: stato, materiali, avvisi (`needs_attention`) |
| POST | `/api/v1/camera` | `{"device":"Nikon","action":"list"}`, `"shoot"`, `"new"` oppure `"settings"` (con `"changes":{"iso":"400"}`) | Fotocamera AutoShare: elenco foto, scatto salvato in Immagini/LanUSB, foto nuove scaricate lì, impostazioni di scatto |

`device` accetta il nome, una parte del nome o la chiave del dispositivo.
`server` si può omettere: vale il server usato per ultimo o l'unico
abbinato. `{"all":true}` fa come «Scollega tutto»: mette in pausa anche i
preferiti fino al prossimo accesso.

Prova veloce:

```sh
TOKEN=…   # da «lanusb automation»
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:7344/api/v1/status
curl -s -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
     -d '{"device":"Prusa"}' http://127.0.0.1:7344/api/v1/connect
```

### Home Assistant

In `configuration.yaml`, con il token in `secrets.yaml` (`lanusb_auth:
"Bearer 3f9c…"`) e il PC client raggiungibile come `pc-officina`:

```yaml
rest_command:
  lanusb_connect:
    url: "http://pc-officina:7344/api/v1/connect"
    method: post
    headers:
      Authorization: !secret lanusb_auth
    content_type: application/json
    payload: '{"device": "{{ device }}"}'
  lanusb_disconnect:
    url: "http://pc-officina:7344/api/v1/disconnect"
    method: post
    headers:
      Authorization: !secret lanusb_auth
    content_type: application/json
    payload: '{"device": "{{ device }}"}'

sensor:
  - platform: rest
    name: LanUSB collegati
    resource: "http://pc-officina:7344/api/v1/status"
    headers:
      Authorization: !secret lanusb_auth
    value_template: "{{ value_json.connected_count }}"
    json_attributes:
      - connected
      - stream
    scan_interval: 30
```

Automazione d'esempio: a stampa finita (integrazione OctoPrint o Prusa),
rilascia la stampante così la può prendere un altro PC.

```yaml
automation:
  - alias: Rilascia la Prusa a fine stampa
    trigger:
      - platform: state
        entity_id: binary_sensor.octoprint_printing
        to: "off"
        for: "00:05:00"
    action:
      - service: rest_command.lanusb_disconnect
        data:
          device: Prusa
```

## Server MCP per assistenti IA

`lanusb mcp` è un server [MCP](https://modelcontextprotocol.io) su
stdio. Un assistente (Claude Desktop, Claude Code, altri client MCP) può
così vedere e collegare i dispositivi USB del laboratorio. Parla con l'API
qui sopra, quindi l'agente di LanUSB deve essere avviato.

Strumenti:

| Strumento | Cosa fa |
|---|---|
| `status` | Dispositivi collegati, preferiti, streaming |
| `list_devices` | Dispositivi del server e chi li usa |
| `connect` | Collega un dispositivo a questo PC |
| `disconnect` | Scollega un dispositivo o tutti |
| `set_favorite` | Aggiunge o toglie un preferito (anche «solo in streaming») |
| `stream` | Segnala inizio o fine dello streaming di giochi |
| `printer_status` | Stato di una stampante condivisa: materiali e avvisi (carta finita, sportello aperto…) |
| `camera` | Fotocamera condivisa: elenco delle foto, scatto salvato su questo PC, scarico delle foto nuove, impostazioni di scatto |

Configurazione per Claude Desktop (`claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "lanusb": {
      "command": "C:\\Program Files\\LanUSB\\lanusb.exe",
      "args": ["mcp"]
    }
  }
}
```

Claude Code:

```sh
claude mcp add lanusb -- lanusb mcp
```

Il server MCP legge il token da solo: non va scritto nella configurazione.
