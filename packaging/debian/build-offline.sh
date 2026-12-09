#!/bin/sh
# Pacchetto per installare senza Internet su Debian 13: il .deb di LanUSB
# con tutte le dipendenze (e i programmi consigliati), scaricati in un
# Debian 13 minimo, più installa.sh.
#   build-offline.sh <lanusb_X_ARCH.deb> <cartella di uscita>   (serve docker)
# PLATFORM=linux/arm/v7 per un'architettura diversa da quella del PC (con qemu).
set -eu
DEB=$(realpath "$1"); OUT=$(realpath -m "$2")
HERE=$(cd "$(dirname "$0")" && pwd)
NAME=$(basename "$DEB" .deb | sed 's/^lanusb_/lanusb-offline-debian13_/')
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/$NAME/debs" "$OUT"
cp "$DEB" "$WORK/$NAME/debs/"
docker run --rm ${PLATFORM:+--platform "$PLATFORM"} -v "$WORK/$NAME/debs:/debs" -e UID_GID="$(id -u):$(id -g)" debian:trixie sh -ec '
  export DEBIAN_FRONTEND=noninteractive
  index() { cd /debs; for f in *.deb; do dpkg-deb -f "$f"; echo "Filename: ./$f"; echo "Size: $(stat -c%s "$f")"; echo "SHA256: $(sha256sum "$f" | cut -d" " -f1)"; echo; done > Packages; gzip -9kf Packages; }
  index
  echo "deb [trusted=yes] file:/debs ./" > /etc/apt/sources.list.d/lanusb.list
  apt-get update -qq
  mkdir -p /tmp/arch/partial
  apt-get install --download-only -y -qq -o Dir::Cache::archives=/tmp/arch lanusb
  cp /tmp/arch/*.deb /debs/
  index
  chown -R "$UID_GID" /debs
'
install -m755 "$HERE/offline/installa.sh" "$WORK/$NAME/installa.sh"
install -m644 "$HERE/../windows/third-party.txt" "$WORK/$NAME/LICENZE-TERZE-PARTI.txt"
echo "$(ls "$WORK/$NAME/debs" | grep -c '\.deb$') pacchetti, $(du -sh "$WORK/$NAME/debs" | cut -f1)"
tar -C "$WORK" -czf "$OUT/$NAME.tar.gz" "$NAME"
ls -l "$OUT/$NAME.tar.gz"
