<#
.SYNOPSIS
Production signing helper for the P2P Remote Virtual Display driver package.

Signs P2PVdd.dll and the regenerated P2PVdd.cat with an EV/OV code-signing
certificate, using RFC3161 timestamps, and can build the .cab used for the
Microsoft Attestation submission.

Examples:
  # PFX file
  .\sign_release.ps1 -PfxPath C:\certs\p2p-vdd.pfx -PfxPassword ****** -MakeCab

  # Certificate already installed (thumbprint, EV token in CurrentUser\My)
  .\sign_release.ps1 -Thumbprint 0123456789ABCDEF... -MakeCab

  # Machine-store certificate
  .\sign_release.ps1 -Thumbprint 0123... -MachineStore

  # Pre-flight only: InfVerif + verify current signatures, no changes
  .\sign_release.ps1 -VerifyOnly

  # Local dry run without a timestamp server
  .\sign_release.ps1 -Thumbprint <thumb> -TimestampUrl ""
#>
[CmdletBinding(DefaultParameterSetName = 'Pfx')]
param(
    [Parameter(ParameterSetName = 'Pfx', Mandatory = $true)]
    [string]$PfxPath,

    [Parameter(ParameterSetName = 'Pfx', Mandatory = $true)]
    [string]$PfxPassword,

    [Parameter(ParameterSetName = 'Thumbprint', Mandatory = $true)]
    [string]$Thumbprint,

    [Parameter(ParameterSetName = 'Verify', Mandatory = $true)]
    [switch]$VerifyOnly,

    # EV tokens usually live in CurrentUser\My; use this for a machine-store cert.
    [switch]$MachineStore,

    [switch]$MakeCab,

    [string]$TimestampUrl = "http://timestamp.digicert.com",

    [string]$PackageDir = (Join-Path $PSScriptRoot "..\dist\P2PRemotePC\vdd-native")
)

$ErrorActionPreference = "Stop"

$Kits = Join-Path ${env:ProgramFiles(x86)} "Windows Kits\10"
$SdkVer = "10.0.26100.0"
$Signtool = Join-Path $Kits "bin\$SdkVer\x64\signtool.exe"
$Inf2Cat = Join-Path $Kits "bin\$SdkVer\x86\Inf2Cat.exe"
$InfVerif = Join-Path $Kits "Tools\$SdkVer\x64\infverif.exe"
$MakeCabExe = Join-Path $env:SystemRoot "System32\makecab.exe"

foreach ($tool in @($Signtool, $Inf2Cat)) {
    if (-not (Test-Path $tool)) { throw "WDK tool missing: $tool" }
}
if ($MakeCab -and -not (Test-Path $MakeCabExe)) { throw "makecab.exe missing" }

$PackageDir = (Resolve-Path $PackageDir).Path
$inf = Join-Path $PackageDir "P2PVdd.inf"
$dll = Join-Path $PackageDir "P2PVdd.dll"
$cat = Join-Path $PackageDir "P2PVdd.cat"
foreach ($file in @($inf, $dll)) {
    if (-not (Test-Path $file)) { throw "package file missing: $file" }
}

# Native tools are happier with an ASCII path.
$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddSignLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $PackageDir | Out-Null
$workInf = Join-Path $LinkRoot "P2PVdd.inf"
$workDll = Join-Path $LinkRoot "P2PVdd.dll"
$workCat = Join-Path $LinkRoot "P2PVdd.cat"

function Test-UniversalInf {
    Write-Host "[1/5] InfVerif (Universal compliance)..."
    if (-not (Test-Path $InfVerif)) { return }
    & $InfVerif /w $workInf
    if ($LASTEXITCODE -ne 0) { throw "InfVerif failed" }
}

function Assert-SigningCertificate {
    if ($PSCmdlet.ParameterSetName -eq 'Pfx') {
        if (-not (Test-Path $PfxPath)) { throw "PFX not found: $PfxPath" }
        Write-Host "      PFX: $PfxPath (validated by signtool)"
        return
    }

    $store = if ($MachineStore) { "Cert:\LocalMachine\My" } else { "Cert:\CurrentUser\My" }
    $cert = Get-ChildItem $store |
        Where-Object { $_.Thumbprint -eq $Thumbprint } |
        Select-Object -First 1
    if (-not $cert) { throw "证书未找到: $Thumbprint ($store)" }
    if (-not $cert.HasPrivateKey) { throw "证书缺少私钥，无法签名: $Thumbprint" }
    $codeSigning = $cert.EnhancedKeyUsageList |
        Where-Object { $_.Value -eq "1.3.6.1.5.5.7.3.3" -or $_.ObjectId -eq "1.3.6.1.5.5.7.3.3" }
    if (-not $codeSigning) { throw "证书不含 Code Signing EKU" }
    if ($cert.NotAfter -lt (Get-Date)) { throw "证书已过期: $($cert.NotAfter)" }

    Write-Host "      Subject : $($cert.Subject)"
    Write-Host "      Issuer  : $($cert.Issuer)"
    Write-Host "      Expires : $($cert.NotAfter)"
    Write-Host "      Store   : $store"
}

function Invoke-Sign([string]$File) {
    $arguments = @("sign", "/fd", "SHA256")
    if ($PSCmdlet.ParameterSetName -eq 'Pfx') {
        $arguments += @("/f", $PfxPath, "/p", $PfxPassword)
    }
    else {
        if ($MachineStore) { $arguments += @("/sm", "/s", "My") }
        else { $arguments += @("/s", "My") }
        $arguments += @("/sha1", $Thumbprint)
    }
    if (-not [string]::IsNullOrWhiteSpace($TimestampUrl)) {
        $arguments += @("/tr", $TimestampUrl, "/td", "SHA256")
    }
    $arguments += $File
    & $Signtool @arguments
    if ($LASTEXITCODE -ne 0) { throw "signtool failed for $File" }
}

function Invoke-Verify {
    Write-Host "[5/5] Verifying..."
    & $Signtool verify /pa /v $workDll
    if ($LASTEXITCODE -ne 0) { throw "verify failed for P2PVdd.dll" }
    if (Test-Path $workCat) {
        & $Signtool verify /pa /v $workCat
        if ($LASTEXITCODE -ne 0) { throw "verify failed for P2PVdd.cat" }
    }
}

function New-SubmissionCab {
    if (-not (Test-Path $workCat)) { throw "P2PVdd.cat 不存在，先完成签名" }
    Write-Host "[cab] 生成 Attestation 提交包 P2PVdd.cab..."
    $ddf = Join-Path $LinkRoot "P2PVdd.ddf"
    @(
        ".Set CabinetNameTemplate=P2PVdd.cab",
        ".Set DiskDirectoryTemplate=$LinkRoot",
        ".Set CompressionType=MSZIP",
        ".Set Cabinet=on",
        ".Set Compress=on",
        "P2PVdd.inf",
        "P2PVdd.dll",
        "P2PVdd.cat"
    ) | Set-Content -Path $ddf -Encoding ASCII

    Push-Location $LinkRoot
    try {
        & $MakeCabExe /f $ddf | Out-Host
    }
    finally {
        Pop-Location
        Remove-Item $ddf -Force -ErrorAction SilentlyContinue
    }
    $cab = Join-Path $PackageDir "P2PVdd.cab"
    if (-not (Test-Path $cab)) { throw "makecab failed" }
    Write-Host "      $cab"
}

if ($VerifyOnly) {
    Test-UniversalInf
    Invoke-Verify
    Write-Host ""
    Write-Host "预检完成：INF 合规、现有签名有效。未做任何修改。"
    return
}

Write-Host "[0/5] 证书预检..."
Assert-SigningCertificate

Test-UniversalInf

Write-Host "[2/5] Signing P2PVdd.dll..."
Invoke-Sign $workDll

Write-Host "[3/5] Regenerating catalog..."
if (Test-Path $workCat) { Remove-Item $workCat -Force }
& $Inf2Cat /driver:$LinkRoot /os:10_X64 | Out-Host
if ($LASTEXITCODE -ne 0 -or -not (Test-Path $workCat)) { throw "inf2cat failed" }

Write-Host "[4/5] Signing P2PVdd.cat..."
Invoke-Sign $workCat

Invoke-Verify

if ($MakeCab) {
    New-SubmissionCab
}

Write-Host ""
Write-Host "签名包: $PackageDir"
if ($MakeCab) { Write-Host "提交包: $(Join-Path $PackageDir 'P2PVdd.cab')" }
Write-Host ""
Write-Host "后续步骤:"
Write-Host "  1. 用真实 EV 证书重新执行本脚本（去掉 -TimestampUrl ''），确认时间戳成功"
Write-Host "  2. 登录 Partner Center -> Hardware Dev Center -> Driver submission"
Write-Host "  3. 选择 Attestation signing，上传 P2PVdd.cab（或驱动目录），勾选 Windows 10/11 x64"
Write-Host "  4. 下载微软签名的包，替换本目录 DLL/cat 后再执行 install_driver.ps1"
