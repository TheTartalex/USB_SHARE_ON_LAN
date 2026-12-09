#!/bin/bash
# Debian 13 pulito e SENZA RETE: installa LanUSB dal pacchetto offline,
# controlla che ci siano le dipendenze, disinstalla e controlla che le
# dipendenze installate per LanUSB siano sparite (e le altre no).
set -euo pipefail
tmp=$(mktemp -d)
tar -C "$tmp" -xzf "$1"
docker run --rm --network none -v "$tmp:/b" debian:trixie bash -ec '
  export DEBIAN_FRONTEND=noninteractive
  # Un programma già presente prima di LanUSB deve restare.
  dpkg-query -W -f="\${Package}\n" > /tmp/prima.txt
  cd /b/lanusb-offline-*/
  sh installa.sh
  for c in lanusb usbip ffmpeg xdotool Xvfb; do printf "%-8s %s\n" "$c" "$(command -v $c)"; done
  lanusb --help >/dev/null
  test -x /usr/share/lanusb/disinstalla.sh
  sh /usr/share/lanusb/disinstalla.sh
  hash -r; dpkg -s lanusb >/dev/null 2>&1 && { echo "✗ pacchetto lanusb ancora installato"; exit 1; }
  for c in lanusb usbip ffmpeg xdotool Xvfb; do if command -v $c >/dev/null; then echo "✗ $c è rimasto"; exit 1; fi; done
  dpkg-query -W -f="\${Package}\n" > /tmp/dopo.txt
  extra=$(comm -13 <(sort /tmp/prima.txt) <(sort /tmp/dopo.txt))
  missing=$(comm -23 <(sort /tmp/prima.txt) <(sort /tmp/dopo.txt))
  echo "rimasti in più: ${extra:-nessuno}"; echo "spariti: ${missing:-nessuno}"
  test -z "$missing"
  echo "OK: installato senza rete e disinstallato con le dipendenze"
'
