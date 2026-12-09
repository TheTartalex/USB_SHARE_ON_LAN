# Windows: installa usbipd-win e usbip-win2 dagli installer inclusi (non da
# winget), controlla che ci siano, disinstalla e controlla che siano spariti.
$ErrorActionPreference = 'Stop'
$env:LANUSB_LANG = 'it'
$dir = Join-Path $env:RUNNER_TEMP 'LanUSB'
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item target\debug\lanusb.exe, target\debug\lanusbw.exe $dir
Copy-Item -Recurse packaging\windows\deps (Join-Path $dir 'deps')
Copy-Item packaging\windows\deps\ffmpeg.exe $dir
Get-ChildItem -Recurse $dir | Select-Object Length, FullName | Format-Table -AutoSize | Out-String -Width 200 | Write-Host

function Installed([string]$name) {
  [bool](Get-ItemProperty HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*, HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object { $_.DisplayName -like "*$name*" })
}
foreach ($n in 'usbipd-win', 'usbip-win2') { Write-Host "$n prima: $(Installed $n)" }

$log = & (Join-Path $dir 'lanusb.exe') system setup --role both --install-dir $dir 2>&1 | Out-String
Write-Host $log
if ($log -match 'winget') { throw 'ha usato winget invece degli installer inclusi' }
if (-not (Installed 'usbip-win2')) {
  # Che installer è? (per scegliere le opzioni silenziose giuste)
  $exe = Join-Path $dir 'deps\usbip-win2.exe'
  (Get-Item $exe).VersionInfo | Format-List * | Out-String | Write-Host
  $bytes = [IO.File]::ReadAllBytes($exe)
  $text = [Text.Encoding]::ASCII.GetString($bytes)
  foreach ($k in 'Inno Setup', 'WiX', 'Burn', 'Nullsoft', 'InstallShield', 'Advanced Installer', 'MSI') { if ($text.Contains($k)) { Write-Host "contiene: $k" } }
  $p = Start-Process $exe -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$env:RUNNER_TEMP\usbip-win2.log`"" -Wait -PassThru
  Write-Host "uscita: $($p.ExitCode)"
  Get-Content "$env:RUNNER_TEMP\usbip-win2.log" -ErrorAction SilentlyContinue | Select-Object -Last 40 | Write-Host
}
foreach ($n in 'usbipd-win', 'usbip-win2') { if (-not (Installed $n)) { throw "$n non installato" } }
& (Join-Path $dir 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
& (Join-Path $dir 'lanusb.exe') doctor | Select-String 'usbip|ffmpeg|USB/IP'

& (Join-Path $dir 'lanusb.exe') system revert --purge 2>&1 | Write-Host
foreach ($n in 'usbipd-win', 'usbip-win2') { if (Installed $n) { throw "$n non è stato tolto" } }
Write-Host 'OK: dipendenze installate senza Internet e tolte alla disinstallazione'
