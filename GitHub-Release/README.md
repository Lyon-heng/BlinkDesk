# BlinkDesk (P2P Remote PC) · v0.2.0

低延迟跨端远程桌面与移动投屏控制工具（Windows 被控/控制端 + Android 控制/被控端），支持局域网免信令直连、P2P ICE 打洞、Tailscale/WireGuard 组网以及自定义 TURN 中继。

## 发布包清单（`v0.2.0`）

| 文件名 | 适用平台 | 说明 |
| :--- | :--- | :--- |
| `BlinkDesk-v0.2.0-Windows-Setup.exe` | Windows 10/11 (x64) | 标准安装版：自动配置防火墙放行规则、集成虚拟显示器驱动与无线投屏组件，支持覆盖升级 |
| `BlinkDesk-v0.2.0-Windows-Portable.zip` | Windows 10/11 (x64) | 绿色便携版：解压即用，首次运行自动在本机生成独立身份密钥与默认配置 |
| `BlinkDesk-v0.2.0-Android.apk` | Android 8.0+ (arm64-v8a) | 官方签名正式版：支持控 Windows PC / 互控 Android 手机，内置可选 WireGuard 与 Tailscale 接入 |

## 核心特性

- **硬件级编解码**：Windows 端 DXGI 桌面采集 + NVENC / MediaFoundation H.265 硬件编码与 GPU D3D11VA 硬解（支持指定 GPU 设备解码、高帧率 120/240 FPS 链路）。
- **零明文安全鉴权**：Ed25519 设备身份签名 + Argon2id 零知识挑战应答 + SAS 指纹核验，支持按需开启同局域网免密直连。
- **跨设备全功能**：剪贴板双向同步、多显示器切换与自研 IddCx 虚拟显示器（VDD）、虚拟手柄/触控映射、手机屏幕无线反向投屏。
- **纯净隐私边界**：所有发行包均不包含任何预设私钥、本机设备身份文件（`identity.key`）、运行日志、服务器地址或第三方动态 DNS 凭据；所有密钥均在用户首次启动时于本地安全生成。

## 快速上手

1. **Windows 端**：下载运行 `BlinkDesk-v0.2.0-Windows-Setup.exe` 完成安装（或解压 `BlinkDesk-v0.2.0-Windows-Portable.zip` 后以管理员身份运行一次 `首次使用-管理员放行防火墙.bat` 并启动 `pc-agent.exe`）。
2. **Android 端**：安装 `BlinkDesk-v0.2.0-Android.apk`，在同一局域网内点击「扫描刷新」即可自动发现设备名称并连接；跨网使用可在设置页导入个人 WireGuard 配置、登录 Tailscale 或配置自建信令/TURN 服务器。

## 校验发布文件完整性

在 GitHub Releases 页面下载后，可通过 `v0.2.0/SHA256SUMS.txt` 核验文件哈希（PowerShell 示例：`Get-FileHash .\BlinkDesk-v0.2.0-Windows-Setup.exe -Algorithm SHA256`）。

## 开源许可

本项目以 GNU General Public License v3.0 or later 发布，详见 [LICENSE](./LICENSE) 与 [NOTICE](./NOTICE)。
