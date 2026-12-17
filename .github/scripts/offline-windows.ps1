# Windows: installa usbipd-win e usbip-win2 dagli installer inclusi (non da
# winget), controlla che ci siano, disinstalla e controlla che siano spariti.
param([ValidateSet('x64', 'arm64')][string]$Arch = 'x64')
$ErrorActionPreference = 'Stop'
$env:LANUSB_LANG = 'it'
$dir = Join-Path $env:RUNNER_TEMP 'LanUSB'
New-Item -ItemType Directory -Force $dir | Out-Null
Copy-Item target\debug\lanusb.exe, target\debug\lanusbw.exe $dir
# Menu breve di Windows 11: DLL e pacchetto firmato (build-shell-menu.ps1).
Copy-Item target\debug\lanusb_shell.dll $dir
Copy-Item -Recurse packaging\windows\shell\dist (Join-Path $dir 'shell')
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
$p = Start-Process (Join-Path $dir 'lanusb.exe') -ArgumentList 'system', 'setup', '--role', 'both', '--install-dir', "`"$dir`"" -RedirectStandardOutput $so -RedirectStandardError $se -PassThru -NoNewWindow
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

# Client: il setup installa usbip-win2 dal pacchetto incluso. Windows
# Server (la macchina di GitHub) può rifiutarlo: allora il setup lo dice.
$server = (Get-CimInstance Win32_OperatingSystem).ProductType -ne 1
if (Installed 'usbip-win2') { Write-Host 'usbip-win2 installato dal setup' }
elseif ($server -and $log -match 'usbip-win2') { Write-Host 'usbip-win2: non installato su Windows Server (il setup lo segnala)' }
else { throw 'usbip-win2 non installato dal setup del client' }

# Schermo virtuale: il setup del server lo installa (driver + dispositivo).
$vdd = @(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'Root\MttVDD' })
Write-Host "schermo virtuale: $($vdd | ForEach-Object { "$($_.FriendlyName) [$($_.Status)]" })"
if (-not $vdd) { throw 'schermo virtuale non installato dal setup del server' }
Get-CimInstance Win32_VideoController | ForEach-Object { Write-Host "scheda video: $($_.Name) ($($_.Status))" }

& (Join-Path $dir 'ffmpeg.exe') -hide_banner -version | Select-Object -First 1
& (Join-Path $dir 'lanusb.exe') doctor | Select-String 'usbip|ffmpeg|USB/IP'

# Scorciatoie (dalla 0.3.11 nessuna di default): «Stampa con LanUSB» non
# c'è finché l'utente non la sceglie; poi c'è (menu classico e, da Windows 11
# in poi, menu breve); tolta la scelta, sparisce. Windows Server 2025 ha lo
# stesso numero di build di Windows 11 ma può rifiutare il pacchetto.
$build = [Environment]::OSVersion.Version.Build
$verb = 'HKCU:\Software\Classes\SystemFileAssociations\.jpg\shell\LanUSB.Print'
if (Get-AppxPackage -Name 'LanUSB.Menu') { throw 'menu di Windows 11 registrato senza che l''utente lo scegliesse' }
if (Test-Path $verb) { throw '«Stampa con LanUSB» presente senza che l''utente lo scegliesse' }
if (Test-Path 'Registry::HKEY_LOCAL_MACHINE\Software\Classes\SystemFileAssociations\.jpg\shell\LanUSB.Print') { throw '«Stampa con LanUSB» ancora per tutti gli utenti' }
$lanusb = Join-Path $dir 'lanusb.exe'
& $lanusb shortcuts --print-menu true --show | Write-Host
# Una voce sola (0.4.1): Windows 11 mostra il comando del pacchetto anche
# in «Mostra altre opzioni», quindi con il pacchetto la voce nel registro
# non va scritta; senza pacchetto serve quella.
$menu = Get-AppxPackage -Name 'LanUSB.Menu'
if ($menu) {
  Write-Host "menu di Windows 11 registrato: $($menu.PackageFullName) in $($menu.InstallLocation)"
  if (Test-Path $verb) { throw '«Stampa con LanUSB» doppio: menu di Windows 11 e voce nel registro' }
} else {
  if ($build -ge 22000) {
    if ($server) { Write-Host 'menu di Windows 11: non registrato su Windows Server' }
    else { throw 'menu di Windows 11 non registrato' }
  }
  if (-not (Test-Path "$verb\command")) { throw '«Stampa con LanUSB» non aggiunto' }
  Write-Host "comando: $((Get-ItemProperty "$verb\command").'(default)')"
}
& $lanusb shortcuts --print-menu false --show | Write-Host
if (Test-Path $verb) { throw '«Stampa con LanUSB» non tolto' }
if (Get-AppxPackage -Name 'LanUSB.Menu') { throw 'menu di Windows 11 non tolto per l''utente' }
# Di nuovo attivo: la disinstallazione deve toglierlo.
& $lanusb shortcuts --print-menu true --app-menu true | Out-Null
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'LanUSB\LanUSB.lnk'
if (-not (Test-Path $lnk)) { throw "icona di LanUSB nel menu Start non creata ($lnk)" }
# Icona sul desktop: apre la finestra (lanusbw.exe gui, finestra normale) e,
# cancellata a mano, torna se la si sceglie di nuovo.
& $lanusb shortcuts --app-desktop true | Out-Null
$desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'LanUSB.lnk'
if (-not (Test-Path $desk)) { throw "icona di LanUSB sul desktop non creata ($desk)" }
$l = (New-Object -ComObject WScript.Shell).CreateShortcut($desk)
Write-Host "desktop: $($l.TargetPath) $($l.Arguments) · icona $($l.IconLocation) · finestra $($l.WindowStyle)"
if ($l.TargetPath -ne (Join-Path $dir 'lanusbw.exe') -or $l.Arguments -ne 'gui' -or $l.WindowStyle -ne 1) { throw 'icona del desktop sbagliata' }
Remove-Item $desk
& $lanusb shortcuts --app-desktop true | Out-Null
if (-not (Test-Path $desk)) { throw 'icona del desktop cancellata a mano non ricreata scegliendola di nuovo' }
& $lanusb shortcuts --app-desktop false | Out-Null
if (Test-Path $desk) { throw 'icona del desktop non tolta' }
$ro = "$env:RUNNER_TEMP\revert.out"; $re = "$env:RUNNER_TEMP\revert.err"
$p = Start-Process (Join-Path $dir 'lanusb.exe') -ArgumentList 'system', 'revert', '--purge' -RedirectStandardOutput $ro -RedirectStandardError $re -PassThru -NoNewWindow
$fermo = -not $p.WaitForExit(15 * 60 * 1000)
Get-Content $ro, $re -ErrorAction SilentlyContinue | Write-Host
# Registri dei disinstallatori di terze parti (usbipd-win, usbip-win2).
Get-ChildItem $env:TEMP -Filter 'lanusb-uninstall-*.log' -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "--- $($_.Name)"; Get-Content $_.FullName -Tail 25 | Write-Host }
if ($fermo) {
  Get-Process | Where-Object { $_.Name -match 'unins|devnode|pnputil|msiexec|usbip' } | Format-Table Id, Name, StartTime -AutoSize | Out-String | Write-Host
  throw 'ripristino fermo da oltre 15 minuti'
}
if (Get-AppxPackage -AllUsers -Name 'LanUSB.Menu') { throw 'menu di Windows 11 non tolto' }
if (Get-ChildItem Cert:\LocalMachine\TrustedPeople | Where-Object { $_.Subject -eq 'CN=LanUSB' }) { throw 'certificato del menu non tolto' }
foreach ($n in 'usbipd-win', 'usbip-win2') { if (Installed $n) { throw "$n non è stato tolto" } }
if (@(Get-PnpDevice -PresentOnly -ErrorAction SilentlyContinue | Where-Object { $_.HardwareID -contains 'Root\MttVDD' })) { throw 'schermo virtuale non tolto' }
Write-Host 'OK: dipendenze installate senza Internet e tolte alla disinstallazione'
