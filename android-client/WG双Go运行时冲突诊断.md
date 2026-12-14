# WireGuard 点击启动闪退诊断报告

- 日期：2026-12-02
- 工程：`G:\远程连接\android-client`，包 `com.agilecapsule.remotepc`
- 设备：小米 fuxi（2211133C），HyperOS 4.0，Android 17 / SDK 37，内核 5.15.195，arm64，4KB 页
- 结论状态：**根因已定位并经隔离对照证实；根治方案待选型实施**

## 一、现象

首页/设置页点击「WireGuard 加密隧道」开关，系统 VPN 授权确认后 App 直接退回桌面（native 闪退），无 Java 未捕获异常弹窗，协程 `runCatching` 兜底拦不住。

## 二、崩溃证据（tombstone）

两次复现（含 Tailscale 在线 / 关闭两种情况）崩溃帧完全一致：

```
signal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault addr 0x0000000000000038 (read)
Cause: null pointer dereference
pid ..., tid ..., name: DefaultDispatch
backtrace:
  #00 pc 0000000000110a60  base.apk!libwg-go.so (offset 0x4630000)
```

- 崩溃全部落在 `libwg-go.so` 内部，单帧，无 Java/native 附加栈（Go 栈帧未留存）。
- 崩溃指令 `ldr x4, [x28, #0x38]`，其中 `x28 = 0`；x28 为 Go 函数序言经 goroutine 链取出的指针，属于**进入 Go 运行时绑定当前 goroutine/线程（M/g）阶段**的空指针解引用，不是业务配置空指针。
- 时序日志：`Load libwg-go.so ok` → `Bringing tunnel home UP` → `Requesting to start VpnService` → 约 66ms 后 SIGSEGV。
- `libwg-go.so` 构建信息：Go 1.24.3，wireguard-android tunnel 1.0.20260102 自带。

## 三、对照实验（决定性）

工程内同时内嵌了两套 Go 编写的 native 运行时：

| native 库 | 来源 | 角色 |
|---|---|---|
| `libgojni.so`（约 43 MB） | 自研 Tailscale bridge（gobind） | 公网组网 Tailscale 节点 |
| `libwg-go.so`（约 3.3 MB） | wireguard-go（官方 tunnel 库） | WG 用户态隧道 |

实验：从打包中排除 `libgojni.so`（Tailscale Go 库），其余代码不变，重新安装启动：

- App 正常启动，无 `UnsatisfiedLinkError` / `ExceptionInInitializerError`。
- 点击 WG 开关，隧道完整拉起：
  - `Device started`、`Interface state was Down, requested Up, now Up`
  - `peer(rejV…5ZQI) - Received handshake response`（握手成功）
  - 收发字节 `↓ 3.4 KB ↑ 3.3 KB`，状态栏 VPN 图标出现
- 运行期间**未产生新 tombstone**（最新崩溃仍为排除前的 19:16 记录）。

### 对照结论

- 排除 Tailscale Go 库后，WG 在同一设备、同一配置、同一代码路径下**稳定在线并握手成功**。
- 因此闪退根因不是 WG 配置错误、不是 16KB 对齐（内核 4KB 页）、不是设备网络问题，而是：
  > **主进程内同时加载两个静态链接 Go runtime（libgojni + libwg-go）。第二个 Go runtime 在线程上初始化/绑定 goroutine 与 M 结构时，读到被第一个 runtime 污染或为空的线程局部状态，触发空指针 SIGSEGV。**

## 四、已排除的方向

- **16KB 页对齐**：`getconf PAGE_SIZE = 4096`，so `p_align=0x4000`，4KB 内核可正常 mmap；加载日志 `ok`，非对齐导致的映射失败。
- **WG 配置非法**：`Config.parse` 在 Java 侧通过；隔离实验用同一份内置配置握手成功。
- **协程兜底缺失**：崩溃为 native signal，不经过 Java 未捕获异常处理器，`runCatching` 无法拦截（属预期）。
- **WebRTC C++ 库冲突**：`libjingle_peerconnection_so.so` 为 C++，不带 Go runtime；隔离包仍保留它，WG 正常。

## 五、根治方案对比

Go c-shared 二进制一旦 `dlopen` 不能卸载，其 runtime 全局状态在进程内驻留；同进程先后加载两个 Go runtime 无法靠「互斥使用」规避。必须做**进程隔离**或**替换其中一个 Go 实现**。

| 方案 | 做法 | 优点 | 代价 / 风险 | 推荐度 |
|---|---|---|---|---|
| A. WG 后端独立进程 | 新增 `:wg` 进程与宿主 Service，进程内实例化 `GoBackend`，主进程经 AIDL（或 Intent+广播）转发 start/stop/统计；`GoBackend$VpnService` 同置 `:wg` 进程 | 主进程保留 Tailscale Go；两套 runtime 物理隔离，互不影响；两条链路都可用 | 需新增 AIDL 接口、跨进程状态同步（Statistics/握手/收发）、Manifest 进程声明；中等重构 | ★★★★★ |
| B. Tailscale 节点独立进程 | 把自研 bridge 挪到独立进程，主进程只留 WG Go，bridge 经本地 IPC 访问 | 主进程单 Go；bridge 源码在己方手中 | gobind JNI 绑定与进程模型需重写为 IPC；轮询状态跨进程改造 | ★★★☆ |
| C. 产品层互斥 + 隐藏 WG 入口 | UI 上 Tailscale/WG 二选一，不做隔离 | 改动最小 | **不可靠**：so 已加载后 runtime 驻留，互斥使用不能消除已加载的第二个 runtime，仍可能崩；只能作为过渡止血 | ★★ |
| D. 替换为非 Go WG 实现 | 用 boringtun（Rust）等用户态实现替代 wireguard-go | 彻底脱离 Go 冲突 | 需集成 Rust 库并重写后端，成本最高；tunnel 库不直接支持 | ★★ |

## 六、方案 A 落地要点（待实施）

1. **AIDL 接口**（如 `IWgBackend.aidl`）：`startTunnel(String config)` / `stopTunnel()` / `getState()` / `getStatistics()` / `getHandshakeEpoch()`，回调或轮询回传 `WgStatus`。
2. **`:wg` 进程宿主 Service**：`onCreate` 内 `GoBackend(context)`；收到 AIDL 调用后在该进程线程执行 `setState(...)`；统计由宿主进程内 3s 轮询后序列化回传。
3. **主进程代理**：`WgTunnelManager` 改为绑定 `:wg` 服务的代理实现，对外保留现有 `status: StateFlow<WgStatus>` 与 `start/stop/prepareVpnPermission/importConfig` 接口，UI 层（首页卡片、设置页）无需改动。
4. **VPN 授权**：`VpnService.prepare` 仍在主进程 UI 线程发起（包级授权），授权结果透传给 `:wg` 进程 bind 服务。
5. **Manifest**：宿主 Service 与 `GoBackend$VpnService` 声明 `android:process=":wg"`，`BIND_VPN_SERVICE` 权限不变。
6. **附带小问题**：日志 `UAPIOpen: mkdir /data/data/com.wireguard.android: permission denied` 为官方代码写死的 UAPI 路径告警，不影响隧道握手；独立进程时一并评估改为私有目录。

## 七、本次已落地的附带修复

- 首页 WG 卡片开关回调遗漏：`prepareVpnPermission()` 返回 `null`（已授权）时原先既不拉授权框也不调用 `onStart()`，导致开关点了无反应；已补为「已授权直接 `onStart()`」。设置页原逻辑正确，未改。
- 首页 WG 入口卡片已就位（状态点/标题/副标题/开关/收发字节/握手时间）。

## 八、复现与验证命令

```powershell
$adb='C:\Program Files (x86)\Android\android-sdk\platform-tools\adb.exe'
# 崩溃 tombstone
& $adb shell ls -lt /data/tombstones/
& $adb pull /data/tombstones/tombstone_05 .tombstone_05
# 实时日志（关注 WireGuard/GoBackend、signal、SIGSEGV）
& $adb logcat -v threadtime | Select-String 'WireGuard|signal|SIGSEGV|wg-go|GoBackend'
# 设备信息
& $adb shell getprop ro.build.version.release   # 17
& $adb shell getprop ro.build.version.sdk       # 37
& $adb shell getconf PAGE_SIZE                  # 4096
```

## 九、最终落地与真机验证结果（方案 A 已实施）

### 进程隔离架构

- **主进程** `com.agilecapsule.remotepc`：UI、信令、WebRTC、Tailscale Go（`libgojni.so`）。
- **`:wg` 进程** `com.agilecapsule.remotepc:wg`：宿主服务 `WgHostService` 在该进程内构造 `GoBackend` 并持有 wireguard-go（`libwg-go.so`）；两个 Go 运行时分处两个进程，互不污染。

### 新增 / 改动文件

| 文件 | 作用 |
|---|---|
| `aidl/.../wg/ipc/IWgBackend.aidl` | 跨进程接口：`startTunnel(ini)` / `stopTunnel()` / `getStatus()`，返回码 0/1/2/3/4/5/6/-1 |
| `wg/WgHostService.kt` | `:wg` 进程宿主，进程内 `GoBackend` + 匿名 `Tunnel`，实现 AIDL；异常映射为结果码；统计本地取数填 `Bundle` 回传 |
| `wg/WgTunnelManager.kt` | 主进程改为 AIDL 代理：`bindService` 连接 `WgHostService`，转发启停，3s 轮询 `getStatus()` 更新 `WgStatus`；`prepareVpnPermission()` 仍在主进程 UI 发起 |
| `AndroidManifest.xml` | `WgHostService` 与 `GoBackend$VpnService` 均声明 `android:process=":wg"` |

### 真机验证（小米 fuxi / Android 17 / SDK 37）

- Tailscale 在线（主进程 `libgojni` 已加载，虚拟 IP 100.121.222.106）状态下点击 WG 开关：
  - 主进程存活，`:wg` 进程被拉起；**无 SIGSEGV / SIGABRT / FATAL**。
  - 隧道 `Device started`、`now Up`、`Received handshake response`（握手成功），收发字节 `↓4.7 KB ↑3.6 KB`，状态栏 VPN 图标出现。
- 关闭 WG：各 worker 正常 stopped，UI 回到未连接，Tailscale 保持在线。
- 二次开启：再次 `now Up` / `Device started` / 握手成功，进程稳定。

### 构建注意事项（中文工程路径坑）

- 工程根 `G:\远程连接` 含中文，AGP 编译 AIDL 时按系统默认编码解析依赖文件会抛 `MalformedInputException`。已做两处规避，**迁移工程到纯 ASCII 路径前请勿移除**：
  - `app/build.gradle.kts`：`layout.buildDirectory = file("G:/AgileDev/build/android-client/app")`（构建输出重定向到 ASCII 路径）。
  - AIDL 源码置于纯 ASCII 目录 `G:/AgileDev/aidl`，并在 `sourceSets.main.aidl.srcDirs` 指向该目录；AIDL 文件内只用 ASCII 英文注释。
- 后续若把整个工程移动到无中文路径，可去掉上述重定向，把 AIDL 移回 `app/src/main/aidl`。

### 遗留小项

- `UAPIOpen: mkdir /data/data/com.wireguard.android: permission denied`：官方库写死的 UAPI 目录告警，不影响隧道；如需消除，需在宿主进程内把 UAPI 路径改到私有目录（涉及 fork 库行为，暂不处理）。

## 十、WG 配置扫码导入（后加功能）

### 实现

- 入口：设置 → WireGuard 隧道 → 导入配置 →「扫码导入配置」，扫码页作为全屏覆盖层（置于可滚动 Column 之外）。
- 预览：CameraX 1.4.1（camera-core / camera-camera2 / camera-lifecycle / camera-view）。
- 识别：ML Kit `barcode-scanning` 17.3.0，**bundled 离线模型**（libbarhopper_v3.so 等打入 APK），不依赖 GMS；仅识别 QR_CODE。
- 结果：识别到首个有效内容即去抖回调，复用既有 `importWgConfig` 走 conf 格式校验 → AndroidKeyStore 加密落盘；非 conf 内容会被校验拦下并 toast 提示。
- 权限：Manifest 声明 `CAMERA`，相机特性 `required="false"`，避免无相机设备被拒收；运行时按需请求授权，拒绝后可去系统设置开启。
- 混淆：proguard 补 `-keep` CameraX / ML Kit / `com.google.android.gms.vision` 及所有 JNI 原生方法。

### 边界与待复测

- 当前只识别 **conf 文本二维码**（`[Interface]` / `[Peer]` 段落）；WireGuard 官方 `wg://` 分享 URI 暂未解析，扫到会按格式错误提示。
- 本次设备 USB 掉线，未做真机扫码复测；debug / release 均编译通过，release 内扫码 native 库完整保留。重连设备后建议实测：开相机权限 → 对准 conf 二维码 → 自动导入。


