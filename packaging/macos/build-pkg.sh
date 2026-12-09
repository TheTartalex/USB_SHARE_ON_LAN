#!/bin/sh
# Crea LanUSB-<versione>-macos.pkg (Apple Silicon + Intel). Da lanciare su un
# Mac con Rust e gli strumenti di Xcode: build-pkg.sh <versione> <cartella di uscita>
# Con le variabili SIGN_APP / SIGN_PKG (identità Developer ID) firma app e
# pacchetto; senza, il pacchetto va aperto con clic destro › Apri.
set -eu
VERSION="$1"; OUT="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
WORK="$(mktemp -d)"; trap 'rm -rf "$WORK"' EXIT

cd "$ROOT"
rustup target add aarch64-apple-darwin x86_64-apple-darwin >/dev/null
cargo build --release --target aarch64-apple-darwin -p lanusb --bin lanusb
cargo build --release --target x86_64-apple-darwin -p lanusb --bin lanusb

APP="$WORK/root/Applications/LanUSB.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
lipo -create -output "$APP/Contents/MacOS/lanusb" target/aarch64-apple-darwin/release/lanusb target/x86_64-apple-darwin/release/lanusb
# Aprendo l'app dal Finder parte la finestra di LanUSB. Nome diverso da
# «lanusb» anche ignorando maiuscole e minuscole: il disco del Mac non le
# distingue e «LanUSB» sostituirebbe il programma.
cat > "$APP/Contents/MacOS/lanusb-app" <<'SH'
#!/bin/sh
exec "$(dirname "$0")/lanusb" gui
SH
chmod 755 "$APP/Contents/MacOS/lanusb-app"
cp "$HERE/local.lanusb.service.plist" "$HERE/local.lanusb.agent.plist" "$HERE/uninstall.sh" "$APP/Contents/Resources/"
cp packaging/windows/license.txt "$APP/Contents/Resources/LICENZA.txt"
cp packaging/windows/third-party.txt "$APP/Contents/Resources/LICENZE-TERZE-PARTI.txt"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>local.lanusb</string>
<key>CFBundleName</key><string>LanUSB</string>
<key>CFBundleExecutable</key><string>lanusb-app</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST

# "Disinstalla LanUSB.app": chiede la password e lancia uninstall.sh.
osacompile -o "$WORK/root/Applications/Disinstalla LanUSB.app" -e \
  'if button returned of (display dialog "Rimuovere LanUSB da questo Mac? Il sistema torna com'"'"'era e vengono cancellati dati e impostazioni." buttons {"Annulla", "Disinstalla"} default button "Annulla" with icon caution) is "Disinstalla" then do shell script "/bin/sh /Applications/LanUSB.app/Contents/Resources/uninstall.sh" with administrator privileges'

if [ -n "${SIGN_APP:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$SIGN_APP" "$APP/Contents/MacOS/lanusb" "$APP"
fi
mkdir -p "$OUT"
pkgbuild --root "$WORK/root" --identifier local.lanusb.pkg --version "$VERSION" --scripts "$HERE/scripts" --install-location / "$WORK/lanusb.pkg"
if [ -n "${SIGN_PKG:-}" ]; then
  productbuild --package "$WORK/lanusb.pkg" --sign "$SIGN_PKG" "$OUT/LanUSB-$VERSION-macos.pkg"
else
  productbuild --package "$WORK/lanusb.pkg" "$OUT/LanUSB-$VERSION-macos.pkg"
fi

# Controllo: nel pacchetto c'è il programma vero (Apple Silicon + Intel) e parte.
CHECK="$WORK/check"
pkgutil --expand-full "$OUT/LanUSB-$VERSION-macos.pkg" "$CHECK"
BIN=$(find "$CHECK" -path '*LanUSB.app/Contents/MacOS/lanusb' -type f | head -1)
lipo -info "$BIN"
lipo "$BIN" -verify_arch arm64 x86_64
"$BIN" --version
ls -l "$OUT/LanUSB-$VERSION-macos.pkg"
