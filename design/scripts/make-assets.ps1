# 图标资产生成脚本（设计稿落地用）
# 依赖：Chrome（渲染 SVG）+ PowerShell 7 + System.Drawing
# 用法： pwsh -File .\design\scripts\make-assets.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing

$root  = Split-Path -Parent $PSScriptRoot
$assets = Join-Path $root 'assets'
$lab    = Join-Path $root '_lab'
$chrome = 'C:\Program Files\Google\Chrome\Application\chrome.exe'
$sheet  = Join-Path $lab 'sheet.html'
$shot   = Join-Path $lab 'sheet.png'

function New-SheetHtml {
  param([string]$Asset, [int[]]$Sizes)
  $canvas = 2048
  $x = 0; $y = 0; $rowH = 0; $items = ''
  foreach ($s in $Sizes) {
    if ($x + $s -gt $canvas) { $x = 0; $y += $rowH + 16; $rowH = 0 }
    $items += "<div class='it' style='left:${x}px;top:${y}px;width:${s}px;height:${s}px'><img src='../assets/$Asset' width='$s' height='$s' alt=''></div>`n"
    $x += $s + 16
    if ($s -gt $rowH) { $rowH = $s }
  }
  $html = @"
<!DOCTYPE html><html><head><meta charset='utf-8'><style>
html,body{margin:0;width:${canvas}px;height:${canvas}px;background:transparent;overflow:hidden}
.it{position:absolute}
img{display:block}
</style></head><body>
$items
</body></html>
"@
  Set-Content -LiteralPath $sheet -Value $html -Encoding utf8
  return @{ Canvas = $canvas; Sizes = $Sizes }
}

function Save-Sheet {
  param([string]$Asset, [int[]]$Sizes, [string]$OutDir, [string]$Prefix)
  $null = New-SheetHtml -Asset $Asset -Sizes $Sizes
  if (Test-Path $shot) { Remove-Item $shot -Force }
  & $chrome --headless=new --disable-gpu --hide-scrollbars --user-data-dir="$env:TEMP\dbc_headless" `
    --window-size=2048,2048 --default-background-color=00000000 --screenshot=$shot `
    "file:///$($sheet -replace '\\','/')" 2>&1 | Out-Null

  $img = [System.Drawing.Image]::FromFile($shot)
  $x = 0; $y = 0; $rowH = 0
  foreach ($s in $Sizes) {
    if ($x + $s -gt 2048) { $x = 0; $y += $rowH + 16; $rowH = 0 }
    $dst = New-Object System.Drawing.Bitmap $s, $s
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $srcRect = New-Object System.Drawing.Rectangle $x, $y, $s, $s
    $dstRect = New-Object System.Drawing.Rectangle 0, 0, $s, $s
    $g.DrawImage($img, $dstRect, $srcRect, [System.Drawing.GraphicsUnit]::Pixel)
    $g.Dispose()
    $out = Join-Path $OutDir ("{0}-{1}.png" -f $Prefix, $s)
    $dst.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
    $dst.Dispose()
    "  {0,4}px -> {1}" -f $s, (Split-Path $out -Leaf) | Write-Host
    $x += $s + 16
    if ($s -gt $rowH) { $rowH = $s }
  }
  $img.Dispose()
}

function New-Ico {
  param([string[]]$PngPaths, [string]$Out)
  $count = $PngPaths.Count
  $ms = New-Object System.IO.MemoryStream
  $bw = New-Object System.IO.BinaryWriter $ms
  $bw.Write([UInt16]0); $bw.Write([UInt16]1); $bw.Write([UInt16]$count)
  $offset = 6 + 16 * $count
  $payloads = @()
  foreach ($p in $PngPaths) {
    $bytes = [System.IO.File]::ReadAllBytes($p)
    $payloads += ,$bytes
  }
  $i = 0
  foreach ($p in $PngPaths) {
    $s = [int]([System.IO.Path]::GetFileNameWithoutExtension($p) -replace '^[^-]+-','')
    $w = if ($s -ge 256) { 0 } else { $s }
    $bw.Write([Byte]$w); $bw.Write([Byte]$w); $bw.Write([Byte]0); $bw.Write([Byte]0)
    $bw.Write([UInt16]1); $bw.Write([UInt16]32)
    $bw.Write([UInt32]$payloads[$i].Length); $bw.Write([UInt32]$offset)
    $offset += $payloads[$i].Length
    $i++
  }
  foreach ($b in $payloads) { $bw.Write($b) }
  $bw.Flush()
  [System.IO.File]::WriteAllBytes($Out, $ms.ToArray())
  $bw.Dispose(); $ms.Dispose()
}

# ---- 目录 ----
foreach ($d in @('png','android','windows','tray','_lab\small')) {
  $p = Join-Path $root $d
  if (-not (Test-Path $p)) { New-Item -ItemType Directory -Path $p | Out-Null }
}
foreach ($d in @('mdpi','hdpi','xhdpi','xxhdpi','xxxhdpi')) {
  $p = Join-Path $root "android\mipmap-$d"
  if (-not (Test-Path $p)) { New-Item -ItemType Directory -Path $p | Out-Null }
}

Write-Host "主图标（圆角底板）"
$mainSizes = 1024,512,384,256,192,144,128,96,72,64,48
Save-Sheet -Asset 'app-icon.svg' -Sizes $mainSizes -OutDir (Join-Path $root 'png') -Prefix 'icon'

Write-Host "小尺寸（加粗简化）"
Save-Sheet -Asset 'app-icon-small.svg' -Sizes @(48,32,24,20,16) -OutDir (Join-Path $lab 'small') -Prefix 'small'

Write-Host "Android 圆形"
Save-Sheet -Asset 'app-icon-round.svg' -Sizes @(192,144,96,72,48) -OutDir (Join-Path $root 'android') -Prefix 'round'

Write-Host "Android 前景 / 单色"
Save-Sheet -Asset 'icon-foreground.svg' -Sizes @(432,324,216,162,108) -OutDir (Join-Path $root 'android') -Prefix 'fg'
Save-Sheet -Asset 'icon-monochrome.svg' -Sizes @(432,324,216,162,108) -OutDir (Join-Path $root 'android') -Prefix 'mono'

# 映射到密度目录
$map = @(
  @{ d='mdpi';    launcher=48;  fg=108 },
  @{ d='hdpi';    launcher=72;  fg=162 },
  @{ d='xhdpi';   launcher=96;  fg=216 },
  @{ d='xxhdpi';  launcher=144; fg=324 },
  @{ d='xxxhdpi'; launcher=192; fg=432 }
)
foreach ($m in $map) {
  $dir = Join-Path $root "android\mipmap-$($m.d)"
  Copy-Item (Join-Path $root "png\icon-$($m.launcher).png") (Join-Path $dir 'ic_launcher.png') -Force
  Copy-Item (Join-Path $root "android\round-$($m.launcher).png") (Join-Path $dir 'ic_launcher_round.png') -Force
  Copy-Item (Join-Path $root "android\fg-$($m.fg).png") (Join-Path $dir 'ic_launcher_foreground.png') -Force
  Copy-Item (Join-Path $root "android\mono-$($m.fg).png") (Join-Path $dir 'ic_launcher_monochrome.png') -Force
}

Write-Host "Windows ICO"
$icoSizes = 16,24,32,48,64,128,256
$icoPaths = @()
foreach ($s in $icoSizes) {
  $src = if ($s -lt 48) { Join-Path $lab "small\small-$s.png" } else { Join-Path $root "png\icon-$s.png" }
  if ($s -eq 128 -or $s -eq 64) { $src = Join-Path $root "png\icon-$s.png" }
  if (-not (Test-Path $src)) { $src = Join-Path $root "png\icon-48.png" }
  $dst = Join-Path $root "windows\icon-$s.png"
  Copy-Item $src $dst -Force
  $icoPaths += $dst
}
New-Ico -PngPaths $icoPaths -Out (Join-Path $root 'windows\app.ico')

Write-Host "托盘图标"
foreach ($s in 16,20,24,32) {
  Copy-Item (Join-Path $lab "small\small-$s.png") (Join-Path $root "tray\tray-$s.png") -Force -ErrorAction SilentlyContinue
}

Write-Host "完成"
