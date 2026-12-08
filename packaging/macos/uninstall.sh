#!/bin/sh
# Disinstallazione completa di LanUSB dal Mac: rimette il sistema com'era e
# cancella programma, servizi, dati, impostazioni, icone e registri di tutti
# gli utenti. Lanciato da "Disinstalla LanUSB.app" (chiede la password
# dell'amministratore) o da Terminale con sudo.
set -u
BIN=/Applications/LanUSB.app/Contents/MacOS/lanusb
launchctl bootout system/local.lanusb.service 2>/dev/null || true
for uid in $(dscl . -list /Users UniqueID | awk '$2 >= 500 {print $2}'); do
    launchctl bootout "gui/$uid/local.lanusb.agent" 2>/dev/null || true
done
pkill -x lanusb 2>/dev/null || true
[ -x "$BIN" ] && "$BIN" system revert --purge || true
rm -f /Library/LaunchDaemons/local.lanusb.service.plist /Library/LaunchAgents/local.lanusb.agent.plist
rm -rf "/Library/Application Support/LanUSB" /Library/Logs/LanUSB /Library/Caches/LanUSB
for home in /Users/*; do
    rm -rf "$home/Library/Application Support/LanUSB" "$home/Library/Caches/LanUSB" "$home/Library/Logs/LanUSB" \
           "$home/Library/Preferences/local.lanusb.plist" "$home/Applications/LanUSB"
done
rm -rf /Applications/LanUSB.app "/Applications/Disinstalla LanUSB.app"
pkgutil --forget local.lanusb.pkg >/dev/null 2>&1 || true
echo "LanUSB è stato rimosso."
