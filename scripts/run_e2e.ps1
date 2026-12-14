$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$GoBin = "C:\Program Files\Go\bin\go.exe"
if (-not (Test-Path $GoBin)) { $GoBin = "go" }

$CargoBin = "$env:USERPROFILE\.cargo\bin\cargo.exe"
if (-not (Test-Path $CargoBin)) { $CargoBin = "cargo" }

$SignalingDir = Join-Path $Root "signaling-server"
$PcHostDir = Join-Path $Root "pc-host"
$SignalingExe = Join-Path $env:TEMP "p2p-remote-pc-signaling-e2e.exe"

Write-Host "[E2E] Building Go signaling server..."
Push-Location $SignalingDir
& $GoBin build -o $SignalingExe ./cmd/signaling
Pop-Location

$env:SIGNALING_LISTEN_ADDR = "127.0.0.1:18443"
$env:COTURN_STATIC_SECRET = "e2e-coturn-hmac-secret-2026"
$env:STUN_URLS = "stun:127.0.0.1:3478"
$env:TURN_URLS = "turn:127.0.0.1:3478?transport=udp,turn:127.0.0.1:3478?transport=tcp"

Write-Host "[E2E] Starting Go signaling server on 127.0.0.1:18443..."
$proc = Start-Process -FilePath $SignalingExe -PassThru -NoNewWindow

try {
    $healthy = $false
    for ($i = 0; $i -lt 20; $i++) {
        try {
            $resp = Invoke-RestMethod -Uri "http://127.0.0.1:18443/healthz" -TimeoutSec 2
            if ($resp.status -eq "ok") {
                $healthy = $true
                break
            }
        } catch {
            Start-Sleep -Milliseconds 250
        }
    }
    if (-not $healthy) {
        throw "Go signaling server failed health check"
    }
    Write-Host "[E2E] Signaling server healthy. Running Rust + Go + WebRTC live E2E test..."

    $env:E2E_SIGNALING_WS_URL = "ws://127.0.0.1:18443/ws"
    Push-Location $PcHostDir
    & $CargoBin test -p pc-webrtc --test e2e_signaling -- --ignored --nocapture
    if ($LASTEXITCODE -ne 0) {
        throw "Rust E2E test failed with exit code $LASTEXITCODE"
    }
    Pop-Location
    Write-Host "[E2E] SUCCESS: Live Go Signaling + Argon2id Auth + WebRTC ICE + DataChannel PointerFrame verified!"
}
finally {
    if ($proc -and -not $proc.HasExited) {
        Stop-Process -Id $proc.Id -Force
    }
    Remove-Item $SignalingExe -Force -ErrorAction SilentlyContinue
}
