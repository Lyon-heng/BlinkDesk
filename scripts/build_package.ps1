$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$PcHostDir = Join-Path $Root "pc-host"
$SignalingDir = Join-Path $Root "signaling-server"
$DistDir = Join-Path $Root "dist\P2PRemotePC"
$ServerDistDir = Join-Path $Root "dist\SignalingServer"

$CargoBin = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (-not (Test-Path $CargoBin)) { $CargoBin = "cargo" }

$GoBin = "C:\Program Files\Go\bin\go.exe"
if (-not (Test-Path $GoBin)) { $GoBin = "go" }

Write-Host "[1/5] Running Rust workspace unit tests..."
Push-Location $PcHostDir
& $CargoBin test --workspace
if ($LASTEXITCODE -ne 0) {
    throw "cargo test --workspace failed"
}

Write-Host "[2/5] Building PC release binaries (pc-agent.exe, pc-service.exe & pc-client.exe)..."
& $CargoBin build --release --bin pc-agent --bin pc-service --bin pc-client
if ($LASTEXITCODE -ne 0) {
    throw "cargo build --release failed"
}
Pop-Location

Write-Host "[3/5] Running Go tests & building standalone signaling-server.exe..."
Push-Location $SignalingDir
& $GoBin test -v ./...
if ($LASTEXITCODE -ne 0) {
    throw "go test failed"
}
New-Item -ItemType Directory -Force -Path $ServerDistDir | Out-Null
& $GoBin build -o (Join-Path $ServerDistDir "signaling-server.exe") ./cmd/signaling
if ($LASTEXITCODE -ne 0) {
    throw "go build failed"
}
Pop-Location

Write-Host "[4/5] Packaging PC client ($DistDir) & Server ($ServerDistDir)..."
# Windows blocks overwriting a running .exe, but allows renaming it.
function Copy-FileSafe([string]$Source, [string]$Destination) {
    try {
        Copy-Item $Source $Destination -Force -ErrorAction Stop
    }
    catch [System.IO.IOException] {
        $backup = "$Destination.old"
        Remove-Item $backup -Force -ErrorAction SilentlyContinue
        try {
            Move-Item $Destination $backup -Force -ErrorAction Stop
            Copy-Item $Source $Destination -Force
            Write-Warning "Running $(Split-Path $Destination -Leaf) was renamed to $(Split-Path $backup -Leaf); new build takes effect on next start"
        }
        catch {
            $pending = "$Destination.new"
            Copy-Item $Source $pending -Force
            Write-Warning "$(Split-Path $Destination -Leaf) is locked; wrote $(Split-Path $pending -Leaf), replace it manually"
        }
    }
}

New-Item -ItemType Directory -Force -Path $DistDir | Out-Null
Copy-FileSafe (Join-Path $PcHostDir "target\release\pc-agent.exe") (Join-Path $DistDir "pc-agent.exe")
Copy-FileSafe (Join-Path $PcHostDir "target\release\pc-service.exe") (Join-Path $DistDir "pc-service.exe")
Copy-FileSafe (Join-Path $PcHostDir "target\release\pc-client.exe") (Join-Path $DistDir "pc-client.exe")

# 手机投屏组件：adb + scrcpy-server（PC 直连手机被控所需）
$AndroidToolsSrc = Join-Path $Root "tools"
$AndroidDst = Join-Path $DistDir "android"
New-Item -ItemType Directory -Force -Path $AndroidDst | Out-Null
foreach ($name in @("adb.exe", "AdbWinApi.dll", "AdbWinUsbApi.dll")) {
    $src = Join-Path $AndroidToolsSrc "platform-tools\$name"
    if (Test-Path $src) { Copy-Item $src (Join-Path $AndroidDst $name) -Force }
    else { Write-Warning "缺少 $src，手机投屏将无法使用 adb" }
}
$ScrcpyServer = Join-Path $AndroidToolsSrc "scrcpy\scrcpy-server"
if (Test-Path $ScrcpyServer) {
    Copy-Item $ScrcpyServer (Join-Path $AndroidDst "scrcpy-server") -Force
} else {
    Write-Warning "缺少 $ScrcpyServer，手机投屏将无法启动"
}
$AgentTomlExample = Join-Path $PcHostDir "agent.toml.example"
$AgentTomlDst = Join-Path $DistDir "agent.toml"
Copy-Item $AgentTomlExample (Join-Path $DistDir "agent.toml.example") -Force
if (-not (Test-Path $AgentTomlDst)) {
    Copy-Item $AgentTomlExample $AgentTomlDst
} else {
    Write-Host "Preserving existing $AgentTomlDst (keeping DPAPI fixed_password and user settings)"
}
Copy-Item (Join-Path $Root "scripts\install_service.bat") $DistDir -Force
Copy-Item (Join-Path $Root "scripts\uninstall_service.bat") $DistDir -Force
Copy-Item (Join-Path $Root "scripts\vdd_manage.ps1") $DistDir -Force
Copy-Item (Join-Path $Root "scripts\vdd_native_manage.ps1") $DistDir -Force
$VddSrc = Join-Path $PcHostDir "vdd"
$VddDst = Join-Path $DistDir "vdd"
if (Test-Path $VddSrc) {
    if (Test-Path $VddDst) {
        Remove-Item (Join-Path $VddDst "*") -Recurse -Force -ErrorAction SilentlyContinue
    }
    New-Item -ItemType Directory -Force -Path $VddDst | Out-Null
    Copy-Item (Join-Path $VddSrc "*") $VddDst -Force
}
# Bundle standalone signaling server alongside pc-agent.exe so auto_start_local_signaling works single-folder too
Copy-FileSafe (Join-Path $ServerDistDir "signaling-server.exe") (Join-Path $DistDir "signaling-server.exe")
Copy-Item (Join-Path $Root "scripts\start_signaling.bat") $DistDir -Force

Copy-Item (Join-Path $Root "scripts\start_signaling.bat") $ServerDistDir -Force

Write-Host "[5/5] Bundling native IddCx virtual display driver..."
$VddDriverDir = Join-Path $Root "vdd-driver"
$VddBuiltDll = Join-Path $VddDriverDir "build\P2PVdd.dll"
$VddPkgDir = Join-Path $VddDriverDir "package"
$VddSignedDll = Join-Path $VddPkgDir "P2PVdd.dll"
$VddSrcDll = if (Test-Path $VddSignedDll) { $VddSignedDll } else { $VddBuiltDll }
if (Test-Path $VddSrcDll) {
    $VddNativeDst = Join-Path $DistDir "vdd-native"
    New-Item -ItemType Directory -Force -Path $VddNativeDst | Out-Null
    Copy-Item $VddSrcDll (Join-Path $VddNativeDst "P2PVdd.dll") -Force
    Copy-Item (Join-Path $VddDriverDir "build\vddctl.exe") $VddNativeDst -Force
    Copy-Item (Join-Path $VddDriverDir "P2PVdd.inf") $VddNativeDst -Force
    foreach ($name in @("P2PVdd.inf", "P2PVdd.cat")) {
        $src = Join-Path $VddPkgDir $name
        if (Test-Path $src) { Copy-Item $src $VddNativeDst -Force }
    }
    foreach ($name in @("install_driver.ps1", "uninstall_driver.ps1", "ac_selftest.ps1", "ac_multiscreen.ps1")) {
        Copy-Item (Join-Path $VddDriverDir $name) $VddNativeDst -Force
    }
    Copy-Item (Join-Path $Root "scripts\vdd_native_manage.ps1") $VddNativeDst -Force
    $nefcon = Join-Path $PcHostDir "vdd\nefconw.exe"
    if (Test-Path $nefcon) { Copy-Item $nefcon $VddNativeDst -Force }
    Get-ChildItem $VddNativeDst | Select-Object Name, Length
}
else {
    Write-Warning "vdd-driver\build\P2PVdd.dll not found; run vdd-driver\build_driver.ps1 before packaging."
}

Get-ChildItem $DistDir | Select-Object Name, Length
Get-ChildItem $ServerDistDir | Select-Object Name, Length
Write-Host "[OK] Client & Server release packages ready."
