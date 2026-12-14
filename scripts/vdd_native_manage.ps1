<#
.SYNOPSIS
Manage the P2P Remote native IddCx virtual display driver.

This is the entry point used by the tray UI.  It locates the driver payload
(next to the script, in .\vdd-native, or in ..\vdd-driver) and forwards the
request to the signed installer.

Actions: install | uninstall | enable | disable | status
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateSet('install', 'uninstall', 'enable', 'disable', 'status')]
    [string]$Action,

    [switch]$Silent,
    [switch]$Json
)

$ErrorActionPreference = "Stop"
$Root = $PSScriptRoot

function Out-Result([string]$Status, [string]$Message) {
    if ($Json) {
        [PSCustomObject]@{ status = $Status; message = $Message } | ConvertTo-Json -Compress | Write-Output
    }
    elseif (-not $Silent) {
        Write-Host "[$Status] $Message"
    }
}

function Resolve-Payload {
    $candidates = @(
        $Root,
        (Join-Path $Root "vdd-native"),
        (Join-Path $Root "..\vdd-driver")
    )
    foreach ($dir in $candidates) {
        if (Test-Path (Join-Path $dir "install_driver.ps1")) {
            return (Resolve-Path $dir).Path
        }
    }
    return $null
}

function Get-NativeDevice {
    Get-PnpDevice -Class Display -ErrorAction SilentlyContinue |
        Where-Object { $_.FriendlyName -eq "P2P Remote Virtual Display Adapter" }
}

$payload = Resolve-Payload

switch ($Action) {
    'status' {
        $device = @(Get-NativeDevice)
        if ($device.Count -eq 0) {
            Out-Result "not_installed" "未安装自研虚拟屏驱动"
        }
        else {
            Out-Result ($device[0].Status.ToLower()) "P2P Remote Virtual Display Adapter [$($device[0].InstanceId)] Status=$($device[0].Status)"
        }
    }

    'install' {
        if (-not $payload) { throw "未找到驱动安装包（install_driver.ps1）" }
        $installer = Join-Path $payload "install_driver.ps1"
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $installer -NoRebootPrompt
        if ($LASTEXITCODE -ne 0) { throw "驱动安装失败，退出码 $LASTEXITCODE" }
        $device = @(Get-NativeDevice)
        if ($device.Count -eq 0) {
            throw "驱动安装后未找到设备节点"
        }
        Out-Result "ok" "自研虚拟屏驱动已安装。首次安装需重启一次以启用 testsigning"
    }

    'uninstall' {
        if (-not $payload) { throw "未找到驱动卸载脚本（uninstall_driver.ps1）" }
        $uninstaller = Join-Path $payload "uninstall_driver.ps1"
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $uninstaller
        if ($LASTEXITCODE -ne 0) { throw "驱动卸载失败，退出码 $LASTEXITCODE" }
        Out-Result "ok" "自研虚拟屏驱动已卸载"
    }

    'enable' {
        $device = @(Get-NativeDevice)
        if ($device.Count -eq 0) {
            Out-Result "not_installed" "未安装自研虚拟屏驱动"
            break
        }
        foreach ($d in $device) {
            if ($d.Status -ne 'OK') {
                & pnputil /enable-device $d.InstanceId | Out-Null
            }
        }
        Out-Result "ok" "虚拟显示器适配器已启用"
    }

    'disable' {
        foreach ($d in @(Get-NativeDevice)) {
            & pnputil /disable-device $d.InstanceId | Out-Null
        }
        Out-Result "ok" "虚拟显示器适配器已禁用"
    }
}
