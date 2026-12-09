# Windows: installa usbipd-win e usbip-win2 dagli installer inclusi (non da
# winget), controlla che ci siano, disinstalla e controlla che siano spariti.
param([ValidateSet('x64', 'arm64')][string]$Arch = 'x64')
$ErrorActionPreference = 'Stop'
$env:LANUSB_LANG = 'it'
$dir = Join-Path $env:RUNNER_TEMP 'LanUSB'
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item target\debug\lanusb.exe, target\debug\lanusbw.exe $dir
Copy-Item -Recurse packaging\windows\deps (Join-Path $dir 'deps')
Copy-Item packaging\windows\deps\ffmpeg.exe $dir
# Lo schermo virtuale sta accanto al programma, come nell'installer.
if (Test-Path packaging\windows\deps\vdd) { Copy-Item -Recurse packaging\windows\deps\vdd (Join-Path $dir 'vdd') }

# Ogni programma incluso deve essere dell'architettura del PC.
function Machine([string]$file) {
  $b = [IO.File]::ReadAllBytes($file)
  $pe = [BitConverter]::ToInt32($b, 0x3C)
  switch ([BitConverter]::ToUInt16($b, $pe + 4)) { 0x8664 { 'x64' } 0xAA64 { 'arm64' } 0x14C { 'x86' } default { 'altro' } }
}
$want = $Arch
foreach ($f in @('lanusb.exe', 'ffmpeg.exe', 'vdd\nefconc.exe', 'vdd\MttVDD.dll')) {
  $p = Join-Path $dir $f
  if (-not (Test-Path $p)) { if ($f -like 'vdd*') { throw "$f mancante: schermo virtuale non incluso" } ; continue }
  $m = Machine $p
  Write-Host "$f : $m"
  if ($m -ne $want) { throw "$f è $m, serve $want" }
}
$fonti = Get-Content (Join-Path $dir 'deps\FONTI.txt') -Raw
Write-Host $fonti
$otherRe = if ($Arch -eq 'arm64') { '(?i)(x64|amd64|win64)\.' } else { '(?i)arm64' }
if ($fonti -match $otherRe) { throw "nei programmi inclusi c'è un pacchetto dell'altra architettura" }
Get-ChildItem -Recurse $dir | Select-Object Length, FullName | Format-Table -AutoSize | Out-String -Width 200 | Write-Host

function Installed([string]$name) {
  # usbip-win2 compare come «USBip …» in Programmi e funzionalità.
  $pat = if ($name -eq 'usbip-win2') { @('USBip', 'USBip *', '*usbip-win2*') } else { @("*$name*") }
  [bool](Get-ItemProperty HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*, HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object { $n = $_.DisplayName; $pat | Where-Object { $n -like $_ } })
}
foreach ($n in 'usbipd-win', 'usbip-win2') { Write-Host "$n prima: $(Installed $n)" }

# Con un limite di tempo: una finestra di conferma di Windows (driver non
# attendibile) bloccherebbe il setup senza dire niente.
$so = "$env:RUNNER_TEMP\setup.out"; $se = "$env:RUNNER_TEMP\setup.err"
$p = Start-Process (Join-Path $dir 'lanusb.exe') -ArgumentList 'system', 'setup', '--role', 'server', '--install-dir', "`"$dir`"" -RedirectStandardOutput $so -RedirectStandardError $se -PassThru -NoNewWindow
if (-not $p.WaitForExit(600000)) {
  Get-CimInstance Win32_Process | Where-Object { $_.Name -match 'pnputil|nefconc|msiexec|usbip|powershell|drvinst|rundll32' } | Format-Table ProcessId, Name, CommandLine -AutoSize | Out-String -Width 400 | Write-Host
  $p.Kill()
  Get-Content $so, $se -ErrorAction SilentlyContinue | Write-Host
  throw 'setup del server fermo da oltre 10 minuti'
}
$log = (Get-Content $so, $se -Raw -ErrorAction SilentlyContinue) -join "`n"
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

# Schermo virtuale: il setup del server lo installa (driver + dispositivo).
$vdd = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'Root\MttVDD' })
Write-Host "schermo virtuale: $($vdd | ForEach-Object { "$($_.FriendlyName) [$($_.Status)]" })"
if (-not $vdd) { throw 'schermo virtuale non installato dal setup del server' }
Get-CimInstance Win32_VideoController | ForEach-Object { Write-Host "scheda video: $($_.Name) ($($_.Status))" }

& (Join-Path $dir 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
& (Join-Path $dir 'lanusb.exe') doctor | Select-String 'usbip|ffmpeg|USB/IP'

& (Join-Path $dir 'lanusb.exe') system revert --purge 2>&1 | Write-Host
foreach ($n in 'usbipd-win', 'usbip-win2') { if (Installed $n) { throw "$n non è stato tolto" } }
if (@(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'Root\MttVDD' })) { throw 'schermo virtuale non tolto' }
Write-Host 'OK: dipendenze installate senza Internet e tolte alla disinstallazione'
