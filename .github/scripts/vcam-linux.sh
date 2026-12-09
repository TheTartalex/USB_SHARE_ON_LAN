#!/bin/bash
# Prova della webcam virtuale su Linux: v4l2loopback caricato dalla
# riparazione della Diagnostica, principale finto, `lanusb webcam --to
# virtual`, e ffmpeg che legge /dev/video40 come una webcam qualsiasi.
set -euo pipefail
export LANUSB_LANG=it RUST_BACKTRACE=0
exe="$PWD/target/debug/lanusb"
tmp="${RUNNER_TEMP:-/tmp}"

sudo apt-get update -qq
sudo apt-get install -y -qq ffmpeg v4l-utils >/dev/null
# Il modulo sta negli extra del kernel di Ubuntu; altrimenti lo compila DKMS.
sudo apt-get install -y -qq "linux-modules-extra-$(uname -r)" >/dev/null || true
sudo env LANUSB_LANG=it "$exe" doctor --json --fix vcam
for f in /sys/class/video4linux/*/name; do echo "$f: $(cat "$f")"; done
# Sul desktop i permessi li dà la sessione dell'utente (uaccess); qui no.
# udev rimette i suoi permessi dopo la creazione: prima si aspetta che finisca.
sudo udevadm settle || true
sudo chmod 666 /dev/video4*
"$exe" doctor | grep -A1 'Webcam virtuale' || true

pixel() { # file → "R G B" dell'ultima immagine (1×1)
  tail -c 3 "$1" | od -An -tu1 | xargs
}

"$exe" server --backend mock --data-dir "$tmp/srv" --name CI >"$tmp/srv.log" 2>&1 &
srv=$!
trap 'kill $srv ${cam:-} 2>/dev/null || true' EXIT
for _ in $(seq 30); do
  sleep 0.5
  "$exe" settings "USB HD Webcam" --server 127.0.0.1 --mode auto-share >/dev/null 2>&1 && break
done

"$exe" webcam "USB HD Webcam" --server 127.0.0.1 --snapshot "$tmp/snap.jpg"
ffmpeg -hide_banner -loglevel error -i "$tmp/snap.jpg" -vf scale=1:1:flags=area -f rawvideo -pix_fmt rgb24 -y "$tmp/want.raw"
want=$(pixel "$tmp/want.raw")

"$exe" webcam "USB HD Webcam" --server 127.0.0.1 --to virtual >"$tmp/cam.log" 2>&1 &
cam=$!
sleep 4
dev=$(grep -l "LanUSB Webcam$" /sys/class/video4linux/*/name | head -1 | xargs dirname | xargs basename)
sudo udevadm settle || true
sudo chmod 666 "/dev/$dev"
v4l2-ctl -d "/dev/$dev" --all | head -20 || true
ffmpeg -hide_banner -loglevel error -f v4l2 -i "/dev/$dev" -t 3 -vf scale=1:1:flags=area -f rawvideo -pix_fmt rgb24 -y "$tmp/live.raw"
got=$(pixel "$tmp/live.raw")
cat "$tmp/cam.log"
echo "atteso: $want - letto da /dev/$dev: $got"
read -r a b c <<<"$want"
read -r x y z <<<"$got"
for d in $((a - x)) $((b - y)) $((c - z)); do
  if [ "${d#-}" -gt 24 ]; then echo "il colore letto non è quello trasmesso"; exit 1; fi
done
echo "OK: le immagini del principale arrivano ai programmi come «LanUSB Webcam» (/dev/$dev)"
