@echo off
chcp 65001 >nul
setlocal

set "SCRIPT_DIR=%~dp0"
set "BIN_EXE=%SCRIPT_DIR%signaling-server.exe"

if not exist "%BIN_EXE%" (
    echo [ERROR] signaling-server.exe not found in %SCRIPT_DIR%
    pause
    exit /b 1
)

if "%SIGNALING_LISTEN_ADDR%"=="" set "SIGNALING_LISTEN_ADDR=:8443"
if "%SIGNALING_ALLOW_INSECURE_WS%"=="" set "SIGNALING_ALLOW_INSECURE_WS=true"
if "%SIGNALING_ALLOW_PUBLIC_LIST%"=="" set "SIGNALING_ALLOW_PUBLIC_LIST=true"
if "%COTURN_STATIC_SECRET%"=="" set "COTURN_STATIC_SECRET=dev_local_hmac_turn_secret_2026"
if "%STUN_URLS%"=="" set "STUN_URLS=stun:stun.l.google.com:19302"

net session >nul 2>&1
if %errorLevel% equ 0 (
    netsh advfirewall firewall show rule name="P2P Remote PC Signaling 8443" >nul 2>&1
    if errorlevel 1 (
        echo [Firewall] Adding inbound TCP 8443 allow rule...
        netsh advfirewall firewall add rule name="P2P Remote PC Signaling 8443" dir=in action=allow protocol=TCP localport=8443 >nul
    )
) else (
    echo [WARN] Not running as Administrator. If phone times out connecting, run as Administrator once to allow TCP 8443 in Windows Firewall.
)

echo [P2P Remote PC] Starting Go signaling server on %SIGNALING_LISTEN_ADDR% (LAN dev mode; use TLS for public deploy)...
"%BIN_EXE%"
pause
