# Prova di «Stampa con LanUSB» lato server: `lanusb print-wizard FOTO` deve
# aprire la finestra «Stampa immagini» di Windows (o, dove manca, quella di
# stampa del programma predefinito). Il nome del file ha lettere accentate
# e simboli per provare i caratteri.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$dir = Join-Path $env:RUNNER_TEMP 'stampa àè'
New-Item -ItemType Directory -Force $dir | Out-Null
$foto = Join-Path $dir 'Foto è già – «mare» (1).jpg'
$bmp = New-Object System.Drawing.Bitmap 600, 400
$g = [System.Drawing.Graphics]::FromImage($bmp); $g.Clear([System.Drawing.Color]::SteelBlue); $g.Dispose()
$bmp.Save($foto, [System.Drawing.Imaging.ImageFormat]::Jpeg); $bmp.Dispose()

$clsid = 'Registry::HKEY_CLASSES_ROOT\CLSID\{60fd46de-f830-4894-a628-6fa81bc0190d}'
Write-Host "Procedura guidata Stampa immagini registrata: $(Test-Path $clsid)"
Get-Printer | Select-Object -ExpandProperty Name | ForEach-Object { Write-Host "stampante: $_" }

$exe = Resolve-Path 'target\debug\lanusbw.exe'
$p = Start-Process -FilePath $exe -ArgumentList @('print-wizard', "`"$foto`"") -PassThru
$title = $null
for ($i = 0; $i -lt 60 -and -not $title; $i++) {
  Start-Sleep -Milliseconds 500
  if ($p.HasExited) { throw "print-wizard è uscito subito (codice $($p.ExitCode))" }
  # Le finestre della procedura guidata sono del nostro processo (in-proc).
  $t = (Get-Process -Id $p.Id).MainWindowTitle
  if ($t) { $title = $t }
}
if (-not $title) {
  # Fallback: il verbo «print» apre la finestra in un altro processo.
  $title = Get-Process | Where-Object { $_.MainWindowTitle -match 'Stampa|Print' } | Select-Object -First 1 -ExpandProperty MainWindowTitle
}
Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
if (-not $title) { throw 'nessuna finestra di stampa aperta in 30 s' }
Write-Host "ok   finestra aperta: $title"
