#!/bin/sh
# Avvio del container: moduli USB/IP, demone usbipd, poi il servizio LanUSB.
set -e
if ! modprobe usbip-host 2>/dev/null; then
    grep -q '^usbip_host ' /proc/modules 2>/dev/null \
        || echo "LanUSB: modulo usbip-host non caricato. Sull'host: sudo modprobe usbip-host (e /lib/modules montato nel container)." >&2
fi
modprobe vhci-hcd 2>/dev/null || true
if ! pgrep -x usbipd >/dev/null 2>&1; then
    usbipd -D || echo "LanUSB: usbipd non avviato (manca il modulo usbip-host?)." >&2
fi
[ $# -gt 0 ] || set -- service
exec /usr/bin/lanusb "$@"
