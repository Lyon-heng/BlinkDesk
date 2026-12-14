<#
.SYNOPSIS
Verifies the "up to 3 simultaneous virtual monitors" requirement and that
repeated create/destroy cycles do not accumulate display configuration.

Run elevated after the driver is installed.
#>
[CmdletBinding()]
param([int]$Rounds = 2)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot
$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddBuildLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $Root | Out-Null

$vddctl = Join-Path $LinkRoot "vddctl.exe"
if (Test-Path (Join-Path $Root "build\vddctl.exe")) {
    $vddctl = Join-Path $LinkRoot "build\vddctl.exe"
}
if (-not (Test-Path $vddctl)) { throw "vddctl.exe not found" }

function Get-MonitorCount {
    @(Get-PnpDevice -Class Monitor -Status OK -ErrorAction SilentlyContinue).Count
}
function Get-VirtualCount {
    @(Get-PnpDevice -Class Monitor -Status OK -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like "*AGT1010*" }).Count
}
function Get-ConfigCount {
    @(Get-ChildItem "HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers\Configuration" -ErrorAction SilentlyContinue).Count
}
function Wait-Count([int]$Target, [int]$TimeoutMs) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        if ((Get-MonitorCount) -eq $Target) { return $true }
        Start-Sleep -Milliseconds 100
    }
    return $false
}

$results = New-Object System.Collections.Generic.List[object]
function Add-Result([string]$Id, [bool]$Pass, [string]$Detail) {
    $results.Add([pscustomobject]@{ Id = $Id; Pass = $Pass; Detail = $Detail })
    $tag = if ($Pass) { "PASS" } else { "FAIL" }
    Write-Host ("[{0}] {1} {2}" -f $tag, $Id, $Detail)
}

$baseline = Get-MonitorCount
$configCounts = @()

for ($round = 1; $round -le $Rounds; ++$round) {
    & $vddctl create 1920 1080 240 0 | Out-Null
    & $vddctl create 2560 1440 165 1 | Out-Null
    & $vddctl create 3840 2160 120 2 | Out-Null

    $arrived = Wait-Count ($baseline + 3) 5000
    $virtual = Get-VirtualCount
    $caps = (& $vddctl caps) -join " "
    Add-Result "MULTI-$round" ($arrived -and $virtual -eq 3 -and $caps -match "active=3") `
        "monitors=$(Get-MonitorCount) virtual=$virtual $caps"

    for ($i = 0; $i -lt 3; ++$i) { & $vddctl destroy $i | Out-Null }
    $restored = Wait-Count $baseline 5000
    Add-Result "CLEAN-$round" ($restored -and (Get-VirtualCount) -eq 0) `
        "monitors=$(Get-MonitorCount) virtual=$(Get-VirtualCount)"
    $configCounts += Get-ConfigCount
}

$stable = ($configCounts.Count -lt 2) -or ($configCounts[-1] -le $configCounts[0] + 3)
Add-Result "CONFIG-STABLE" $stable ("configEntries=" + ($configCounts -join ","))

$failed = @($results | Where-Object { -not $_.Pass }).Count
$results | Format-Table -AutoSize
Write-Host ("RESULT: {0}/{1} checks passed" -f ($results.Count - $failed), $results.Count)
if ($failed -eq 0) { exit 0 } else { exit 2 }
