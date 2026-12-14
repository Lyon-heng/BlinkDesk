@echo off
chcp 65001 >nul
setlocal

echo [P2P Remote PC] Checking Administrator privileges...
net session >nul 2>&1
if %errorLevel% neq 0 (
    echo [ERROR] Please run this script as Administrator!
    pause
    exit /b 1
)

set "SCRIPT_DIR=%~dp0"
set "SVC_EXE=%SCRIPT_DIR%pc-service.exe"

if not exist "%SVC_EXE%" (
    echo [ERROR] pc-service.exe not found in %SCRIPT_DIR%
    exit /b 1
)

echo [1/2] Installing P2PRemotePCService (AutoStart)...
"%SVC_EXE%" --install
if %errorLevel% neq 0 (
    echo [ERROR] Failed to install service.
    exit /b 1
)

echo [2/2] Configuring automatic failure recovery (restart after 5s/10s/30s)...
sc failure P2PRemotePCService reset= 86400 actions= restart/5000/restart/10000/restart/30000 >nul

echo [OK] P2PRemotePCService installed and started successfully!
pause
