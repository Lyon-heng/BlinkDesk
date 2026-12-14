<#
.SYNOPSIS
Runs the AC-01 / AC-03 / AC-06 / AC-07 acceptance checks against the installed
P2P Remote Virtual Display driver.

Run from an elevated PowerShell after building (build_driver.ps1) and installing
(install_driver.ps1 + one reboot).
#>
[CmdletBinding()]
param(
    [int]$Cycles = 5,
    [int]$Refresh = 240
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Windows.Forms | Out-Null

Add-Type @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class WinRect {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hWnd, out RECT rect);
    public static List<string> Snapshot() {
        var list = new List<string>();
        var shell = new HashSet<string>(StringComparer.OrdinalIgnoreCase) {
            "explorer", "ShellExperienceHost", "StartMenuExperienceHost",
            "TextInputHost", "SearchHost", "Widgets", "LockApp"
        };
        foreach (var p in System.Diagnostics.Process.GetProcesses()) {
            try {
                if (p.MainWindowHandle == IntPtr.Zero) continue;
                if (shell.Contains(p.ProcessName)) continue;
                RECT r;
                if (!GetWindowRect(p.MainWindowHandle, out r)) continue;
                list.Add(p.ProcessName + ":" + r.Left + "," + r.Top + "," + r.Right + "," + r.Bottom);
            } catch { }
        }
        list.Sort(StringComparer.Ordinal);
        return list;
    }
}
"@ | Out-Null

$Root = $PSScriptRoot
$LinkRoot = Join-Path $env:LOCALAPPDATA "P2PVddBuildLink"
if (Test-Path $LinkRoot) { [System.IO.Directory]::Delete($LinkRoot, $false) }
New-Item -ItemType Junction -Path $LinkRoot -Target $Root | Out-Null
$vddctl = Join-Path $LinkRoot "vddctl.exe"
if (Test-Path (Join-Path $Root "build\vddctl.exe")) {
    $vddctl = Join-Path $LinkRoot "build\vddctl.exe"
}
if (-not (Test-Path $vddctl)) { throw "vddctl.exe not found; run build_driver.ps1 first" }

function Get-MonitorCount {
    @(Get-PnpDevice -Class Monitor -Status OK -ErrorAction SilentlyContinue).Count
}

function Get-VirtualMonitorCount {
    @(Get-PnpDevice -Class Monitor -Status OK -ErrorAction SilentlyContinue |
        Where-Object { $_.InstanceId -like "*AGT1010*" -or $_.InstanceId -like "*P2PREMOTE*" }).Count
}

function Get-ConfigurationCount {
    @(Get-ChildItem "HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers\Configuration" -ErrorAction SilentlyContinue).Count
}

function Wait-MonitorCount([int]$Target, [int]$TimeoutMs) {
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

Write-Host "=== P2P VDD acceptance self-test ==="
& $vddctl caps | ForEach-Object { Write-Host $_ }

$baseline = Get-MonitorCount
$baselineVirtual = Get-VirtualMonitorCount
$baselineConfig = Get-ConfigurationCount
$primaryBefore = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.ToString()
$windowsBefore = [WinRect]::Snapshot()

Add-Result "AC-01" ($baselineVirtual -eq 0) "idle virtual monitors=$baselineVirtual (total=$baseline)"

# --- create ---------------------------------------------------------------
$sw = [Diagnostics.Stopwatch]::StartNew()
$createOut = & $vddctl create 1920 1080 $Refresh 0 2>&1
$createOut | Out-Host
$arrived = Wait-MonitorCount ($baseline + 1) 3000
$createMs = $sw.ElapsedMilliseconds
$virtual = Get-VirtualMonitorCount
Add-Result "AC-02" ($arrived -and $createMs -le 1500) "created=$arrived in ${createMs}ms"

if (-not $arrived) {
    Write-Warning "virtual monitor did not arrive; aborting"
    $results | Format-Table -AutoSize
    exit 1
}

# --- AC-06: desktop not disturbed ----------------------------------------
& $vddctl extend | ForEach-Object { Write-Host $_ }
Start-Sleep -Milliseconds 800
$primaryAfter = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds.ToString()
$windowsAfter = [WinRect]::Snapshot()
$windowDelta = Compare-Object $windowsBefore $windowsAfter
$deltaText = (@($windowDelta) | ForEach-Object { $_.InputObject } | Select-Object -First 4) -join "; "
Add-Result "AC-06" ($primaryAfter -eq $primaryBefore -and -not $windowDelta) `
    "primary=$primaryAfter windowChanges=$(@($windowDelta).Count) $deltaText"

# --- AC-04 informational frame counter -----------------------------------
& $vddctl stats 0 | ForEach-Object { Write-Host $_ }
Start-Sleep -Seconds 1
& $vddctl stats 0 | ForEach-Object { Write-Host $_ }

# --- destroy --------------------------------------------------------------
$sw.Restart()
& $vddctl destroy 0 | Out-Host
$departed = Wait-MonitorCount $baseline 3000
$destroyMs = $sw.ElapsedMilliseconds
Add-Result "AC-03" ($departed -and $destroyMs -le 3000) "destroyed=$departed in ${destroyMs}ms"

# --- AC-07: repeated create/destroy, no ghost accumulation ---------------
$cycleStart = Get-Date
& $vddctl stress $Cycles | Out-Host
$finalCount = Get-MonitorCount
$finalVirtual = Get-VirtualMonitorCount
$finalConfig = Get-ConfigurationCount
Add-Result "AC-07" ($finalCount -eq $baseline -and $finalVirtual -eq 0) `
    "after $Cycles cycles monitors=$finalCount virtual=$finalVirtual configEntries=$finalConfig (baseline $baselineConfig)"

Write-Host ""
$failed = @($results | Where-Object { -not $_.Pass }).Count
$results | Format-Table -AutoSize
Write-Host ("RESULT: {0}/{1} checks passed" -f ($results.Count - $failed), $results.Count)
if ($failed -eq 0) { exit 0 } else { exit 2 }
