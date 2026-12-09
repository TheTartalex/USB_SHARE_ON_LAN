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
  # usbip-win2 compare come «USBip …» in Programmi e funzionalità.
  $pat = if ($name -eq 'usbip-win2') { @('USBip', 'USBip *', '*usbip-win2*') } else { @("*$name*") }
  [bool](Get-ItemProperty HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*, HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object { $n = $_.DisplayName; $pat | Where-Object { $n -like $_ } })
}
foreach ($n in 'usbipd-win', 'usbip-win2') { Write-Host "$n prima: $(Installed $n)" }

$log = & (Join-Path $dir 'lanusb.exe') system setup --role server --install-dir $dir 2>&1 | Out-String
Write-Host $log
if ($log -match 'winget') { throw 'ha usato winget invece degli installer inclusi' }
if (-not (Installed 'usbipd-win')) { throw 'usbipd-win non installato' }

# Postazione: usbip-win2 si installa solo su Windows 10/11, non su Windows
# Server (la macchina di GitHub): qui si controlla che il rifiuto sia quello.
$exe = Join-Path $dir 'deps\usbip-win2.exe'
$p = Start-Process $exe -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$env:RUNNER_TEMP\usbip-win2.log`"" -Wait -PassThru
$ilog = Get-Content "$env:RUNNER_TEMP\usbip-win2.log" -Raw
$server = (Get-CimInstance Win32_OperatingSystem).ProductType -ne 1
if ($p.ExitCode -eq 0) { if (-not (Installed 'usbip-win2')) { throw 'usbip-win2 non installato' } ; Write-Host 'usbip-win2 installato' }
elseif ($server -and $ilog -match 'does not support the version of Windows') { Write-Host "usbip-win2: rifiuta Windows Server come previsto (Inno Setup, opzioni silenziose accettate)" }
else { Write-Host $ilog; throw "usbip-win2: uscita $($p.ExitCode)" }

& (Join-Path $dir 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
& (Join-Path $dir 'lanusb.exe') doctor | Select-String 'usbip|ffmpeg|USB/IP'

& (Join-Path $dir 'lanusb.exe') system revert --purge 2>&1 | Write-Host
foreach ($n in 'usbipd-win', 'usbip-win2') { if (Installed $n) { throw "$n non è stato tolto" } }
Write-Host 'OK: dipendenze installate senza Internet e tolte alla disinstallazione'
