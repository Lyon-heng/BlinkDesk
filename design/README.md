# P2P Remote PC · 跨端 UI 与图标

一套设计同时落在两端：Android 控制端（手机）与 Windows 被控端（桌面）。产物分三类——可点开的设计稿、可直接拷进工程的图标与主题资源、以及这份取舍说明。

- 设计稿（单文件，可直接双击打开）：`ui-preview.html`（01–07 节，07 为平板双栏与横屏远控）
- 图标与落地资源：`assets/`、`png/`、`android/res/`、`windows/`、`tray/`
- Compose 主题与组件：`compose/RemotePcTheme.kt`（已在工程里落为 `ui/theme/Theme.kt` + `Components.kt`）
- 生成脚本（可复现）：`scripts/make-assets.ps1`
- 验收截图：`_lab/`（分节截图、浅色对照、图标尺寸检查）

---

## 1. 方向与理由

**Live Link —— 仪器感暗色，单一信号绿。**

远控是一个「长时间盯着画面」的工具，界面本身不该抢注意力。所以：底色压到近黑（`#05080D` / `#0B1119`），所有容器只比底色亮一档，层级靠 1px 描边和玻璃模糊拉开，不靠大色块。整份界面只有一种彩色被允许高频出现——信号绿 `#35E0A1`，且只承担一个语义：**这条链路现在是活的**。延迟、码率、帧率这些数字用等宽字形（tabular-nums），因为它们会跳，跳的时候不能带着整行文字左右晃。

品牌母题是**连接胶囊**：同一枚状态胶囊同时出现在手机顶部浮层、桌面状态卡、桌面悬浮 overlay 和托盘菜单首行。跨设备不用读文字也知道「现在是同一个状态」。

对标的是 Parsec / ToDesk 的功能密度，但视觉上向 Apple 的「材质分层」靠：浮层用 `backdrop-filter` 做真实的模糊，而不是拿半透明白色叠在暗底上——后者在暗色主题里会发灰。动效全部按 Apple 的弹簧参数写（`damping` + `response`，不是 `duration`），交互在 pointer-down 就响应，不等松手。

三份 Skill 的分工：`oil-ui` 定流程与验收口径（先方向、再结构、再取证据、最后评审与说明）；`apple-design` 定材质、弹簧、字号 tracking、减弱动态策略；`ui-ux-pro-max` 当检查清单用（对比度、触控尺寸、图标不用 emoji、语义色 token、表单就地报错）。

---

## 2. 做了什么

**手机端（390 × 844 真机尺寸，三屏）**

1. **连接页**：一条主路径。最近设备是一张带缩略图的卡，主按钮「连接这台电脑」；口令 / 短码是两个并列入口；在线设备与已保存设备分组，右侧直接给延迟，整行可点。工程参数（TURN、IPv6、码率）全部不进主屏。
2. **远控页**：竖屏分上下半身。上半是按宽度铺满的画面（16:10，232 dp 高），下半是独立的触控板区——单指移动、双指滚动、长按右键都在这里完成，左右键做成 48 dp 实体块。模式切换（触屏 / 触控板 / 键盘）用分段控件，贴在触控板上方。顶部两枚胶囊：左边只读状态，右边才是按钮，断开单独红色放在最右。
3. **设置页**：三组决策（画面与传输 / 连接策略 / 中继），加一组诊断。每组都有「现在的值」跟着标题走，滑杆旁实时显示数字。

**桌面端（1280 × 800）**

授权台：6 位连接码是唯一主角（3+3 分组，中间两位用绿色），下面依次是「复制手机口令」「换一个密码」、密码卡、最近授权、三步引导。右栏是会话状态卡、四条链路状态（信令 / 直连 / 中继 / 加密）、60 秒延迟 sparkline、最近会话。底栏两个开关（开机自启、关闭窗口驻留托盘）。另有托盘菜单（320 px）与屏幕顶部悬浮胶囊两个跨端组件样例。

**规范页**：语义色板、字阶（34/28/21/15/13/11）、圆角（26/18/12/8/胶囊）、组件样例（primary / secondary / chips / switch / danger / input）、动效表（damping 与 response 的具体值）、三平台映射（手机 / 平板 600–1023 / 桌面 ≥1024）。

**自适应（07 节）**

1. **平板 1024 × 768 双栏**：左 248 px 是设备 rail（在线 / 已保存 / 底部信令状态），右栏 286 px 只放「这一次」——本次会话的四项指标、SAS、密码、链路质量、对电脑操作；主区左侧是预览 + 粘贴 / 短码 + 连接主按钮 + 最近会话，底部有一行「列表来自信令广播」的说明收口。两栏底部都对齐到面板底边，不留空。
2. **横屏远控 844 × 390**：16:10 画面按 0.44 缩放居中留黑边，不裁切、不拉伸；左上只读状态胶囊、右上操作胶囊，底栏一条（触屏 / 触控板 / 键盘 / 左键 / 右键 / 断开），手指不挡画面。

**图标**：屏幕在前、手机从右下咬入。做了两档：≥48 px 用主版（白描边屏 + 绿手机 + 光晕投影）；<48 px 用加粗剪影版（描边 64、去光晕与投影），保证 16 px 还认得出「屏幕 + 绿块」。导出 PNG 16–1024、Android 自适应三层（前景 / 单色 / 底板）、圆形版、Windows `.ico`（7 档）、托盘 16/20/24/32。

---

## 3. 没做什么

- **业务逻辑一行没动**。改动只发生在 UI 层：三个 Screen、`MainActivity` 的主题调用、`AndroidManifest` 的图标属性、`res/` 图标资源。`RemoteViewModel`、信令、WebRTC、`GestureMapper` 与那段单一 `pointerInput` 手势状态机原样保留。
- **没有造功能**。界面上的每一项都能在源码里找到对应实现：粘贴 `pcremote://`、6 位短码、SAS 四位核验、分辨率预设、30/60/90/120 帧率、1000–25000 kbps、多显示器、剪贴板推送、锁定 / 重启 / 关机二次确认、虚拟键盘、触控板模式、H.264/H.265 硬解、IPv6 优先、自动重连 5 次、TURN 自定义。设置页最后一组是「关于」（版本 / 媒体栈 / 鉴权方式），不是假入口。
- **没有在真机或模拟器上跑起来截图**。本机 `adb devices` 为空、SDK 里也没有 emulator，`assembleDebug` 只证明「能编译出 APK」，不证明像素与稿子一致。视觉判断仍以 `_lab/s01…s07.png` 为准。
- **桌面被控端没有改代码**。`pc-host` 是 Win32 自绘窗口 + tray-icon，没有现代 UI 框架；04 节是提案，不是已实现的界面。
- **没有做浅色主题的全套分节验收**，只抽了连接页与桌面端两屏验证（见 `_lab/light-s01.png`、`_lab/light-s04.png`）。

---

## 4. 评审

**没有做独立评审。** 本轮是单人自检，没有第三方按 10 分制打分，所以不给分数，只列已经发现并修掉的问题和仍然存在的判断：

| 轮次 | 发现 | 处理 |
| --- | --- | --- |
| 1 | 暗色 `surface` 与底色只差 3%，卡片糊成一片 | 把 `app-bg` 提到 `#0B1119`、`surface` 提到 `#111A26`，层级重新拉开 |
| 2 | 连接页缩略图是一块白方块，不像桌面 | 重做成「深色壁纸 + 小窗口 + 任务栏 + 绿色指针」 |
| 3 | 远控页把 1350 px 的桌面裁掉一半，被一个巨大白色窗口占满 | 改成「画面按宽度铺满 + 下方独立触控板」，桌面按 0.2755 缩放塞进 372 × 232，不再裁切 |
| 4 | 设置页内容超出屏幕，卡片互相压住 | 收紧行高与间距、去掉一个重复 chip 行，改成可容纳的密度 |
| 5 | 桌面端左栏密码卡与提示之间空 300 px、右栏网络卡与最近会话之间空 260 px | 左栏补「最近授权」+「三步引导」，右栏补「60 秒延迟曲线」，两栏底部对齐 |
| 6 | 托盘样例里的假窗口是一块纯白 | 换成深色小窗口（标题条 + 侧栏 + 四格内容） |
| 7 | 图标节 32/24/16 三档破图 | 小尺寸 PNG 未导出，补 `icon-16/20/24/32.png` |
| 8 | 规范页左右面板被拉成等高，左栏底部空 120 px | `.panels{align-items:start}` |
| 9 | 平板右栏 4 张卡之后到面板底部空 300 px | 补「链路质量」卡 + 让说明条 `margin-top:auto` 贴底，两栏底边齐平 |
| 10 | 平板左栏最近会话下面也空 100 px | 补一行「列表来自信令服务器的在线广播」收口 |
| 11 | 1024 平板 + 352 notes 同排会换行 | `.tbl-wrap{width:942px}` + `.tbl{transform:scale(.92)}` 整块缩放，不缩小设计尺寸 |

仍然存疑、留待真机验证的：触控板区的高度在 6.1–6.7 寸机型上是否够拇指行程；`backdrop-filter` 在低端 Android 上的掉帧成本；60 秒 sparkline 在真机上是否需要降采样。

---

## 5. 删掉的文字

设计过程中被砍掉的界面文案（避免为了「显得完整」而堆字）：

- 连接页底部原来有一张「找不到电脑？」帮助卡 → 删掉。它和「在线设备为空」的状态重复，真正的引导应该出现在空列表里，而不是常驻。
- 远控页原来浮在底部的「双指滚动 · 长按右键」提示胶囊 → 删掉，改成触控板区里一行 9.5 px 的弱提示。手势说明不该占一个可点区域。
- 桌面端「24 小时内有效 · 手机粘贴口令后自动填入地址、短码与密码」保留，但删掉了重复的「安全提示」第二段——同一件事在密码卡下方已经说过一次。
- 设置页删掉「自定义」分辨率 chip。四个预设已经能覆盖绝大多数场景，自定义值放在长按预设的弹层里，不占主行。

---

## 6. 怎么用这些资源

**Android**

```
android/res/
├── mipmap-mdpi … mipmap-xxxhdpi/   ic_launcher(_round/_foreground/_monochrome).png
├── mipmap-anydpi-v26/              ic_launcher.xml, ic_launcher_round.xml
├── drawable/                       ic_launcher_background.xml（渐变底板）
└── values/                         colors.xml
```

整目录拷到 `android-client/app/src/main/res/`，然后在 `AndroidManifest.xml` 的 `<application>` 上加：

```xml
android:icon="@mipmap/ic_launcher"
android:roundIcon="@mipmap/ic_launcher_round"
```

**这两步本轮已经做完了**（见第 7 节），`design/android/res/` 与工程里的 `app/src/main/res/` 现在是同一份。

主题：`ui/theme/Theme.kt` + `ui/theme/Components.kt` 已在 `app/src/main/java/com/agilecapsule/remotepc/ui/theme/` 下，`MainActivity` 已换成 `RemotePcTheme { ... }`。`design/compose/` 里的同名文件是给设计侧同步看的副本，token 与 `ui-preview.html` 的 `:root` 一一对应。

**Windows**

`windows/app.ico`（16/24/32/48/64/128/256 七档）直接用于 exe 资源与窗口图标；`windows/icon-*.png` 用于关于页、安装器。`tray/tray-16/20/24/32.png` 给 `tray-icon` 用（托盘图标必须用 <48 的加粗版，否则 16 px 会糊）。

**通用**

`png/icon-1024…16` 用于商店页、文档、README。`assets/*.svg` 是矢量源，改色板直接改 `app-icon.svg` 里的 `--icon-accent`。

**图标四条规则**

1. 安全区 66%：自适应前景的图形不越过 72/108 dp，圆形、方形、水滴形裁切都不切到手机与屏幕。
2. <24 px 换剪影版 `app-icon-small.svg`（描边 4 px、无光晕、无投影），保证 16 px 仍有「屏幕 + 手机」两个面。
3. 不改色、不旋转、不加字。信号绿只属于手机那块面；底板渐变提供唯一的光源方向（左上）。
4. 四周留白 ≥ 1/8 边长，任何系统圆角或托盘背景都不贴边。

---

## 7. 落地到 Android 工程

本轮把设计稿搬进了 `android-client`，改动只在 UI 层：

| 文件 | 改动 |
| --- | --- |
| `ui/theme/Theme.kt`（新建） | token → Material3：Dark / Light 两套 colorScheme、8 档字阶、5 档圆角、`RemotePcTheme` |
| `ui/theme/Components.kt`（新建） | `PcCard`、`PcChip`、`PcPrimaryButton`、`PcGhostButton`、`PcSectionLabel`、`StatusDot`、`MiniDesktopThumb`、`PcMetric` |
| `ui/ConnectScreen.kt` | 重排；`BoxWithConstraints` 在 `maxWidth ≥ 600.dp` 时出双栏（左 248 dp 设备 rail + 右侧详情，详情限宽 620 居中），窄屏走单列；`parseInviteToken` 与四个回调保持不变 |
| `ui/SettingsScreen.kt` | 换掉 TopAppBar 与默认 chips：四组卡（画面 / 码率帧率 / 连接策略 / TURN + 关于），内容限宽 640 居中，滑杆与开关换 token 色；`AppSettings` 字段与保存逻辑不变 |
| `ui/RemoteDesktopScreen.kt` | 画面层与手势状态机原样保留；顶部改为「左链路胶囊 + 右圆形菜单」，底部改模式条（触屏 / 触控板 / 键盘）+ 红色断开；抽屉按「会话 / SAS / 画质 / 显示器 / 操作 / 断开」重排 |
| `MainActivity.kt` | `MaterialTheme(darkColorScheme())` → `RemotePcTheme { }`，并加 `enableEdgeToEdge()` |
| `AndroidManifest.xml` | 加 `android:icon="@mipmap/ic_launcher"`、`android:roundIcon="@mipmap/ic_launcher_round"` |
| `res/` | 拷入 `mipmap-*`、`mipmap-anydpi-v26/`、`drawable/ic_launcher_background.xml`、`values/colors.xml` |

验证：`gradlew.bat :app:assembleDebug` 通过（JDK 17 + SDK 35），产物 `app/build/outputs/apk/debug/app-debug.apk`（约 63 MB，大头是 WebRTC aar）。

**与稿子有意不同的三处**

1. 横屏稿底栏有「左键 / 右键」两个实体键；落地版没有。现有手势是「点按 = 左键、长按 400 ms = 右键」，再加两个键会和画面手势抢事件。设计稿保留它们作为下一轮可选项。
2. 稿子的顶部浮层是黑色半透明长条；落地版拆成「左侧只读状态胶囊（点按开面板）+ 右侧圆形菜单」。状态不该长得像按钮。
3. 平板右栏的「链路质量」卡（丢包 / 抖动）在 Compose 版没有——`RemoteSessionUiState` 里目前只有 `rttMs` 与码率，没有丢包与抖动字段，等协议侧补上再加。

---

## 8. 无障碍与触控清单

- 正文对比度 ≥ 12.6:1，辅助文字 ≥ 4.7:1（`text-2` on `app-bg`），信号绿 on 暗底 ≥ 9:1。
- 最小点击区 44 × 44（手机）/ 32 × 32（桌面），胶囊内按钮之间留 8 px。
- 图标全部为手绘 SVG symbol，不用 emoji；每个纯图标按钮都有 `aria-label`。
- 表单错误就地显示在按钮上方，不清空已填内容。
- 减弱动态：关掉位移与缩放，只保留 200 ms 交叉淡入；不使用无限循环的呼吸灯做唯一状态指示（绿点始终配合文字）。
- 字号随屏宽调整 tracking，标题 −0.02 ~ −0.035 em；数字统一 tabular。

---

## 9. 证据文件

| 文件 | 内容 |
| --- | --- |
| `_lab/s01.png` … `_lab/s06.png` | 六节分节验收截图（深色） |
| `_lab/s07.png` | 07 自适应节：平板双栏 + 横屏远控（本轮已修空区） |
| `_lab/light-s01.png`、`_lab/light-s04.png` | 浅色主题抽验 |
| `_lab/lab.png`、`_lab/lab2.png` | 图标两轮方向探索（4 候选 → 4 变体 × 5 档） |
| `_lab/main24.png` / `_lab/small24.png` / `_lab/small16.png` | 主版与剪影版在 24/16 px 的 8× 放大对比 |
| `_lab/s02c.png`、`_lab/video-zoom.png` | 远控页重构过程与画面局部放大 |

`_lab/` 里其余是脚本中间产物，可随时删；上面这几个是评审依据，建议留着。
