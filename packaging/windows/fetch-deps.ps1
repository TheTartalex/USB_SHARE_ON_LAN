# Scarica dalle fonti ufficiali i programmi da includere nell'installer di
# Windows, così LanUSB si installa anche senza Internet:
#   deps\usbipd-win.msi   server USB/IP (principale)        GPL-3.0
#   deps\usbip-win2.exe   client USB/IP firmato (postazioni) BSD-2-Clause
#   deps\ffmpeg.exe       cattura video (build LGPL)         LGPL-2.1+
#   deps\vdd\             schermo virtuale + nefconc.exe     MIT / BSD-3
# Uso (serve `gh` con un token): pwsh packaging\windows\fetch-deps.ps1
param([string]$Out = (Join-Path $PSScriptRoot 'deps'))
$ErrorActionPreference = 'Stop'
$tmp = Join-Path ([IO.Path]::GetTempPath()) 'lanusb-deps'
Remove-Item -Recurse -Force $tmp, $Out -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $tmp, $Out, (Join-Path $Out 'vdd') | Out-Null
$sources = @()

# Ultima versione pubblicata e il primo file che corrisponde a $regex.
function Get-Asset([string]$repo, [string]$regex, [string]$tag = '') {
  $rel = if ($tag) { gh api "repos/$repo/releases/tags/$tag" | ConvertFrom-Json } else { gh api "repos/$repo/releases/latest" | ConvertFrom-Json }
  $names = @($rel.assets | ForEach-Object { $_.name })
  Write-Host "$repo $($rel.tag_name): $($names -join ', ')"
  $a = $rel.assets | Where-Object { $_.name -match $regex } | Select-Object -First 1
  if (-not $a) { throw "$repo $($rel.tag_name): nessun file corrisponde a $regex" }
  $dest = Join-Path $tmp $a.name
  gh release download $rel.tag_name -R $repo --pattern $a.name --dir $tmp --clobber
  $script:sources += "$repo $($rel.tag_name) $($a.name) https://github.com/$repo/releases/tag/$($rel.tag_name)"
  return Get-Item $dest
}

# Server USB/IP.
$f = Get-Asset 'dorssel/usbipd-win' '(?i)x64\.msi$'
Copy-Item $f (Join-Path $Out 'usbipd-win.msi')

# Client USB/IP (driver firmato).
$f = Get-Asset 'vadimgrn/usbip-win2' '(?i)x64.*\.exe$|\.exe$'
Copy-Item $f (Join-Path $Out 'usbip-win2.exe')

# ffmpeg: build LGPL (LanUSB usa solo MJPEG), solo ffmpeg.exe.
$re = '^ffmpeg-(n[0-9.]+|master)-latest-win64-lgpl(-[0-9.]+)?\.zip$'
try { $f = Get-Asset 'FFmpeg-Builds/FFmpeg-Builds' $re 'latest' } catch { $f = Get-Asset 'BtbN/FFmpeg-Builds' $re 'latest' }
Expand-Archive $f -DestinationPath (Join-Path $tmp 'ffmpeg') -Force
$exe = Get-ChildItem (Join-Path $tmp 'ffmpeg') -Recurse -Filter ffmpeg.exe | Select-Object -First 1
Copy-Item $exe.FullName (Join-Path $Out 'ffmpeg.exe')
$lic = Get-ChildItem (Join-Path $tmp 'ffmpeg') -Recurse -Filter LICENSE.txt | Select-Object -First 1
if ($lic) { Copy-Item $lic.FullName (Join-Path $Out 'LICENSE-ffmpeg.txt') }

# Schermo virtuale (modalità Nascosto): facoltativo, non blocca la versione.
try {
  $f = Get-Asset 'nefarius/nefcon' '(?i)\.zip$'
  Expand-Archive $f -DestinationPath (Join-Path $tmp 'nefcon') -Force
  $n = Get-ChildItem (Join-Path $tmp 'nefcon') -Recurse -Filter nefconc.exe | Where-Object { $_.FullName -match '(?i)x64|amd64' } | Select-Object -First 1
  if (-not $n) { $n = Get-ChildItem (Join-Path $tmp 'nefcon') -Recurse -Filter nefconc.exe | Select-Object -First 1 }
  $f = Get-Asset 'VirtualDrivers/Virtual-Display-Driver' '(?i)driver.*\.zip$|x64.*\.zip$|\.zip$'
  Expand-Archive $f -DestinationPath (Join-Path $tmp 'vdd') -Force
  $inf = Get-ChildItem (Join-Path $tmp 'vdd') -Recurse -Filter *.inf | Where-Object { $_.FullName -notmatch '(?i)arm64' } | Select-Object -First 1
  if (-not $inf -or -not $n) { throw 'driver o nefconc.exe non trovati negli archivi' }
  Copy-Item (Join-Path $inf.DirectoryName '*') (Join-Path $Out 'vdd') -Recurse
  Copy-Item $n.FullName (Join-Path $Out 'vdd\nefconc.exe')
} catch {
  Write-Warning "schermo virtuale non incluso: $_"
  Remove-Item -Recurse -Force (Join-Path $Out 'vdd') -ErrorAction SilentlyContinue
}

$sources | Set-Content -Encoding utf8 (Join-Path $Out 'FONTI.txt')
Get-ChildItem $Out -Recurse -File | ForEach-Object { '{0,12:N0}  {1}' -f $_.Length, $_.FullName.Substring($Out.Length + 1) }
