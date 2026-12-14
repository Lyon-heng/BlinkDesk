@echo off
chcp 65001 >nul
setlocal

net session >nul 2>&1
if %errorLevel% neq 0 (
    echo [ERROR] Please run this script as Administrator!
    pause
    exit /b 1
)

set "SCRIPT_DIR=%~dp0"
"%SCRIPT_DIR%pc-service.exe" --uninstall
echo [OK] P2PRemotePCService uninstalled.
pause
