# BlinkDesk v0.2.0 Release Notes

## 下载与校验

- **Windows 安装版（推荐）**：`BlinkDesk-v0.2.0-Windows-Setup.exe`
  - 内置安装向导与卸载程序，自动写入 Windows 防火墙放行规则，支持在旧版本运行状态下安全覆盖升级。
- **Windows 绿色便携版**：`BlinkDesk-v0.2.0-Windows-Portable.zip`
  - 解压至任意可写目录后双击 `启动 BlinkDesk.bat` 或 `pc-agent.exe` 即可使用（首次跨机连接建议右键管理员运行 `首次使用-管理员放行防火墙.bat`）。
- **Android 正式版**：`BlinkDesk-v0.2.0-Android.apk`（`arm64-v8a`，已签名）

> 下载后请核对同目录 `SHA256SUMS.txt` 中的 SHA-256 校验值。

## 本版本主要亮点

1. **全新冰晶透明视觉界面**：PC 控制台、PC 客户端与 Android 端全页面统一悬浮磨砂卡片、柔和环境光底盘与高对比矢量图标，全面提升多屏与高 DPI 清晰度。
2. **GPU 解码与高帧率增强**：Windows 控制端默认优先 GPU 硬件解码，新增连接电脑时指定目标 GPU 设备解码选项，支持高帧率流畅远控。
3. **局域网设备识别优化**：扫描发现 Android 与 Windows 设备时优先显示友好设备名称与路线标签（局域网 / 免密 / 极速），不再仅显示原始 IP。
4. **锁屏与 UAC 安全桌面控制**：`pc-service` 新增 `LocalSystem` 安全桌面助手（`--desktop-helper`），支持在 Windows 锁屏（`Winlogon`）与 UAC 弹窗下正常传输画面、输入密码解锁及发送 `Ctrl+Alt+Del`（SAS）；安装程序同步自动注册并启动系统后台服务。
5. **隐私与安全加固**：移除所有默认外网端点与内置 VPN 凭证，首次启动本地独立生成 `identity.key` 与临时密码（Windows 端自动通过 DPAPI 加密持久化，Android 端通过 AndroidKeyStore 加密存储）。
