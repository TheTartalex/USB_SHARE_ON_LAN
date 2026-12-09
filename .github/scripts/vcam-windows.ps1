# Prova della webcam virtuale su Windows: filtro registrato dalla riparazione
# della Diagnostica, principale finto con la webcam "USB HD Webcam" in
# AutoShare, `lanusb webcam --to virtual`, e ffmpeg che legge "LanUSB Webcam"
# come una webcam qualsiasi (DirectShow). Il colore letto deve essere quello
# dell'immagine di prova.
$ErrorActionPreference = 'Stop'
$env:LANUSB_LANG = 'it'
$env:RUST_BACKTRACE = '0'
$dir = "$PWD\target\debug"
$exe = "$dir\lanusb.exe"
$tmp = $env:RUNNER_TEMP

# Il filtro accanto al programma, come nell'installazione.
New-Item -ItemType Directory -Force "$dir\vcam" | Out-Null
Copy-Item packaging\windows\vcam\* "$dir\vcam\"
& $exe doctor --json --fix vcam
if ($LASTEXITCODE -ne 0) { throw "riparazione vcam non riuscita" }
& $exe doctor | Select-String 'Webcam virtuale'

function Read-Pixel([string]$out) {
  Remove-Item $out -ErrorAction SilentlyContinue
  # Come un programma vero la webcam resta aperta qualche secondo (LanUSB
  # si aggancia quando il filtro è attivo); conta l'ultima immagine.
  & ffmpeg -hide_banner -loglevel error -rtbufsize 64M -f dshow -i "video=LanUSB Webcam" -t 6 -vf scale=1:1:flags=area -f rawvideo -pix_fmt rgb24 -y $out
  if ($LASTEXITCODE -ne 0) { throw "ffmpeg non legge LanUSB Webcam" }
  $b = [IO.File]::ReadAllBytes($out)
  $n = $b.Length
  Write-Host "immagini lette: $($n / 3)"
  return @([int]$b[$n - 3], [int]$b[$n - 2], [int]$b[$n - 1])
}

# Senza nessuno che trasmette il filtro mostra la sua immagine di attesa.
$idle = Read-Pixel "$tmp\idle.raw"
Write-Host "senza trasmissione: $idle"

$srv = Start-Process $exe -PassThru -NoNewWindow -ArgumentList "server --backend mock --data-dir `"$tmp\srv`" --name CI" -RedirectStandardOutput "$tmp\srv.log" -RedirectStandardError "$tmp\srv.err"
$ok = $false
for ($i = 0; $i -lt 30 -and -not $ok; $i++) {
  Start-Sleep -Milliseconds 500
  & $exe settings "USB HD Webcam" --server 127.0.0.1 --mode auto-share
  $ok = ($LASTEXITCODE -eq 0)
}
if (-not $ok) { Get-Content "$tmp\srv.log", "$tmp\srv.err"; throw "principale finto non pronto" }

# Colore atteso: l'immagine di prova decodificata da ffmpeg.
& $exe webcam "USB HD Webcam" --server 127.0.0.1 --snapshot "$tmp\snap.jpg"
& ffmpeg -hide_banner -loglevel error -i "$tmp\snap.jpg" -vf scale=1:1:flags=area -f rawvideo -pix_fmt rgb24 -y "$tmp\want.raw"
$w = [IO.File]::ReadAllBytes("$tmp\want.raw")
$want = @([int]$w[0], [int]$w[1], [int]$w[2])

$cam = Start-Process $exe -PassThru -NoNewWindow -ArgumentList 'webcam "USB HD Webcam" --server 127.0.0.1 --to virtual' -RedirectStandardOutput "$tmp\cam.log" -RedirectStandardError "$tmp\cam.err"
Start-Sleep -Seconds 2
$got = Read-Pixel "$tmp\live.raw"
Write-Host "atteso: $want - letto da LanUSB Webcam: $got"
Get-Content "$tmp\cam.log", "$tmp\cam.err"
Stop-Process -Id $cam.Id, $srv.Id -Force -ErrorAction SilentlyContinue

$near = $true
$moved = $false
for ($c = 0; $c -lt 3; $c++) {
  # La sorgente di prova si muove: istantanea e immagine dal vivo differiscono un po'.
  if ([Math]::Abs($got[$c] - $want[$c]) -gt 24) { $near = $false }
  if ([Math]::Abs($got[$c] - $idle[$c]) -gt 12) { $moved = $true }
}
if (-not $near) { throw "il colore letto non è quello trasmesso" }
if (-not $moved) { throw "l'immagine non è cambiata rispetto all'attesa" }
Write-Host "OK: le immagini del principale arrivano ai programmi come «LanUSB Webcam»"
