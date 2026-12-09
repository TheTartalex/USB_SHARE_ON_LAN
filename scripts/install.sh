#!/bin/sh
# LanUSB: installazione con un comando su Debian 13, Raspberry Pi OS
# (Trixie) e derivate con il pacchetto usbip (amd64, arm64, armhf).
#
#   curl -fsSL https://raw.githubusercontent.com/TheTartalex/USB_SHARE_ON_LAN/main/scripts/install.sh | sudo sh
#   curl -fsSL .../install.sh | sudo sh -s -- --role client --server pc-lab
#
# Scarica l'ultima versione da GitHub, controlla l'impronta SHA-256 con
# SHA256SUMS.txt, installa il pacchetto .deb e configura il PC (server di
# predefinito). Rimuovere: sudo apt remove lanusb (rimette il sistema com'era).
set -eu

REPO="TheTartalex/USB_SHARE_ON_LAN"
ROLE="server"
SERVER=""
WANT=""

usage() {
    cat <<'TXT'
Uso: install.sh [--role server|client|both] [--server NOME] [--version X.Y.Z]
  --role     server (predefinito): i dispositivi USB sono collegati qui
             client: usa i dispositivi di un server; both: entrambi
  --server   per i client: nome o indirizzo del server (vuoto = cerca in rete)
  --version  versione da installare (predefinita: l'ultima)
TXT
}

while [ $# -gt 0 ]; do
    case "$1" in
        --role) ROLE="${2:-}"; shift 2 ;;
        --server) SERVER="${2:-}"; shift 2 ;;
        --version) WANT="${2:-}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Opzione sconosciuta: $1" >&2; usage >&2; exit 2 ;;
    esac
done

case "$ROLE" in server|client|both) ;; *) echo "Ruolo non valido: $ROLE" >&2; exit 2 ;; esac
[ "$(id -u)" -eq 0 ] || { echo "Serve l'amministratore: rilancia con sudo." >&2; exit 1; }
if ! command -v dpkg >/dev/null 2>&1 || ! command -v apt-get >/dev/null 2>&1; then
    echo "Serve un sistema Debian o derivato (dpkg, apt)." >&2
    exit 1
fi

ARCH="$(dpkg --print-architecture)"
case "$ARCH" in amd64|arm64|armhf) ;; *) echo "Architettura non supportata: $ARCH (servono amd64, arm64 o armhf)." >&2; exit 1 ;; esac

# Il pacchetto è compilato per Debian 13 / Ubuntu 24.04 o più recenti
# (in una sottoshell: os-release definisce anche VERSION e altre variabili).
if [ -r /etc/os-release ]; then
    (
        # shellcheck disable=SC1091
        . /etc/os-release
        MAJOR="${VERSION_ID%%.*}"
        case "${ID:-}" in
            debian|raspbian) [ "${MAJOR:-0}" -ge 13 ] 2>/dev/null || echo "Attenzione: ${PRETTY_NAME:-sistema} è più vecchio di Debian 13: LanUSB potrebbe non avviarsi." >&2 ;;
            ubuntu) [ "${MAJOR:-0}" -ge 24 ] 2>/dev/null || echo "Attenzione: ${PRETTY_NAME:-sistema} è più vecchio di Ubuntu 24.04: LanUSB potrebbe non avviarsi." >&2 ;;
        esac
    )
fi

fetch() {
    if command -v curl >/dev/null 2>&1; then curl -fsSL --retry 3 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then wget -q -O "$2" "$1"
    else echo "Serve curl o wget." >&2; exit 1; fi
}

if [ -n "$WANT" ]; then
    BASE="https://github.com/$REPO/releases/download/v$WANT"
else
    BASE="https://github.com/$REPO/releases/latest/download"
fi

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
echo "Scarico l'elenco delle impronte…"
fetch "$BASE/SHA256SUMS.txt" "$TMP/SHA256SUMS.txt"
LINE="$(grep -E " \*?lanusb_[0-9][^ ]*_${ARCH}\.deb$" "$TMP/SHA256SUMS.txt" | head -n1 || true)"
[ -n "$LINE" ] || { echo "Nessun pacchetto per $ARCH in questa versione." >&2; exit 1; }
DEB="$(echo "$LINE" | awk '{print $2}' | tr -d '*')"
echo "Scarico $DEB…"
fetch "$BASE/$DEB" "$TMP/$DEB"
(cd "$TMP" && echo "$LINE" | sha256sum -c -) || { echo "Impronta SHA-256 diversa: pacchetto non installato." >&2; exit 1; }

# Risposte alle domande del pacchetto (ruolo e server).
echo "lanusb lanusb/role select $ROLE" | debconf-set-selections
echo "lanusb lanusb/server string $SERVER" | debconf-set-selections

apt-get update -qq || true
DEBIAN_FRONTEND=noninteractive apt-get install -y "$TMP/$DEB"

echo
lanusb --version 2>/dev/null || true
case "$ROLE" in
    server|both) echo "Fatto. Collega i dispositivi USB a questo PC; dai client: lanusb devices --server $(hostname)" ;;
    client) echo "Fatto. Elenco dei dispositivi: lanusb devices" ;;
esac
echo "Stato e consigli: lanusb doctor"
