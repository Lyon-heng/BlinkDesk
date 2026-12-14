<#
.SYNOPSIS
Installs the P2P Remote Virtual Display driver with a self-signed test
certificate.  Requires an elevated PowerShell.

After the first install, Windows must be rebooted once for testsigning to take
effect before the driver can start.
#>
[CmdletBinding()]
param(
    [switch]$SkipTestSigning,
    [switch]$NoRebootPrompt
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot

function Assert-Admin {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "This script must run elevated (Administrator)."
    }
}

Assert-Admin

$Kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10"
$SdkVer = "10.0.26100.0"
$Signtool = Join-Path $Kits "bin\$SdkVer\x64\signtool.exe"
$Inf2Cat = Join-Path $Kits "bin\$SdkVer\x86\Inf2Cat.exe"
$ClassGuid = "{4D36E968-E325-11CE-BFC1-08002BE10318}"

# ASCII junction so native tools never see the non-ASCII repo path.
$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddBuildLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $Root | Out-Null
$BuildSub = if (Test-Path (Join-Path $Root "build\P2PVdd.dll")) { "build" } else { "" }
$PkgSub = if (Test-Path (Join-Path $Root "package\P2PVdd.inf")) { "package" } else { "" }
$BuildDir = if ($BuildSub) { Join-Path $LinkRoot $BuildSub } else { $LinkRoot }
$PkgDir = if ($PkgSub) { Join-Path $LinkRoot $PkgSub } else { $LinkRoot }

$dll = Join-Path $BuildDir "P2PVdd.dll"
if (-not (Test-Path $dll)) {
    throw "P2PVdd.dll not found. Run build_driver.ps1 first."
}

New-Item -ItemType Directory -Force -Path $PkgDir | Out-Null
$pkgDll = Join-Path $PkgDir "P2PVdd.dll"
if ($BuildSub -and $PkgSub) {
    Copy-Item $dll $pkgDll -Force
}
$infDst = Join-Path $PkgDir "P2PVdd.inf"
if ($PkgSub) {
    Copy-Item (Join-Path $Root "P2PVdd.inf") $infDst -Force
}

# --- test certificate + signing (skipped when WDK tools are unavailable) ---
$canSign = (Test-Path $Signtool) -and (Test-Path $Inf2Cat)
if (-not $canSign) {
    Write-Warning "signtool/inf2cat not found; using the pre-signed package as-is."
    if (-not (Test-Path (Join-Path $PkgDir "P2PVdd.cat"))) {
        throw "P2PVdd.cat missing and WDK signing tools are unavailable."
    }
}
else {
$subject = "CN=P2P Remote VDD Test"
$cert = Get-ChildItem Cert:\LocalMachine\My |
    Where-Object { $_.Subject -eq $subject -and $_.HasPrivateKey } |
    Sort-Object NotAfter -Descending |
    Select-Object -First 1

if (-not $cert) {
    Write-Host "[1/6] Creating self-signed code-signing certificate..."
    $cert = New-SelfSignedCertificate `
        -Type CodeSigningCert `
        -Subject $subject `
        -CertStoreLocation "Cert:\LocalMachine\My" `
        -KeyExportPolicy Exportable `
        -KeySpec Signature `
        -NotAfter (Get-Date).AddYears(5)
}
else {
    Write-Host "[1/6] Reusing existing test certificate $($cert.Thumbprint)"
}

$certDir = Join-Path $env:TEMP "P2PVddCert"
New-Item -ItemType Directory -Force -Path $certDir | Out-Null
$pfxPath = Join-Path $certDir "P2PVddTest.pfx"
$cerPath = Join-Path $certDir "P2PVddTest.cer"
$password = ConvertTo-SecureString "p2p-vdd-test" -AsPlainText -Force
Export-PfxCertificate -Cert $cert -FilePath $pfxPath -Password $password | Out-Null
Export-Certificate -Cert $cert -FilePath $cerPath | Out-Null
Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\LocalMachine\Root" | Out-Null
Import-Certificate -FilePath $cerPath -CertStoreLocation "Cert:\LocalMachine\TrustedPublisher" | Out-Null
Write-Host "      Certificate trusted for Root and TrustedPublisher."

# --- sign the DLL first, then build and sign the catalog --------------------
Write-Host "[2/6] Signing P2PVdd.dll..."
& $Signtool sign /fd SHA256 /f $pfxPath /p "p2p-vdd-test" /q (Join-Path $PkgDir "P2PVdd.dll")
if ($LASTEXITCODE -ne 0) { throw "signtool failed on P2PVdd.dll" }

Write-Host "[3/6] Generating catalog..."
$cat = Join-Path $PkgDir "P2PVdd.cat"
if (Test-Path $cat) { Remove-Item $cat -Force }
& $Inf2Cat /driver:$PkgDir /os:10_X64 | Out-Host
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $cat)) { throw "inf2cat failed" }

Write-Host "[4/6] Signing catalog..."
& $Signtool sign /fd SHA256 /f $pfxPath /p "p2p-vdd-test" /q $cat
if ($LASTEXITCODE -ne 0) { throw "signtool failed on catalog" }
}

# --- testsigning ------------------------------------------------------------
if (-not $SkipTestSigning) {
    Write-Host "[5/6] Enabling testsigning..."
    & bcdedit /set testsigning on | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "bcdedit failed" }
}

# --- device node + driver install ------------------------------------------
Write-Host "[6/6] Creating root device node and installing driver..."
$nefcon = Join-Path $LinkRoot "nefconw.exe"
$nefconSource = Join-Path $Root "nefconw.exe"
if (-not (Test-Path $nefconSource)) {
    $nefconSource = Join-Path (Split-Path -Parent $Root) "pc-host\vdd\nefconw.exe"
}
if (Test-Path $nefconSource) {
    if ((Split-Path -Parent $nefconSource) -ne $Root) {
        Copy-Item $nefconSource $nefcon -Force
    }
}

if (Test-Path $nefcon) {
    & $nefcon --create-device-node --hardware-id "Root\P2PRemoteVdd" --class-name "Display" --class-guid $ClassGuid | Out-Host
    & $nefcon --install-driver --inf-path (Join-Path $PkgDir "P2PVdd.inf") | Out-Host
}
else {
    Write-Warning "nefconw.exe not found; falling back to pnputil."
    & pnputil /add-driver (Join-Path $PkgDir "P2PVdd.inf") /install | Out-Host
}

& pnputil /scan-devices | Out-Host

$node = Get-PnpDevice -Class Display -ErrorAction SilentlyContinue |
    Where-Object { $_.FriendlyName -eq "P2P Remote Virtual Display Adapter" }
if ($node) {
    $node | Select-Object Status, FriendlyName, InstanceId | Format-Table -AutoSize
}
else {
    Write-Warning "P2PRemoteVdd device node not found after install."
}

$testSigning = (bcdedit /enum "{current}" | Select-String "testsigning") -ne $null
Write-Host ""
Write-Host "Installation staged. testsigning enabled: $testSigning"
if ($testSigning -and -not $NoRebootPrompt) {
    Write-Host "REBOOT REQUIRED before the driver can load." -ForegroundColor Yellow
}
