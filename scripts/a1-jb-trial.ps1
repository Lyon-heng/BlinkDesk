<#
.SYNOPSIS
    A1 三轮盲试自动化：轮换 WebRTC video jitter buffer field trial，采集 pc-agent.log
    里的 client_jb_target_ms / client_jb_delay_ms，输出对比表，判定哪个 trial 真的生效。

.DESCRIPTION
    对应《Sunshine-Moonlight对标优化方案》7.1 节。原来要手工 adb + 手工翻日志比对，
    这个脚本把它变成一条命令：

        .\scripts\a1-jb-trial.ps1

    每轮流程：设置 field trial → 强杀 App → 启动 App → 等你连上 → 采样 N 秒 → 解析新日志。
    结束后自动恢复默认（删除 setting），并落一份 Markdown 报告到 dist\ 下。

    判读规则（脚本会自动给结论）：
      jb_target_ms 中位数明显下降（>=30%）  → 该 trial 生效
      jb_target_ms 基本不动                  → 该 trial 在此版本未编译，换下一个
      三轮全不动                            → 放弃在 WebRTC 内压 jb，转路线 B

.PARAMETER DistDir
    被控端安装目录（含 logs 子目录）。默认自动找 dist\P2PRemotePC。

.PARAMETER SampleSec
    每轮采样时长，默认 60 秒。日志每 5 秒一条，60 秒约 12 个样本。

.PARAMETER SkipPrompt
    不等待人工确认（配合 -AutoStart 做无人值守，但需要你已经把自动连接配好）。

.EXAMPLE
    .\scripts\a1-jb-trial.ps1
    .\scripts\a1-jb-trial.ps1 -SampleSec 90 -DistDir "D:\P2PRemotePC"
#>
[CmdletBinding()]
param(
    [string]$DistDir = "",
    [int]$SampleSec = 60,
    [string]$Package = "com.agilecapsule.remotepc",
    [string]$LogDir = "",
    [switch]$SkipPrompt
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

# ---------------------------------------------------------------- 基础工具

function Find-Adb {
    $cmd = Get-Command adb -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }

    $candidates = @(
        (Join-Path (Split-Path -Parent $PSScriptRoot) "tools\platform-tools\adb.exe"),
        "$env:LOCALAPPDATA\Android\Sdk\platform-tools\adb.exe",
        "$env:ProgramFiles\Android\android-sdk\platform-tools\adb.exe",
        "${env:ProgramFiles(x86)}\Android\android-sdk\platform-tools\adb.exe",
        "$env:ANDROID_HOME\platform-tools\adb.exe",
        "$env:ANDROID_SDK_ROOT\platform-tools\adb.exe"
    ) | Where-Object { $_ -and (Test-Path $_) }

    # 注意：不要写成 $candidates[0] —— 只有一个候选时数组会被展开成字符串，
    # [0] 取到的是首字符 "C"，然后 PowerShell 就去执行名为 "C" 的命令了。
    foreach ($candidate in $candidates) {
        if (Test-Path $candidate) { return $candidate }
    }
    throw "找不到 adb.exe。请把 platform-tools 加入 PATH，或放到 tools\platform-tools\ 下。"
}

function Get-Median {
    param([double[]]$Values)
    if (-not $Values -or $Values.Count -eq 0) { return $null }
    $sorted = $Values | Sort-Object
    $n = $sorted.Count
    if ($n % 2 -eq 1) { return [math]::Round($sorted[[int](($n - 1) / 2)], 1) }
    return [math]::Round(($sorted[$n / 2 - 1] + $sorted[$n / 2]) / 2, 1)
}

function Get-Metric {
    param([string]$Line, [string]$Key)
    if ($Line -match "$Key=([-0-9.]+)") { return [double]$Matches[1] }
    return $null
}

# 解析一段新增日志，抽出每轮的关键指标
function Parse-JbSamples {
    param([string[]]$Lines)

    $target = @(); $delay = @(); $jitter = @(); $rtt = @(); $loss = @(); $pipe = @()
    $hasField = $false

    foreach ($line in $Lines) {
        if ($line -match "pipeline latency percentiles") {
            if ($line -match "client_jb_target_ms=") { $hasField = $true }
            $v = Get-Metric $line "client_jb_target_ms"; if ($null -ne $v) { $target += $v }
            $v = Get-Metric $line "client_jb_delay_ms";  if ($null -ne $v) { $delay  += $v }
            $v = Get-Metric $line "client_jitter_ms";    if ($null -ne $v) { $jitter += $v }
            $v = Get-Metric $line "rtt_ms";              if ($null -ne $v) { $rtt    += $v }
            $v = Get-Metric $line "loss_pct";            if ($null -ne $v) { $loss   += $v }
        }
        # A2 新增：采集->发送 的管线耗时，用来排除编码/排队背锅
        if ($line -match "capture->send latency" -or $line -match "pipeline_ms=") {
            $v = Get-Metric $line "pipeline_ms"; if ($null -ne $v) { $pipe += $v }
        }
    }

    [pscustomobject]@{
        Samples     = $target.Count
        HasField    = $hasField
        JbTarget    = Get-Median $target
        JbDelay     = Get-Median $delay
        Jitter      = Get-Median $jitter
        Rtt         = Get-Median $rtt
        Loss        = if ($loss.Count) { [math]::Round((($loss | Measure-Object -Average).Average), 2) } else { $null }
        Pipeline    = Get-Median $pipe
    }
}

# ---------------------------------------------------------------- 环境准备

if (-not $DistDir) {
    $guess = Join-Path (Split-Path -Parent $PSScriptRoot) "dist\P2PRemotePC"
    if (Test-Path $guess) { $DistDir = $guess }
}
if (-not $LogDir) {
    if ($DistDir) { $LogDir = Join-Path $DistDir "logs" } else { $LogDir = "logs" }
}
if (-not (Test-Path $LogDir)) { throw "日志目录不存在：$LogDir（用 -LogDir 指定被控端 logs 目录）" }

$adb = Find-Adb
$devices = & $adb devices | Select-Object -Skip 1 | Where-Object { $_ -match "\sdevice$" }
if (-not $devices) { throw "没有已连接并授权的 Android 设备（adb devices 为空）。" }
Write-Host "设备: $($devices -join ', ')" -ForegroundColor DarkGray

$distExe = if ($DistDir) { Get-ChildItem $DistDir -Filter "pc-agent*.exe" -ErrorAction SilentlyContinue | Select-Object -First 1 }
if (-not $distExe) {
    Write-Warning "没在 $DistDir 找到 pc-agent.exe。请确认被控端跑的是含 client_jb_target_ms 字段的新二进制。"
}

$rounds = @(
    @{ Id = 1; Name = "默认 (ZeroPlayoutDelay)"; Trial = $null },
    @{ Id = 2; Name = "FrameBuffer3";            Trial = "WebRTC-FrameBuffer3/arm:Enabled/" },
    @{ Id = 3; Name = "ForcePlayoutDelay";       Trial = "WebRTC-ForcePlayoutDelay/Enabled/" }
)

function Get-LatestLog {
    Get-ChildItem $LogDir -Filter "pc-agent.log*" -ErrorAction SilentlyContinue |
        Sort-Object LastWriteTime -Descending | Select-Object -First 1
}

# ---------------------------------------------------------------- 主流程

$results = @()
$startedAt = Get-Date

foreach ($round in $rounds) {
    Write-Host ""
    Write-Host ("=" * 64) -ForegroundColor Cyan
    Write-Host "第 $($round.Id) 轮 / 共 3 轮：$($round.Name)" -ForegroundColor Cyan
    Write-Host ("=" * 64) -ForegroundColor Cyan

    if ($round.Trial) {
        & $adb shell settings put global agilecapsule_fieldtrials $round.Trial | Out-Null
        Write-Host "  field trial = $($round.Trial)"
    } else {
        & $adb shell settings delete global agilecapsule_fieldtrials | Out-Null
        Write-Host "  field trial = <默认，ZeroPlayoutDelay>"
    }

    & $adb shell am force-stop $Package | Out-Null
    Start-Sleep -Milliseconds 800
    & $adb shell monkey -p $Package -c android.intent.category.LAUNCHER 1 2>&1 | Out-Null

    # 确认 trial 真的传进 native 了（A1 的启动日志）
    Start-Sleep -Seconds 2
    $log = Get-LatestLog
    $applied = "（未抓到启动日志，稍后可从日志人工确认）"
    if ($log) {
        $tail = Get-Content $log.FullName -Encoding UTF8 -Tail 60 -ErrorAction SilentlyContinue
        $hit = $tail | Where-Object { $_ -match "video jb field trials" } | Select-Object -Last 1
        if ($hit -and $hit -match "field trials = (.+)$") { $applied = $Matches[1] }
    }
    Write-Host "  实际生效 = $applied" -ForegroundColor Yellow

    if (-not $SkipPrompt) {
        Read-Host "  请在手机上连上这台被控端、画面出图后按回车开始采样" | Out-Null
    }

    $log = Get-LatestLog
    if (-not $log) { throw "采样前找不到日志文件：$LogDir\pc-agent.log*" }
    $offset = (Get-Item $log.FullName).Length

    Write-Host "  采样 $SampleSec 秒（保持画面有变化：滚动网页或播放视频）..." -ForegroundColor DarkGray
    for ($i = $SampleSec; $i -gt 0; $i -= 10) {
        Write-Host "    剩余 $i 秒" -ForegroundColor DarkGray
        Start-Sleep -Seconds ([math]::Min(10, $i))
    }

    $log = Get-LatestLog
    $newLines = @()
    if ($log) {
        $fs = [System.IO.File]::Open($log.FullName, "Open", "Read", "ReadWrite")
        try {
            if ($fs.Length -gt $offset) {
                $fs.Seek($offset, "Begin") | Out-Null
                $sr = New-Object System.IO.StreamReader($fs, [System.Text.Encoding]::UTF8)
                $newLines = $sr.ReadToEnd() -split "`r?`n"
            }
        } finally { $fs.Dispose() }
    }

    $stat = Parse-JbSamples $newLines
    $stat | Add-Member -NotePropertyName Round -NotePropertyValue $round.Id -Force
    $stat | Add-Member -NotePropertyName Name -NotePropertyValue $round.Name -Force
    $stat | Add-Member -NotePropertyName Applied -NotePropertyValue $applied -Force
    $results += $stat

    if ($stat.Samples -eq 0) {
        Write-Warning "  本轮没采到 pipeline latency 日志。可能是没连上，或日志目录指错了。"
    } elseif (-not $stat.HasField) {
        Write-Warning "  日志里没有 client_jb_target_ms 字段 —— 跑的是旧二进制，本轮数据无效。"
    } else {
        Write-Host ("  jb_target={0}ms  jb_delay={1}ms  jitter={2}ms  rtt={3}ms  loss={4}%  pipeline={5}ms  样本={6}" -f `
            $stat.JbTarget, $stat.JbDelay, $stat.Jitter, $stat.Rtt, $stat.Loss, $stat.Pipeline, $stat.Samples) -ForegroundColor Green
    }
}

# 恢复默认，别把设备留在盲试状态
& $adb shell settings delete global agilecapsule_fieldtrials | Out-Null
Write-Host ""
Write-Host "已恢复默认 field trial。" -ForegroundColor DarkGray

# ---------------------------------------------------------------- 判定与报告

$baseline = ($results | Where-Object { $_.Round -eq 1 }).JbTarget
$verdict = @()

foreach ($r in $results) {
    if ($null -eq $r.JbTarget) { $verdict += "第 $($r.Round) 轮：无有效数据"; continue }
    if ($null -eq $baseline -or $baseline -le 0) { $verdict += "第 $($r.Round) 轮：基线缺失，无法比较"; continue }

    $delta = [math]::Round((($r.JbTarget - $baseline) / $baseline) * 100, 1)
    if ($r.Round -eq 1) {
        $verdict += "第 1 轮（基线）：jb_target=$($r.JbTarget)ms"
    } elseif ($delta -le -30) {
        $verdict += "第 $($r.Round) 轮（$($r.Name)）：$($r.JbTarget)ms，较基线 $delta% → **生效**，继续调 playout_delay_ms 找最稳值"
    } elseif ([math]::Abs($delta) -lt 10) {
        $verdict += "第 $($r.Round) 轮（$($r.Name)）：$($r.JbTarget)ms，较基线 $delta% → 基本不动，此 trial 未编译"
    } else {
        $verdict += "第 $($r.Round) 轮（$($r.Name)）：$($r.JbTarget)ms，较基线 $delta% → 有变化但不显著，需加长采样复核"
    }
}

$anyWin = $results | Where-Object { $_.Round -ne 1 -and $null -ne $_.JbTarget -and $null -ne $baseline -and $baseline -gt 0 -and (($_.JbTarget - $baseline) / $baseline) -le -0.30 }
if (-not $anyWin -and $baseline) {
    $verdict += ""
    $verdict += "**三轮全不动 → 放弃在 WebRTC 内压 jb，转路线 B（UDP 视频通道）。**"
    $verdict += "注意：先跑一遍 A5 恒定节拍开关（`$env:AGILECAPSULE_CONSTANT_CADENCE=1`）再下这个结论，"
    $verdict += "否则可能是静止屏跳帧喂坏了 jitter 估计器，而不是 trial 无效。"
}

Write-Host ""
Write-Host ("=" * 64) -ForegroundColor Cyan
Write-Host "判定" -ForegroundColor Cyan
Write-Host ("=" * 64) -ForegroundColor Cyan
$verdict | ForEach-Object { Write-Host "  $_" }

# Markdown 报告
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$reportPath = Join-Path (Split-Path -Parent $LogDir) "a1-jb-trial-$stamp.md"
if (-not (Test-Path (Split-Path -Parent $reportPath))) { $reportPath = Join-Path $PWD "a1-jb-trial-$stamp.md" }

$md = @()
$md += "# A1 field trial 盲试结果（$($startedAt.ToString('yyyy-MM-dd HH:mm'))）"
$md += ""
$md += "采样 $SampleSec 秒/轮，设备：$($devices -join ', ')，被控端日志：``$LogDir``"
$md += ""
$md += "| 轮次 | field trial | 实际生效 | jb_target (ms) | jb_delay (ms) | jitter (ms) | rtt (ms) | loss (%) | pipeline (ms) | 样本 |"
$md += "|---|---|---|---|---|---|---|---|---|---|"
foreach ($r in $results) {
    $trialName = if ($r.Round -eq 1) { "默认" } else { $rounds[$r.Round - 1].Trial }
    $md += "| $($r.Round) | $trialName | $($r.Applied) | $($r.JbTarget) | $($r.JbDelay) | $($r.Jitter) | $($r.Rtt) | $($r.Loss) | $($r.Pipeline) | $($r.Samples) |"
}
$md += ""
$md += "## 判定"
$md += ""
$verdict | ForEach-Object { if ($_ -match "^\*\*|^-|^第") { $md += "- $_" } elseif ($_ -ne "") { $md += "$_" } }
$md += ""
$md += "## 复现命令"
$md += ""
$md += '```powershell'
$md += ".\scripts\a1-jb-trial.ps1 -SampleSec $SampleSec"
$md += '```'
$md += ""
$md += "> pipeline_ms 稳定在 10~25ms 说明编码与排队已离开关键路径，剩下的延迟都在网络与接收端；"
$md += "> 若 pipeline_ms 经常 > 40ms，先查 VID_QUEUE_CAP / Pacer，再看 jb。"

Set-Content -Path $reportPath -Value ($md -join "`r`n") -Encoding UTF8
Write-Host ""
Write-Host "报告已写入：$reportPath" -ForegroundColor Green
