#!/bin/sh
# Installa LanUSB senza Internet su Debian 13 (trixie), con tutti i
# programmi che servono, presi dalla cartella "debs" accanto a questo file.
#   Uso: sudo sh installa.sh
# Per disinstallare (anche le dipendenze installate qui):
#   sudo sh /usr/share/lanusb/disinstalla.sh
set -eu
[ "$(id -u)" -eq 0 ] || exec sudo sh "$0" "$@"
HERE=$(cd "$(dirname "$0")" && pwd)
case "$HERE" in *" "*) echo "Sposta la cartella in un percorso senza spazi (es. /tmp/lanusb)."; exit 1 ;; esac
LIST=$(mktemp); PARTS=$(mktemp -d)
trap 'rm -rf "$LIST" "$PARTS"' EXIT
echo "deb [trusted=yes] file:$HERE/debs ./" > "$LIST"
# Solo l'archivio locale: niente rete. Gli elenchi degli altri archivi restano.
# apt legge i file come root: la cartella può stare anche nella home (privata).
set -- -o "Dir::Etc::SourceList=$LIST" -o "Dir::Etc::SourceParts=$PARTS" -o APT::Get::List-Cleanup=false -o APT::Sandbox::User=root
apt-get "$@" update
apt-get "$@" install -y lanusb
echo "LanUSB installato. Apri «LanUSB» dal menu delle applicazioni."
