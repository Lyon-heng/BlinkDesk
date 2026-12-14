<#
.SYNOPSIS
P2P Remote PC 虚拟显示器驱动（ParsecVDD / IddCx）安装与管理脚本。
使用 Parsec Cloud 官方签名驱动 + Nefarius nefconw.exe，安装后默认 0 块虚拟屏，
仅在创建虚拟屏时动态接入系统，关闭/断开即彻底移除，不残留于系统显示设置。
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
$ScriptDir = $PSScriptRoot
$VddBundleDir = Join-Path $ScriptDir "vdd"
if (-not (Test-Path (Join-Path $VddBundleDir "parsec-vdd-0.45.0.0.exe"))) {
    $VddBundleDir = Join-Path (Split-Path -Parent $ScriptDir) "pc-host\vdd"
}

$HwId = "Root\Parsec\VDA"
$LegacyMttHwId = "Root\MttVDD"
$VddRegKey = "HKLM:\SOFTWARE\Parsec\vdd"

function Out-Result([string]$Status, [string]$Message) {
    if ($Json) {
        [PSCustomObject]@{ status = $Status; message = $Message } | ConvertTo-Json -Compress | Write-Output
    } else {
        Write-Host "[$Status] $Message"
    }
}

function Assert-Admin {
    $id = [Security.Principal.WindowsIdentity]::GetCurrent()
    $p = New-Object Security.Principal.WindowsPrincipal($id)
    if (-not $p.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "需要管理员权限执行操作: $Action"
    }
}

function Get-VddDevices {
    Get-PnpDevice -Class Display -ErrorAction SilentlyContinue | Where-Object {
        ($_.InstanceId -like "ROOT\PARSEC\VDA*") -or ($_.HardwareID -contains $HwId) -or ($_.FriendlyName -eq "Parsec Virtual Display Adapter")
    }
}

function Get-LegacyMttDevices {
    Get-PnpDevice -Class Display -ErrorAction SilentlyContinue | Where-Object {
        ($_.InstanceId -like "ROOT\MTTVDD*") -or ($_.HardwareID -contains $LegacyMttHwId)
    }
}

function Remove-LegacyMttVdd {
    $legacy = @(Get-LegacyMttDevices)
    foreach ($d in $legacy) {
        & pnputil.exe /remove-device $d.InstanceId | Out-Null
    }
    $mttInfs = & pnputil.exe /enum-drivers | Select-String -Context 2, 2 "mttvdd\.inf"
    foreach ($m in $mttInfs) {
        $block = ($m.Context.PreContext + $m.Line + $m.Context.PostContext) -join "`n"
        if ($block -match "(oem\d+\.inf)") {
            & pnputil.exe /delete-driver $Matches[1] /uninstall /force | Out-Null
        }
    }
}

function Grant-VddRegistryUserWriteAccess {
    if (-not (Test-Path $VddRegKey)) {
        New-Item -Path $VddRegKey -Force | Out-Null
    }
    $acl = Get-Acl $VddRegKey
    $usersSid = New-Object System.Security.Principal.SecurityIdentifier("S-1-5-32-545")
    $rule = New-Object System.Security.AccessControl.RegistryAccessRule(
        $usersSid,
        [System.Security.AccessControl.RegistryRights]::FullControl,
        [System.Security.AccessControl.InheritanceFlags]::ContainerInherit,
        [System.Security.AccessControl.PropagationFlags]::None,
        [System.Security.AccessControl.AccessControlType]::Allow
    )
    $acl.SetAccessRule($rule)
    Set-Acl -Path $VddRegKey -AclObject $acl
}

switch ($Action) {
    'status' {
        $devs = @(Get-VddDevices)
        $legacy = @(Get-LegacyMttDevices)
        if ($devs.Count -eq 0) {
            if ($legacy.Count -gt 0) {
                Out-Result "not_installed" "未安装 ParsecVDD（检测到旧版 MttVDD，点击安装将自动迁移清理）"
            } else {
                Out-Result "not_installed" "未安装虚拟显示器驱动 (Root\Parsec\VDA)"
            }
        } else {
            $d = $devs[0]
            Out-Result ($d.Status.ToLower()) ("$($d.FriendlyName) [$($d.InstanceId)] Status=$($d.Status)")
        }
    }

    'install' {
        Assert-Admin
        $setupExe = Join-Path $VddBundleDir "parsec-vdd-0.45.0.0.exe"
        if (-not (Test-Path $setupExe)) {
            throw "未找到 ParsecVDD 驱动安装包: $setupExe"
        }

        # 1. 清理旧版 MttVDD（避免系统设置中永久残留假 2 号屏幕）
        Remove-LegacyMttVdd

        # 2. 静默安装官方签名的 Parsec Virtual Display Driver
        $proc = Start-Process -FilePath $setupExe -ArgumentList "/S" -Wait -PassThru
        if ($proc.ExitCode -ne 0) {
            throw "ParsecVDD 安装失败，退出码: $($proc.ExitCode)"
        }

        # 3. 授予普通用户对 HKLM\SOFTWARE\Parsec\vdd 写入权限，以便手机端免 UAC 注入自定义手机比例分辨率
        Grant-VddRegistryUserWriteAccess

        # 4. 确保设备节点处于启用状态（启用后默认仍为 0 块屏幕，系统设置完全干净）
        for ($i = 0; $i -lt 10; $i++) {
            $devs = @(Get-VddDevices)
            if ($devs.Count -gt 0) {
                foreach ($d in $devs) {
                    if ($d.Status -ne 'OK') {
                        & pnputil.exe /enable-device $d.InstanceId | Out-Null
                    }
                }
                break
            }
            Start-Sleep -Milliseconds 500
        }

        Out-Result "ok" "ParsecVDD 虚拟屏驱动已就绪（默认不占用系统屏幕，按需即时创建/移除）"
    }

    'enable' {
        Assert-Admin
        $devs = @(Get-VddDevices)
        if ($devs.Count -eq 0) {
            throw "虚拟显示器驱动尚未安装"
        }
        foreach ($d in $devs) {
            & pnputil.exe /enable-device $d.InstanceId | Out-Null
        }
        Out-Result "ok" "虚拟显示器适配器已启用"
    }

    'disable' {
        Assert-Admin
        $devs = @(Get-VddDevices)
        foreach ($d in $devs) {
            & pnputil.exe /disable-device $d.InstanceId | Out-Null
        }
        Out-Result "ok" "虚拟显示器适配器已禁用"
    }

    'uninstall' {
        Assert-Admin
        Remove-LegacyMttVdd
        $devs = @(Get-VddDevices)
        foreach ($d in $devs) {
            & pnputil.exe /remove-device $d.InstanceId | Out-Null
        }
        foreach ($uninst in @(
            (Join-Path $env:ProgramFiles "Parsec\vdd\uninstall.exe"),
            (Join-Path ${env:ProgramFiles(x86)} "Parsec\vdd\uninstall.exe")
        )) {
            if ($uninst -and (Test-Path $uninst)) {
                Start-Process -FilePath $uninst -ArgumentList "/S" -Wait -ErrorAction SilentlyContinue
            }
        }
        $vddInfs = & pnputil.exe /enum-drivers | Select-String -Context 2, 2 "Parsec Virtual Display|mm\.inf"
        foreach ($m in $vddInfs) {
            $block = ($m.Context.PreContext + $m.Line + $m.Context.PostContext) -join "`n"
            if ($block -match "(oem\d+\.inf)") {
                & pnputil.exe /delete-driver $Matches[1] /uninstall /force | Out-Null
            }
        }
        Out-Result "ok" "虚拟显示器驱动已彻底卸载"
    }
}
