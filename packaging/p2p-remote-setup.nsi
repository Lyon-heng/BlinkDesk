; P2P Remote PC · Windows 安装程序（NSIS 3.11）
; 生成标准 Windows 安装向导：欢迎 → 组件 → 安装目录 → 安装 → 完成

Unicode true
!include "MUI2.nsh"
!include "FileFunc.nsh"

!define APP_NAME "P2P Remote PC"
!define APP_VERSION "0.2.0"
!define APP_PUBLISHER "Agile Capsule"
!define APP_EXE "pc-agent.exe"
!define UNINST_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\P2PRemotePC"
!define PAYLOAD "C:\Users\administartor\AppData\Local\Temp\p2p_setup\payload"
!define ICON_FILE "G:\远程连接\pc-host\crates\pc-agent\assets\app.ico"

Name "${APP_NAME}"
OutFile "G:\远程连接\dist\P2PRemotePC-Setup.exe"
InstallDir "$LOCALAPPDATA\Programs\P2PRemotePC"
InstallDirRegKey HKCU "Software\P2PRemotePC" "InstallDir"
; 需要管理员权限：安装时静默写入防火墙规则，避免首次运行时弹“是否允许访问网络”
RequestExecutionLevel admin
SetCompressor /SOLID lzma
SetCompressorDictSize 64
BrandingText "${APP_NAME} · ${APP_PUBLISHER}"

VIProductVersion "0.2.0.0"
VIAddVersionKey "FileVersion" "${APP_VERSION}"
VIAddVersionKey "ProductName" "${APP_NAME}"
VIAddVersionKey "FileDescription" "${APP_NAME} 安装程序"
VIAddVersionKey "LegalCopyright" "© 2026 ${APP_PUBLISHER}"
VIAddVersionKey "ProductVersion" "${APP_VERSION}"
VIAddVersionKey "CompanyName" "${APP_PUBLISHER}"

!define MUI_ICON "${ICON_FILE}"
!define MUI_UNICON "${ICON_FILE}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "欢迎安装 ${APP_NAME}"
!define MUI_WELCOMEPAGE_TEXT "本向导将把 ${APP_NAME} ${APP_VERSION} 安装到你的电脑。$\r$\n$\r$\n安装内容包括：被控端、控制端、本机信令服务与虚拟显示器组件。安装完成后，手机与电脑即可在同一局域网内互相发现并连接。$\r$\n$\r$\n点击「下一步」继续。"
!define MUI_FINISHPAGE_TITLE "${APP_NAME} 安装完成"
!define MUI_FINISHPAGE_TEXT "安装已完成，防火墙已自动放行，后续启动不会再弹出网络访问提示。$\r$\n$\r$\n主界面会显示本机连接短码和临时密码，手机端输入即可连接。"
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

LangString DESC_MAIN ${LANG_SIMPCHINESE} "被控端、控制端、信令服务、虚拟显示器驱动组件与配置模板。"
LangString DESC_DESKTOP ${LANG_SIMPCHINESE} "在桌面创建「P2P Remote PC」快捷方式。"

; 安装程序已提权；通过资源管理器以当前用户身份启动，避免被控端继承管理员令牌。
Function LaunchAgentAsUser
    Exec '"$WINDIR\explorer.exe" "$INSTDIR\${APP_EXE}"'
FunctionEnd

Section "P2P Remote PC（必需）" SEC_MAIN
    SectionIn RO

    ; 覆盖安装：先停服务与旧进程，避免 exe 被占用导致覆盖失败
    nsExec::ExecToLog 'sc stop P2PRemotePCService'
    Pop $0
    Sleep 800
    IfFileExists "$INSTDIR\android\adb.exe" 0 +3
        nsExec::ExecToLog '"$INSTDIR\android\adb.exe" kill-server'
        Pop $0
    nsExec::ExecToLog 'taskkill /IM pc-agent.exe /F'
    Pop $0
    nsExec::ExecToLog 'taskkill /IM pc-client.exe /F'
    Pop $0
    nsExec::ExecToLog 'taskkill /IM adb.exe /F'
    Pop $0
    Sleep 400

    SetOutPath "$INSTDIR"
    File /r "${PAYLOAD}\*.*"

    ; 手机投屏组件（adb + scrcpy-server）
    SetOutPath "$INSTDIR\android"
    File "G:\远程连接\tools\platform-tools\adb.exe"
    File "G:\远程连接\tools\platform-tools\AdbWinApi.dll"
    File "G:\远程连接\tools\platform-tools\AdbWinUsbApi.dll"
    File "G:\远程连接\tools\scrcpy\scrcpy-server"
    SetOutPath "$INSTDIR"

    ; 静默放行防火墙：程序级规则覆盖 WebRTC 随机 UDP 端口，避免首次启动弹窗
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Agent"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Signaling"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Client"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Signaling TCP 8443"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Discovery UDP 48899"'
    Pop $0
    ; 清掉用户以前在弹窗里点“取消”留下的同名阻止规则
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="pc-agent.exe"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="signaling-server.exe"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="P2P Remote PC Agent" dir=in action=allow program="$INSTDIR\pc-agent.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="P2P Remote PC Signaling" dir=in action=allow program="$INSTDIR\signaling-server.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="P2P Remote PC Client" dir=in action=allow program="$INSTDIR\pc-client.exe" enable=yes profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="P2P Remote PC Signaling TCP 8443" dir=in action=allow protocol=TCP localport=8443 profile=any'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall add rule name="P2P Remote PC Discovery UDP 48899" dir=in action=allow protocol=UDP localport=48899 profile=any'
    Pop $0

    ; 已在用的开机自启服务恢复运行（未安装时该命令静默失败）
    nsExec::ExecToLog 'sc start P2PRemotePCService'
    Pop $0

    ; 保留已有配置：仅在不存在 agent.toml 时复制模板
    IfFileExists "$INSTDIR\agent.toml" skip_cfg
    CopyFiles /SILENT "$INSTDIR\default_agent.toml" "$INSTDIR\agent.toml"
skip_cfg:

    WriteUninstaller "$INSTDIR\uninstall.exe"

    SetShellVarContext current
    CreateDirectory "$SMPROGRAMS\P2P Remote PC"
    CreateShortCut "$SMPROGRAMS\P2P Remote PC\P2P Remote PC.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
    CreateShortCut "$SMPROGRAMS\P2P Remote PC\卸载 P2P Remote PC.lnk" "$INSTDIR\uninstall.exe"

    WriteRegStr HKCU "Software\P2PRemotePC" "InstallDir" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayName" "${APP_NAME}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayVersion" "${APP_VERSION}"
    WriteRegStr HKCU "${UNINST_KEY}" "Publisher" "${APP_PUBLISHER}"
    WriteRegStr HKCU "${UNINST_KEY}" "DisplayIcon" "$INSTDIR\${APP_EXE}"
    WriteRegStr HKCU "${UNINST_KEY}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UNINST_KEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
    WriteRegStr HKCU "${UNINST_KEY}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoModify" 1
    WriteRegDWORD HKCU "${UNINST_KEY}" "NoRepair" 1
SectionEnd

Section "桌面快捷方式" SEC_DESKTOP
    SetShellVarContext current
    CreateShortCut "$DESKTOP\P2P Remote PC.lnk" "$INSTDIR\${APP_EXE}" "" "$INSTDIR\${APP_EXE}" 0
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_MAIN} $(DESC_MAIN)
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_DESKTOP} $(DESC_DESKTOP)
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Section "Uninstall"
    SetShellVarContext current
    Delete "$DESKTOP\P2P Remote PC.lnk"
    Delete "$SMPROGRAMS\P2P Remote PC\P2P Remote PC.lnk"
    Delete "$SMPROGRAMS\P2P Remote PC\卸载 P2P Remote PC.lnk"
    RMDir "$SMPROGRAMS\P2P Remote PC"

    ; 清理旧版 IExpress 快捷方式
    Delete "$DESKTOP\P2P Remote PC 被控端.lnk"
    Delete "$DESKTOP\P2C Remote 控制端.lnk"

    IfFileExists "$INSTDIR\pc-service.exe" 0 +3
        nsExec::ExecToLog '"$INSTDIR\pc-service.exe" --uninstall'
        Pop $0
    IfFileExists "$INSTDIR\android\adb.exe" 0 +3
        nsExec::ExecToLog '"$INSTDIR\android\adb.exe" kill-server'
        Pop $0
    nsExec::ExecToLog 'taskkill /IM pc-agent.exe /F'
    Pop $0
    nsExec::ExecToLog 'taskkill /IM pc-client.exe /F'
    Pop $0
    nsExec::ExecToLog 'taskkill /IM adb.exe /F'
    Pop $0
    Sleep 400

    ; 清理安装时添加的防火墙规则
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Agent"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Signaling"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Client"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Signaling TCP 8443"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="P2P Remote PC Discovery UDP 48899"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="pc-agent.exe"'
    Pop $0
    nsExec::ExecToLog 'netsh advfirewall firewall delete rule name="signaling-server.exe"'
    Pop $0

    DeleteRegKey HKCU "${UNINST_KEY}"
    DeleteRegKey HKCU "Software\P2PRemotePC"
    RMDir /r "$INSTDIR"
SectionEnd
