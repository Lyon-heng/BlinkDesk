<#
.SYNOPSIS
Removes the P2P Remote Virtual Display device node, driver package and
(optionally) disables testsigning.
#>
[CmdletBinding()]
param(
    [switch]$DisableTestSigning
)

$ErrorActionPreference = "Continue"
$Root = $PSScriptRoot
$ClassGuid = "{4D36E968-E325-11CE-BFC1-08002BE10318}"

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "This script must run elevated (Administrator)."
}

$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddBuildLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $Root | Out-Null

$nefcon = Join-Path $LinkRoot "nefconw.exe"
$nefconSource = Join-Path $Root "nefconw.exe"
if (-not (Test-Path $nefconSource)) {
    $nefconSource = Join-Path (Split-Path -Parent $Root) "pc-host\vdd\nefconw.exe"
}
if ((Test-Path $nefconSource) -and ((Split-Path -Parent $nefconSource) -ne $Root)) {
    Copy-Item $nefconSource $nefcon -Force
}

if (Test-Path $nefcon) {
    & $nefcon --remove-device-node --hardware-id "Root\P2PRemoteVdd" --class-guid $ClassGuid | Out-Host
}
else {
    Get-PnpDevice -Class Display -ErrorAction SilentlyContinue |
        Where-Object { $_.FriendlyName -eq "P2P Remote Virtual Display Adapter" } |
        ForEach-Object { & pnputil /remove-device $_.InstanceId | Out-Host }
}

# Delete our driver package(s) from the driver store.
$packages = Get-WindowsDriver -Online -ErrorAction SilentlyContinue |
    Where-Object { $_.OriginalFileName -like "*P2PVdd.inf*" }
foreach ($package in $packages) {
    & pnputil /delete-driver $package.Driver /uninstall /force | Out-Host
}

if ($DisableTestSigning) {
    & bcdedit /set testsigning off | Out-Host
}

Write-Host "P2P Remote Virtual Display uninstalled."
