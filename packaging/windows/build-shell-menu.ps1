# Crea il pacchetto del menu di Windows 11 (shell\dist\LanUSB-menu.msix) e il
# certificato con cui è firmato (LanUSB-menu.cer). Il certificato è nuovo a
# ogni versione e la chiave privata non esce da qui: l'installer mette il
# .cer tra le «Persone attendibili» del PC (annotato, tolto alla
# disinstallazione), così Windows accetta il pacchetto e nient'altro.
# Uso: pwsh packaging/windows/build-shell-menu.ps1 -Version 0.3.5 -Arch x64
param(
  [Parameter(Mandatory)] [string]$Version,
  [ValidateSet('x64', 'arm64')] [string]$Arch = 'x64'
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$out = Join-Path $here 'shell\dist'
$stage = Join-Path ([IO.Path]::GetTempPath()) "lanusb-menu-$([guid]::NewGuid())"
New-Item -ItemType Directory -Force $out, (Join-Path $stage 'Assets') | Out-Null

# Strumenti del Windows SDK (sulle macchine di GitHub ci sono).
$host_arch = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
function SdkTool([string]$name) {
  $t = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\$host_arch\$name", "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\$name" -ErrorAction SilentlyContinue |
    Sort-Object { [version]($_.Directory.Parent.Name -replace '[^\d.]', '') } -Descending | Select-Object -First 1
  if (-not $t) { throw "$name non trovato (serve il Windows SDK)" }
  $t.FullName
}
$makeappx = SdkTool 'makeappx.exe'
$signtool = SdkTool 'signtool.exe'

$v = ($Version -replace '[^\d.]', '').Split('.') + @('0', '0', '0', '0') | Select-Object -First 4
(Get-Content -Raw (Join-Path $here 'shell\AppxManifest.xml')).Replace('@VERSION@', ($v -join '.')).Replace('@ARCH@', $Arch) |
  Set-Content -Encoding utf8 (Join-Path $stage 'AppxManifest.xml')
Copy-Item (Join-Path $here '..\..\assets\icon\png\lanusb-256.png') (Join-Path $stage 'Assets\lanusb.png')

$msix = Join-Path $out 'LanUSB-menu.msix'
& $makeappx pack /d $stage /p $msix /nv /o
if ($LASTEXITCODE) { throw "makeappx: $LASTEXITCODE" }

$cert = New-SelfSignedCertificate -Type Custom -Subject 'CN=LanUSB' -FriendlyName 'LanUSB (menu di Windows 11)' -KeyUsage DigitalSignature `
  -CertStoreLocation 'Cert:\CurrentUser\My' -NotAfter (Get-Date).AddYears(30) `
  -TextExtension @('2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}')
try {
  $pw = [guid]::NewGuid().ToString()
  $pfx = Join-Path $stage 'menu.pfx'
  Export-PfxCertificate -Cert $cert -FilePath $pfx -Password (ConvertTo-SecureString $pw -AsPlainText -Force) | Out-Null
  & $signtool sign /fd SHA256 /f $pfx /p $pw $msix
  if ($LASTEXITCODE) { throw "signtool: $LASTEXITCODE" }
  Export-Certificate -Cert $cert -FilePath (Join-Path $out 'LanUSB-menu.cer') | Out-Null
} finally {
  Remove-Item "Cert:\CurrentUser\My\$($cert.Thumbprint)" -DeleteKey -ErrorAction SilentlyContinue
  Remove-Item -Recurse -Force $stage
}
Get-ChildItem $out | ForEach-Object { Write-Host "$($_.Name) $($_.Length)" }
