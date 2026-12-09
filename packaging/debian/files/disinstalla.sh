#!/bin/sh
# Disinstalla LanUSB e i programmi installati insieme a lui (ffmpeg, usbip,
# Xvfb...), solo se nessun altro programma li usa. Quelli che c'erano già
# prima restano.   Uso: sudo sh /usr/share/lanusb/disinstalla.sh
set -eu
[ "$(id -u)" -eq 0 ] || exec sudo sh "$0" "$@"
# Si lavora su una copia: questo file sparisce con il pacchetto.
case "$0" in
/tmp/lanusb-disinstalla.*) ;;
*) T=$(mktemp /tmp/lanusb-disinstalla.XXXXXX); cp "$0" "$T"; exec sh "$T" "$@" ;;
esac
export DEBIAN_FRONTEND=noninteractive

# Pacchetti che apt ha installato in automatico insieme a LanUSB (dal suo
# registro: "Install: lanusb:amd64 (…), ffmpeg:amd64 (…, automatic), …").
deps=$(for f in /var/log/apt/history.log*; do [ -e "$f" ] && zcat -f "$f"; done 2>/dev/null |
    awk '/^Install: / && /(^|[ ,])lanusb:/ { n = split(substr($0, 10), a, /\), /); for (i = 1; i <= n; i++) if (a[i] ~ /automatic/) { sub(/ \(.*/, "", a[i]); sub(/^ +/, "", a[i]); print a[i] } }' | sort -u)

# LanUSB (il pacchetto rimette anche il sistema com'era).
if dpkg-query -W -f='${Status}' lanusb 2>/dev/null | grep -q "install ok"; then
    apt-get purge -y lanusb
fi

# Delle sue dipendenze, solo quelle che ora non servono a nessun altro.
orphans=$(apt-get -s autoremove 2>/dev/null | awk '/^Remv /{ print $2 }')
remove=""
for p in $deps; do
    base=${p%%:*}
    if printf '%s\n' "$orphans" | grep -qx -e "$base" -e "$p"; then remove="$remove $p"; fi
done
if [ -n "$remove" ]; then
    echo "Tolgo i programmi installati per LanUSB:$remove"
    # shellcheck disable=SC2086
    apt-get purge -y $remove
else
    echo "Nessun programma da togliere oltre a LanUSB."
fi
rm -f "$0"
