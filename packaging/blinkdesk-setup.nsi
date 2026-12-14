; BlinkDesk · Windows 标准安装程序（NSIS 3.13）
; 生成标准 Windows 安装向导：欢迎 → 组件 → 安装目录 → 安装进度 → 完成（支持完整卸载）

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"
!include "LogicLib.nsh"
!include "x64.nsh"

!define APP_NAME "BlinkDesk"
!define APP_VERSION "0.2.0"
!define APP_PUBLISHER "BlinkDesk"
!define APP_EXE "pc-agent.exe"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\BlinkDesk"
!define PAYLOAD "C:\Users\administartor\AppData\Local\Temp\blinkdesk_setup\payload"
!define ICON_FILE "G:\远程连接\pc-host\crates\pc-agent\assets\app.ico"

Name "${APP_NAME}"
OutFile "G:\远程连接\dist\BlinkDesk-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\BlinkDesk"
InstallDirRegKey HKCU "Software\BlinkDesk" "InstallDir"
; 需要管理员权限：安装时静默写入防火墙放行规则，避免首次运行时弹窗拦截
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 64
BrandingText "${APP_NAME} ${APP_VERSION}"

VIProductVersion "0.2.0.0"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} Windows 安装程序"
VIAddVersionKey "LegalCopyright" "© 2026 ${APP_PUBLISHER}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"

!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "欢迎安装 ${APP_NAME}"
!define MUI_WELCOMEPAGE_TEXT "本向导将把 ${APP_NAME} ${APP_VERSION} 安装到你的电脑。$\r$\n$\r$\n安装内容包括：PC 被控端与控制台、电脑远控客户端、本机信令服务及虚拟显示器驱动组件。安装完成后，手机与电脑即可在同一局域网或跨网环境下实现低延迟 P2P 直连控制。$\r$\n$\r$\n点击「下一步」继续。"
!define MUI_FINISHPAGE_TITLE "${APP_NAME} 安装完成"
!define MUI_FINISHPAGE_TEXT "安装已完成，Windows 防火墙规则已自动放行，后续启动不会再弹出网络访问提示。$\r$\n$\r$\n打开主界面即可查看本机 6 位连接短码与免密状态，手机端或另一台电脑可直接连接。"
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_TEXT "立即启动 ${APP_NAME}"
!define MUI_FINISHPAGE_RUN_FUNCTION LaunchAgentAsUser

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH

!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES

!insertmacro MUI_LANGUAGE "SimpChinese"

LangString DESC_MAIN ${LANG_SIMPCHINESE} "BlinkDesk 被控端控制台、电脑控制端、本机信令服务、虚拟显示器驱动组件与默认配置。"
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建「BlinkDesk」快捷方式。"

; 安装程序已提权；通过 explorer.exe 以当前普通用户令牌启动，避免被控端残留管理员权限
Function LaunchAgentAsUser
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_EXE}"'
FunctionEnd

; 强制结束所有 BlinkDesk / adb 相关进程（禁用 WoW64 重定向以调用原生 64 位 taskkill）
!macro ForceStopBlinkDesk
    ${If} ${RunningX64}
        ${DisableX64FSRedirection}
    ${EndIf}
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\sc.exe" stop P2PRemotePCService'
    Pop $0
    ${If} ${FileExists} "$INSTDIR\android\adb.exe"
        nsExec::ExecToLog /TIMEOUT=3000 '"$INSTDIR\android\adb.exe" kill-server'
        Pop $0
    ${EndIf}
    nsExec::ExecToLog /TIMEOUT=4000 'sc stop P2PRemotePCService'
    Pop $0
    Sleep 600
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM pc-service.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM pc-agent.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM pc-client.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM signaling-server.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM P2PRemotePC.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /IM adb.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /T /IM pc-agent.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=3000 '"$SYSDIR\taskkill.exe" /F /T /IM pc-client.exe'
    Pop $0
    nsExec::ExecToLog /TIMEOUT=4000 '"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-Process pc-service,pc-agent,pc-client,signaling-server,P2PRemotePC,adb -ErrorAction SilentlyContinue | ForEach-Object { $$p = $$_; Stop-Process -Id $$p.Id -Force -ErrorAction SilentlyContinue; try { $$p.WaitForExit(2000) | Out-Null } catch {} }"'
    Pop $0
    Sleep 400
!macroend

Function .onInit
    !insertmacro ForceStopBlinkDesk
FunctionEnd

; 等待目标可执行文件句柄彻底释放（删除失败时改名挪走旧文件，确保新文件必可写入）
!macro EnsureFileUnlocked _filepath _procname
    ${If} ${FileExists} "${_filepath}.old"
        Delete "${_filepath}.old"
    ${EndIf}
    ${For} $1 1 15
        ${IfNot} ${FileExists} "${_filepath}"
            ${Break}
        ${EndIf}
        ClearErrors
        Delete "${_filepath}"
        ${IfNot} ${Errors}
            ${Break}
        ${EndIf}
        nsExec::ExecToLog /TIMEOUT=2000 '"$SYSDIR\taskkill.exe" /F /IM ${_procname}'
        Pop $0
        Sleep 300
    ${Next}
    ${If} ${FileExists} "${_filepath}"
        ClearErrors
        Rename "${_filepath}" "${_filepath}.old"
        Delete /REBOOTOK "${_filepath}.old"
    ${EndIf}
!macroend

Section "BlinkDesk 核心程序（必需）" SEC_MAIN
    SectionIn RO

    ; 覆盖升级前先停服务与旧进程，并等待相关 exe/adb 文件句柄彻底释放
    !insertmacro ForceStopBlinkDesk
    !insertmacro EnsureFileUnlocked "$INSTDIR\pc-agent.exe" "pc-agent.exe"
    !insertmacro EnsureFileUnlocked "$INSTDIR\pc-client.exe" "pc-client.exe"
    !insertmacro EnsureFileUnlocked "$INSTDIR\signaling-server.exe" "signaling-server.exe"
    !insertmacro EnsureFileUnlocked "$INSTDIR\pc-service.exe" "pc-service.exe"
    !insertmacro EnsureFileUnlocked "$INSTDIR\P2PRemotePC.exe" "P2PRemotePC.exe"
    !insertmacro EnsureFileUnlocked "$INSTDIR\android\adb.exe" "adb.exe"

    SetOutPath "$INSTDIR"
    File /r "${PAYLOAD}\*.*"

    ; 手机投屏组件（adb + scrcpy-server），与安装包同级 android\ 目录
    SetOutPath "$INSTDIR\android"
    File "G:\远程连接\tools\platform-tools\adb.exe"
    File "G:\远程连接\tools\platform-tools\AdbWinApi.dll"
    File "G:\远程连接\tools\platform-tools\AdbWinUsbApi.dll"
    File "G:\远程连接\tools\scrcpy\scrcpy-server"
    SetOutPath "$INSTDIR"

    ; 清理旧版/同名防火墙规则并写入 BlinkDesk 放行规则
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Agent"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Client"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Signaling"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Signaling TCP 8443"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Discovery UDP 48899"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Agent"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Signaling"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Client"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="pc-agent.exe"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="pc-client.exe"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="signaling-server.exe"'
    Pop $0

    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlinkDesk Agent" dir=in action=allow program="$INSTDIR\pc-agent.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlinkDesk Client" dir=in action=allow program="$INSTDIR\pc-client.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlinkDesk Signaling" dir=in action=allow program="$INSTDIR\signaling-server.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlinkDesk Signaling TCP 8443" dir=in action=allow protocol=TCP localport=8443 profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="BlinkDesk Discovery UDP 48899" dir=in action=allow protocol=UDP localport=48899 profile=any'
    Pop $0

    ; 安装/更新并启动系统后台服务（用于锁屏 Winlogon / UAC 画面采集与密码输入）
    nsExec::ExecToLog '"$INSTDIR\pc-service.exe" --install'
    Pop $0
    ${If} $0 != 0
        ExecShell "runas" '"$INSTDIR\pc-service.exe"' '--install' SW_HIDE
    ${EndIf}

    ; 保留用户已有配置：仅在首次安装时释放默认 agent.toml
    IfFileExists "$INSTDIR\agent.toml" skip_cfg
    CopyFiles /SILENT "$INSTDIR\default_agent.toml" "$INSTDIR\agent.toml"
skip_cfg:

    WriteUninstaller "$INSTDIR\uninstall.exe"

    SetShellVarContext current
    CreateDirectory "$SMPROGRAMS\${APP_NAME}"
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
    CreateShortCut "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk" "$INSTDIR\uninstall.exe"

    ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
    IntFmt $0 "0x%08X" $0

    WriteRegStr HKCU "Software\BlinkDesk" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
    WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINST_KEY}" "EstimatedSize" "$0"
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
SectionEnd

Section "桌面快捷方式" SEC_DESKTOP
    SetShellVarContext current
    CreateShortCut "$DESKTOP\${APP_NAME}.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_MAIN} $(DESC_MAIN)
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
    SetShellVarContext current
    Delete "$DESKTOP\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\${APP_NAME}.lnk"
    Delete "$SMPROGRAMS\${APP_NAME}\卸载 ${APP_NAME}.lnk"
    RMDir "$SMPROGRAMS\${APP_NAME}"

    ; 顺手清理旧版快捷方式
    Delete "$DESKTOP\P2P Remote PC.lnk"
    Delete "$DESKTOP\P2P Remote PC 被控端.lnk"
    Delete "$DESKTOP\P2C Remote 控制端.lnk"

    ${If} ${FileExists} "$INSTDIR\pc-service.exe"
        nsExec::ExecToLog '"$INSTDIR\pc-service.exe" --uninstall'
        Pop $0
    ${EndIf}
    !insertmacro ForceStopBlinkDesk

    ; 清理安装时写入的防火墙规则
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Agent"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Client"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Signaling"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Signaling TCP 8443"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="BlinkDesk Discovery UDP 48899"'
    Pop $0

    DeleteRegKey HKCU "${UNINST_KEY}"
    DeleteRegKey HKCU "Software\BlinkDesk"
    RMDir /r "$INSTDIR"
SectionEnd
