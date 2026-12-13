# Windows: l'aggiornamento automatico parte dal servizio di LanUSB, che
# l'installer ferma (con tutti i processi figli). Qui si installa la 0.0.1,
# poi un'attività pianificata nella cartella \LanUSB\ (come il servizio)
# avvia l'installer della 0.0.2 come fa l'aggiornamento automatico, e si
# controlla che l'installazione arrivi in fondo.
$ErrorActionPreference = 'Stop'
$env:LANUSB_LANG = 'it'
$dist = Join-Path $env:RUNNER_TEMP 'dist'
$key = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\LanUSB'
function Version { (Get-ItemProperty $key -ErrorAction SilentlyContinue).DisplayVersion }

$p = Start-Process (Join-Path $dist 'LanUSB-Setup-0.0.1-x64.exe') -ArgumentList '/S', '/ROLE=client', '/SERVER=127.0.0.1' -Wait -PassThru
if ((Version) -ne '0.0.1') { throw "installazione 0.0.1 non riuscita (uscita $($p.ExitCode))" }
$inst = (Get-ItemProperty $key).InstallLocation
Write-Host "installata 0.0.1 in $inst"
Get-ScheduledTask -TaskPath '\LanUSB\' | Format-Table TaskName, State | Out-String | Write-Host

# Copia del pacchetto dove lo mette l'aggiornamento automatico.
$upd = 'C:\ProgramData\LanUSB\updates\0.0.2'
New-Item -ItemType Directory -Force $upd | Out-Null
Copy-Item (Join-Path $dist 'LanUSB-Setup-0.0.2-x64.exe') $upd
$pkg = Join-Path $upd 'LanUSB-Setup-0.0.2-x64.exe'

$a = New-ScheduledTaskAction -Execute (Join-Path $inst 'lanusbw.exe') -Argument "system apply-update `"$pkg`" --stay 300"
$pr = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
Register-ScheduledTask -TaskPath '\LanUSB\' -TaskName 'ProvaAggiornamento' -Action $a -Principal $pr -Force | Out-Null
Start-ScheduledTask -TaskPath '\LanUSB\' -TaskName 'ProvaAggiornamento'

$deadline = (Get-Date).AddMinutes(6)
while ((Version) -ne '0.0.2' -and (Get-Date) -lt $deadline) { Start-Sleep 5 }
Get-ScheduledTask -TaskPath '\' -TaskName 'LanUSB-Aggiornamento' -ErrorAction SilentlyContinue | Format-Table TaskName, State | Out-String | Write-Host
if ((Version) -ne '0.0.2') { throw "aggiornamento non arrivato in fondo: versione $(Version)" }
Write-Host 'versione 0.0.2 installata'

# L'attività temporanea si cancella da sola e il servizio riparte.
Start-Sleep 10
if (Get-ScheduledTask -TaskPath '\' -TaskName 'LanUSB-Aggiornamento' -ErrorAction SilentlyContinue) { throw 'attività temporanea LanUSB-Aggiornamento rimasta' }
$deadline = (Get-Date).AddSeconds(90)
do { Start-Sleep 3; $svc = Get-ScheduledTask -TaskPath '\LanUSB\' -TaskName 'Servizio' } while ($svc.State -ne 'Running' -and (Get-Date) -lt $deadline)
Write-Host "Servizio: $($svc.State) (ultimo esito $((Get-ScheduledTaskInfo -TaskPath '\LanUSB\' -TaskName 'Servizio').LastTaskResult))"
if ($svc.State -ne 'Running') { throw 'il servizio non è ripartito dopo l''aggiornamento' }
Write-Host 'OK: aggiornamento partito dal servizio completato'

# Residui di un installer per l'altro processore (ARM64 su questo PC x64):
# l'installer li toglie e lascia stare i programmi x64.
function Machine($f) {
  $b = [IO.File]::ReadAllBytes($f); $o = [BitConverter]::ToInt32($b, 0x3C)
  '0x{0:X4}' -f [BitConverter]::ToUInt16($b, $o + 4)
}
$arm = New-Object byte[] 512
$arm[0] = 0x4D; $arm[1] = 0x5A; $arm[0x3C] = 0x80
$arm[0x80] = 0x50; $arm[0x81] = 0x45; $arm[0x84] = 0x64; $arm[0x85] = 0xAA
[IO.File]::WriteAllBytes((Join-Path $inst 'ffmpeg.exe'), $arm)
[IO.File]::WriteAllBytes((Join-Path $inst 'lanusb_shell.dll'), $arm)
New-Item -ItemType Directory -Force (Join-Path $inst 'vdd') | Out-Null
Copy-Item "$env:WINDIR\System32\where.exe" (Join-Path $inst 'vdd\nefconc.exe')
$p = Start-Process (Join-Path $dist 'LanUSB-Setup-0.0.2-x64.exe') -ArgumentList '/S' -Wait -PassThru
Write-Host "reinstallazione: uscita $($p.ExitCode)"
foreach ($f in 'ffmpeg.exe', 'lanusb_shell.dll') {
  if (Test-Path (Join-Path $inst $f)) { throw "$f per ARM64 non tolto" }
}
if (-not (Test-Path (Join-Path $inst 'vdd\nefconc.exe'))) { throw 'programma x64 tolto per sbaglio (vdd\nefconc.exe)' }
foreach ($f in 'lanusb.exe', 'lanusbw.exe') {
  $m = Machine (Join-Path $inst $f)
  if ($m -ne '0x8664') { throw "$f non x64 dopo la reinstallazione ($m)" }
}
Remove-Item -Recurse -Force (Join-Path $inst 'vdd')
Write-Host 'OK: programmi per ARM64 tolti, quelli x64 lasciati'
