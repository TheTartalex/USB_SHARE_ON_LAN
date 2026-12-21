#!/bin/sh
# Installa LanUSB senza Internet su Debian 13 (trixie), con tutti i
# programmi che servono, presi dalla cartella "debs" accanto a questo file.
#   Uso: sudo sh installa.sh
# Per disinstallare (anche le dipendenze installate qui):
#   sudo sh /usr/share/lanusb/disinstalla.sh
set -eu
[ "$(id -u)" -eq 0 ] || exec sudo sh "$0" "$@"
HERE=$(cd "$(dirname "$0")" && pwd)
# Copia in una cartella di sistema leggibile da apt (la home può essere privata).
REPO=/var/cache/lanusb-offline
LIST=/etc/apt/sources.list.d/lanusb-offline.list
trap 'rm -rf "$REPO" "$LIST"' EXIT
rm -rf "$REPO"; mkdir -p "$REPO"
cp "$HERE"/debs/* "$REPO/"
chmod -R a+rX "$REPO"
echo "deb [trusted=yes] file:$REPO ./" > "$LIST"
# Solo questo archivio: niente rete. Gli elenchi degli altri archivi restano.
apt-get update -o Dir::Etc::sourcelist=sources.list.d/lanusb-offline.list -o Dir::Etc::sourceparts=- -o APT::Get::List-Cleanup=0
DEBIAN_FRONTEND=${DEBIAN_FRONTEND:-} apt-get install -y lanusb
echo "LanUSB installato. Apri «LanUSB» dall'elenco delle applicazioni."
lanusb system autostart 2>/dev/null || true
echo "Per cambiare ruolo (client, server, entrambi): sudo dpkg-reconfigure lanusb"
