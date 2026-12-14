# BlinkDesk

![BlinkDesk 宣传图](docs/assets/blinkdesk-banner.png)

WebRTC ICE P2P + Coturn TURN 中继兜底的手机控 Windows 远程桌面系统。

## 目录结构

- `signaling-server/` — **模块 A**：Go WebSocket 信令服务（Ed25519 JWT 鉴权、挑战应答路由、Coturn 临时凭据签发、纯 SDP/ICE 转发）
- `infra/` — **模块 A 部署配置**：Coturn 双栈（IPv6 + IPv4 / UDP 3478 + TURNS TLS 443）与 Docker Compose 编排
- `pc-host/` — **模块 B + 集成适配**：Rust Windows 被控端工作空间（`pc-core`、`pc-capture`、`pc-encoder`、`pc-input`、`pc-webrtc`、`pc-agent`、`pc-service`、`pc-capsule`）
- `android-client/` — **模块 C**：Android 控制端（Kotlin + Jetpack Compose + `io.github.webrtc-sdk:android` H.265 硬解 + Argon2id 零明文鉴权 + 触屏手势映射）
- `scripts/` — 跨进程端到端联调脚本（`run_e2e.ps1`）
- `vdd-driver/` — **自研 IddCx 虚拟显示器驱动**（UMDF2、按需创建/拆除、EDID 三档、Rust 侧 `pc-capture` 自动接管，Parsec VDD 仅作回退）

## 模块 A 本地运行与测试（需 Go 1.23+）

```powershell
cd signaling-server
go mod tidy
go test -v -race ./...
```

## 模块 B（Windows 被控端）本地编译与测试（需 Rust + MSVC Build Tools）

```powershell
cd pc-host
cargo test --workspace
cargo build --release --bin pc-agent --bin pc-service

# 注册为开机自启 Windows Service（需管理员权限）
.\target\release\pc-service.exe --install
```

## 模块 C（Android 控制端）编译与单测（需 JDK 17 + Android Studio / Gradle）

```powershell
cd android-client
# 含 Android SDK 路径配置：local.properties 中设置 sdk.dir=C:\\Program Files (x86)\\Android\\android-sdk
./gradlew testDebugUnitTest assembleDebug
```

## 跨端端到端联调验证（Go 信令 + Rust 被控端 + WebRTC DataChannel）

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\run_e2e.ps1
```

## Docker 一键部署（Linux 服务器，推荐开启 IPv6）

```bash
cd infra
cp .env.example .env
# 编辑 .env 填入 COTURN_STATIC_SECRET、SIGNALING_ED25519_SEED_B64 与公网域名/IP
chmod +x coturn/init-certs.sh
./coturn/init-certs.sh turn.example.com
docker compose up -d --build
```

### 防火墙放行端口清单

| 端口 | 协议 | 用途 |
| :--- | :--- | :--- |
| `8443` | TCP | Go WebSocket 信令（建议前置 Nginx/Caddy 做 WSS TLS 终结） |
| `3478` | UDP / TCP | Coturn STUN + TURN（IPv4 & IPv6） |
| `443` | TCP | Coturn TURNS (TLS over TCP) 穿透 UDP 封锁防火墙 |
| `49152-65535` | UDP | Coturn TURN Relay 媒体端口池 |
