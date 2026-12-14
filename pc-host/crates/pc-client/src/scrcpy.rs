//! 纯 Rust scrcpy v5.0.1 客户端引擎（USB 有线 + 局域网无线调试 ADB）。
//!
//! 直接复用 BlinkDesk 的 Media Foundation GPU 硬解与自绘无边框窗口，
//! 不弹出任何第三方黑框窗口，实现 60/120fps 低延迟投屏、原生底层触控、
//! 息屏控制、双向剪贴板、H.264 录制与断线自动重连。
//!
//! 参考实现：Genymobile/scrcpy v5.0.1（app/src/{server,demuxer,control_msg}.c）。

use std::io::Write;
use std::net::TcpListener;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use pc_core::protocol::{MouseButton, PointerAction};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use uuid::Uuid;

use crate::clipboard::Clipboard;
use crate::gui::InputEvent;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SCRCPY_SERVER_VERSION: &str = "5.0.1";
const DEVICE_SERVER_PATH: &str = "/data/local/tmp/scrcpy-server.jar";

// scrcpy v5.0.1 demuxer flags (app/src/demuxer.c)
const SC_CODEC_ID_H264: u32 = 0x6832_3634; // "h264"
const SC_CODEC_ID_OPUS: u32 = 0x6f70_7573; // "opus"
const SC_PACKET_FLAG_CONFIG: u64 = 1u64 << 62;
const SC_PACKET_FLAG_KEY_FRAME: u64 = 1u64 << 61;

// scrcpy v5.0.1 control message types (app/src/control_msg.h)
const SC_MSG_INJECT_KEYCODE: u8 = 0;
const SC_MSG_INJECT_TOUCH_EVENT: u8 = 2;
const SC_MSG_INJECT_SCROLL_EVENT: u8 = 3;
const SC_MSG_BACK_OR_SCREEN_ON: u8 = 4;
const SC_MSG_EXPAND_NOTIFICATION_PANEL: u8 = 5;
const SC_MSG_GET_CLIPBOARD: u8 = 8;
const SC_MSG_SET_CLIPBOARD: u8 = 9;
const SC_MSG_SET_DISPLAY_POWER: u8 = 10;
const SC_MSG_ROTATE_DEVICE: u8 = 11;

// Android MotionEvent / KeyEvent constants
const AMOTION_EVENT_ACTION_DOWN: u8 = 0;
const AMOTION_EVENT_ACTION_UP: u8 = 1;
const AMOTION_EVENT_ACTION_MOVE: u8 = 2;
const AMOTION_EVENT_BUTTON_PRIMARY: u32 = 1 << 0;

const AKEY_EVENT_ACTION_DOWN: u8 = 0;
const AKEY_EVENT_ACTION_UP: u8 = 1;

const SC_POINTER_ID_GENERIC_FINGER: u64 = (-2i64) as u64;

const AMETA_SHIFT_ON: u32 = 0x01;
const AMETA_ALT_ON: u32 = 0x02;
const AMETA_CTRL_ON: u32 = 0x1000;

/// 手机投屏参数（重启会话时生效）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhoneConfig {
    /// 长边最大像素，0 表示原画不缩放。
    pub max_size: u32,
    pub target_fps: u32,
    pub bitrate_bps: u32,
}

impl Default for PhoneConfig {
    fn default() -> Self {
        Self {
            max_size: 1080,
            target_fps: 60,
            bitrate_bps: 0,
        }
    }
}

impl PhoneConfig {
    fn effective_bitrate(&self) -> u32 {
        if self.bitrate_bps > 0 {
            return self.bitrate_bps;
        }
        if self.target_fps >= 120 {
            16_000_000
        } else {
            10_000_000
        }
    }
}

/// 单次 scrcpy 会话的退出原因。
pub enum SessionEnd {
    /// 用户主动关闭窗口。
    Stopped,
    /// 用户切换了画质/帧率，需要用新参数重建会话。
    Restart,
    /// 连接中断（可自动重连）。
    Lost(String),
}

/// 手机会话 GUI 与后台会话共享的状态。
#[derive(Clone)]
pub struct PhoneShared {
    /// 连接状态文案（连接中/已连接/已断开）。
    pub status: Arc<Mutex<String>>,
    /// 视频编码格式。
    pub codec: Arc<Mutex<String>>,
    /// 手机当前编码分辨率。
    pub width: Arc<AtomicU32>,
    pub height: Arc<AtomicU32>,
    /// 手机物理屏幕是否处于息屏控制状态。
    pub screen_off: Arc<AtomicBool>,
    /// 是否正在录制。
    pub recording: Arc<AtomicBool>,
    pub clipboard_enabled: Arc<AtomicBool>,
    /// 当前生效的投屏参数。
    pub config: Arc<Mutex<PhoneConfig>>,
    /// 手机设备显示名。
    pub device_name: Arc<Mutex<String>>,
    /// 顶部提示条（2.5 秒后自动消失）。
    pub notice: Arc<Mutex<(String, Instant)>>,
    /// 电脑端音频播放静音开关（None 表示当前会话无音频播放器）。
    pub audio_mute: Option<Arc<AtomicBool>>,
    /// 「手机静音、仅电脑输出声音」模式开关。
    pub phone_muted: Arc<AtomicBool>,
    /// 是否为 WebRTC App 免 ADB 会话（决定侧栏展示「锁屏」还是 Scrcpy「息屏」，以及是否隐藏 Scrcpy 录制/画质项）。
    pub is_webrtc: bool,
}

impl PhoneShared {
    pub fn new(serial: &str) -> Self {
        Self {
            status: Arc::new(Mutex::new("正在连接手机…".to_string())),
            codec: Arc::new(Mutex::new(String::new())),
            width: Arc::new(AtomicU32::new(0)),
            height: Arc::new(AtomicU32::new(0)),
            screen_off: Arc::new(AtomicBool::new(false)),
            recording: Arc::new(AtomicBool::new(false)),
            clipboard_enabled: Arc::new(AtomicBool::new(true)),
            config: Arc::new(Mutex::new(PhoneConfig::default())),
            device_name: Arc::new(Mutex::new(serial.to_string())),
            notice: Arc::new(Mutex::new((
                String::new(),
                Instant::now() - Duration::from_secs(10),
            ))),
            audio_mute: None,
            phone_muted: Arc::new(AtomicBool::new(false)),
            is_webrtc: false,
        }
    }

    pub fn push_notice(&self, message: impl Into<String>) {
        *self.notice.lock().unwrap() = (message.into(), Instant::now());
    }

    pub fn set_status(&self, message: impl Into<String>) {
        *self.status.lock().unwrap() = message.into();
    }
}

/// GUI 发给手机会话循环的控制命令。
#[derive(Debug, Clone)]
pub enum PhoneCommand {
    /// 安卓快捷操作：back/home/recents/notifications/rotate/vol_up/vol_down/power/toggle_screen_power/paste_clipboard。
    Action(&'static str),
    /// 切换录制。
    ToggleRecord,
    /// 用新的画质/帧率重建会话。
    Restart { max_size: u32, target_fps: u32 },
    /// 关闭会话。
    Stop,
}

pub fn phone_command_channel() -> (
    UnboundedSender<PhoneCommand>,
    UnboundedReceiver<PhoneCommand>,
) {
    tokio::sync::mpsc::unbounded_channel()
}

/// 定位内置 `adb.exe` 路径（安装目录 `android\adb.exe` -> 同目录 -> 仓库 `tools\platform-tools\adb.exe` -> PATH）。
pub fn resolve_adb_path() -> PathBuf {
    pc_core::lan_adb::resolve_adb_path()
}

/// 定位内置 `scrcpy-server` 路径。
pub fn resolve_scrcpy_server_path() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("android").join("scrcpy-server"));
            candidates.push(dir.join("scrcpy-server"));
            let mut cur = Some(dir);
            for _ in 0..6 {
                if let Some(d) = cur {
                    candidates.push(d.join("tools").join("scrcpy").join("scrcpy-server"));
                    cur = d.parent();
                } else {
                    break;
                }
            }
        }
    }
    candidates.push(PathBuf::from(r"G:\远程连接\tools\scrcpy\scrcpy-server"));
    candidates.into_iter().find(|p| p.is_file())
}

fn run_adb_output(adb: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new(adb)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .with_context(|| format!("执行 adb 失败: {}", adb.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() {
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("{detail}");
    }
    Ok(stdout)
}

/// 已连接 / 可连接的安卓设备。
#[derive(Clone, Debug)]
pub struct AdbDevice {
    pub serial: String,
    /// device / offline / unauthorized / unknown
    pub state: String,
    pub model: String,
}

impl AdbDevice {
    pub fn label(&self) -> String {
        let name = if self.model.is_empty() {
            self.serial.clone()
        } else {
            format!("{} · {}", self.model, self.serial)
        };
        match self.state.as_str() {
            "device" => name,
            "offline" => format!("{name}（离线）"),
            "unauthorized" => format!("{name}（未授权，请在手机上允许调试）"),
            other => format!("{name}（{other}）"),
        }
    }
}

/// 列出当前 adb 已识别的设备（含 USB 与已连接的无线调试设备）。
pub fn list_devices() -> Result<Vec<AdbDevice>> {
    let adb = resolve_adb_path();
    let output = run_adb_output(&adb, &["devices", "-l"])?;
    let mut devices = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of devices") {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(serial) = parts.next() else { continue };
        let state = parts.next().unwrap_or("unknown").to_string();
        let mut model = String::new();
        for attr in parts {
            if let Some(v) = attr.strip_prefix("model:") {
                model = v.replace('_', " ");
            }
        }
        devices.push(AdbDevice {
            serial: serial.to_string(),
            state,
            model,
        });
    }
    Ok(devices)
}

/// 列出 mDNS 广播出来的无线调试地址（`adb mdns services`）。
/// 返回 (ip:port, 服务类型) 列表，服务类型为 connect / pairing。
pub fn mdns_services() -> Vec<(String, String)> {
    let adb = resolve_adb_path();
    let Ok(output) = run_adb_output(&adb, &["mdns", "services"]) else {
        return Vec::new();
    };
    let mut services = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("List of discovered") {
            continue;
        }
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 3 {
            continue;
        }
        let svc = cols[1];
        let addr = cols[2];
        if svc.contains("connect") {
            services.push((addr.to_string(), "connect".to_string()));
        } else if svc.contains("pairing") {
            services.push((addr.to_string(), "pairing".to_string()));
        }
    }
    services
}

/// 无线连接一台已配对的设备。
pub fn adb_connect(addr: &str) -> Result<String> {
    pc_core::lan_adb::adb_connect(addr)
}

/// 用配对码完成无线调试配对（Android 11+）。
pub fn adb_pair(addr: &str, code: &str) -> Result<String> {
    let adb = resolve_adb_path();
    let out = run_adb_output(&adb, &["pair", addr, code])?;
    let lower = out.to_ascii_lowercase();
    if lower.contains("failed") || lower.contains("cannot") || lower.contains("error") {
        bail!("{out}");
    }
    Ok(out)
}

/// 无线调试设备地址持久化文件（安装目录 `phone_wireless.txt`，每行 `ip:port`）。
fn wireless_store_path() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("phone_wireless.txt")))
}

/// 读取历史无线连接的手机地址。
pub fn load_saved_wireless() -> Vec<String> {
    let Some(path) = wireless_store_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let addr = line.trim();
        if addr.is_empty() || !addr.contains(':') || out.iter().any(|a| a == addr) {
            continue;
        }
        out.push(addr.to_string());
    }
    out
}

/// 记住一台无线连接的手机，便于下次刷新时自动重连（DHCP 换 IP 时仍会走局域网扫描兜底）。
pub fn remember_wireless(addr: &str) {
    if !addr.contains(':') {
        return;
    }
    let Some(path) = wireless_store_path() else { return };
    let mut addrs = load_saved_wireless();
    if !addrs.iter().any(|a| a == addr) {
        addrs.push(addr.to_string());
    }
    // 最多保留 16 条，避免文件无限增长
    if addrs.len() > 16 {
        let drop = addrs.len() - 16;
        addrs.drain(0..drop);
    }
    let _ = std::fs::write(path, addrs.join("\n"));
}

/// 扫描本机所有网段内开放 ADB 端口（默认 5555）的手机，返回 `ip:port` 列表。
///
/// 用于「拔线后无线连接掉了，但手机仍在局域网」的场景：不必重新开启无线调试，
/// 只要手机之前执行过 `adb tcpip 5555`，这里就能扫到并自动连上。
pub fn scan_lan_adb(port: u16) -> Vec<String> {
    pc_core::lan_adb::scan_adb_hosts(port, Duration::from_millis(450))
}

/// 读取设备型号，作为窗口标题。
pub fn device_model(serial: &str) -> String {
    let model = pc_core::lan_adb::device_model(serial);
    if model.is_empty() {
        serial.to_string()
    } else {
        model
    }
}

fn pick_free_port() -> Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).context("分配本地转发端口失败")?;
    Ok(listener.local_addr()?.port())
}

struct ChildGuard {
    child: Option<Child>,
    adb: PathBuf,
    serial: String,
    forward_port: Option<u16>,
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(port) = self.forward_port.take() {
            let port_spec = format!("tcp:{port}");
            let _ = run_adb_output(
                &self.adb,
                &["-s", &self.serial, "forward", "--remove", &port_spec],
            );
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// 录制器：把 scrcpy 原始 H.264 Annex-B 码流落盘，可用 PotPlayer / VLC / ffmpeg 播放。
pub struct Recorder {
    pub path: String,
    pub file: std::fs::File,
}

impl Recorder {
    fn new() -> Result<Self> {
        let dir = std::env::var("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("Videos")
            .join("BlinkDesk");
        std::fs::create_dir_all(&dir).context("创建录像目录失败")?;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("phone_{stamp}.h264"));
        let file = std::fs::File::create(&path).context("创建录像文件失败")?;
        Ok(Self {
            path: path.display().to_string(),
            file,
        })
    }
}

/// 自动重连包装：会话中断后按 3 秒间隔重试，直到用户关闭窗口或连续失败过多。
#[allow(clippy::too_many_arguments)]
pub async fn run_phone_control(
    serial: String,
    store: Arc<crate::video::FrameStore>,
    au_tx: UnboundedSender<Vec<u8>>,
    audio_tx: Option<UnboundedSender<crate::rtc::MediaPacket>>,
    mut input_rx: UnboundedReceiver<InputEvent>,
    mut cmd_rx: UnboundedReceiver<PhoneCommand>,
    clipboard: Arc<Clipboard>,
    mut clipboard_rx: UnboundedReceiver<(String, String)>,
    shared: PhoneShared,
    stop_flag: Arc<AtomicBool>,
    recorder: Arc<Mutex<Option<Recorder>>>,
) {
    let mut failures = 0u32;
    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        let cfg = *shared.config.lock().unwrap();
        let result = run_scrcpy_session(
            &serial,
            cfg,
            &store,
            &au_tx,
            audio_tx.as_ref(),
            &mut input_rx,
            &mut cmd_rx,
            &clipboard,
            &mut clipboard_rx,
            &shared,
            &stop_flag,
            &recorder,
        )
        .await;

        let end = match result {
            Ok(end) => end,
            Err(err) => SessionEnd::Lost(format!("{err:#}")),
        };
        match end {
            SessionEnd::Stopped => break,
            SessionEnd::Restart => {
                failures = 0;
                shared.set_status("正在应用新画质…");
                continue;
            }
            SessionEnd::Lost(reason) => {
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                failures += 1;
                shared.set_status("连接中断，正在自动重连…");
                shared.push_notice(format!("连接中断：{reason}"));
                tracing::warn!(%serial, %reason, failures, "scrcpy 会话中断，准备重连");
                // 无线调试设备先重新 adb connect 一次，避免手机休眠后端口失效。
                if serial.contains(':') {
                    let _ = adb_connect(&serial);
                }
                if failures >= 30 {
                    shared.set_status("多次重连失败，请关闭窗口后重新连接");
                    break;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
    }
    stop_flag.store(true, Ordering::Relaxed);
}

/// 建立一次 scrcpy v5.0.1 会话并把 H.264 Annex-B 视频流送入 `au_tx`，同时桥接鼠标/键盘/手机快捷键/剪贴板。
#[allow(clippy::too_many_arguments)]
async fn run_scrcpy_session(
    serial: &str,
    cfg: PhoneConfig,
    _store: &Arc<crate::video::FrameStore>,
    au_tx: &UnboundedSender<Vec<u8>>,
    audio_tx: Option<&UnboundedSender<crate::rtc::MediaPacket>>,
    input_rx: &mut UnboundedReceiver<InputEvent>,
    cmd_rx: &mut UnboundedReceiver<PhoneCommand>,
    clipboard: &Arc<Clipboard>,
    clipboard_rx: &mut UnboundedReceiver<(String, String)>,
    shared: &PhoneShared,
    stop_flag: &Arc<AtomicBool>,
    recorder: &Arc<Mutex<Option<Recorder>>>,
) -> Result<SessionEnd> {
    let adb = resolve_adb_path();
    let server_jar = resolve_scrcpy_server_path().ok_or_else(|| {
        anyhow!("未找到内置 scrcpy-server 组件，请重新运行安装包或检查 android\\scrcpy-server")
    })?;

    shared.set_status("正在连接手机 ADB…");
    *shared.codec.lock().unwrap() = "video/H264 (Scrcpy)".to_string();

    // 1. 推送 scrcpy-server 到手机临时目录
    let server_str = server_jar.to_string_lossy().to_string();
    run_adb_output(
        &adb,
        &["-s", serial, "push", &server_str, DEVICE_SERVER_PATH],
    )
    .map_err(|e| {
        let msg = e.to_string();
        if msg.contains("unauthorized") {
            anyhow!("手机未授权 USB/无线调试，请在手机屏幕上勾选「一律允许」并点击确定")
        } else if msg.contains("not found") || msg.contains("offline") || msg.contains("no devices") {
            anyhow!("未检测到该手机设备（{serial}），请检查数据线或无线调试连接")
        } else {
            anyhow!("推送投屏服务到手机失败：{msg}")
        }
    })?;

    // 2. 建立 adb forward 隧道
    let local_port = pick_free_port()?;
    let scid_raw = (Uuid::new_v4().as_u128() as u32) & 0x7FFF_FFFF;
    let scid_hex = format!("{scid_raw:08x}");
    let port_spec = format!("tcp:{local_port}");
    let sock_spec = format!("localabstract:scrcpy_{scid_hex}");
    run_adb_output(&adb, &["-s", serial, "forward", &port_spec, &sock_spec])
        .context("建立 ADB 端口转发失败")?;

    let target_fps = cfg.target_fps.clamp(30, 240);
    let max_size = cfg.max_size;
    let bitrate = cfg.effective_bitrate();
    *shared.config.lock().unwrap() = cfg;

    // 3. 在手机端拉起 scrcpy-server v5.0.1
    let max_size_arg = format!("max_size={max_size}");
    let fps_arg = format!("max_fps={target_fps}");
    let bitrate_arg = format!("video_bit_rate={bitrate}");
    let scid_arg = format!("scid={scid_hex}");
    let child = Command::new(&adb)
        .args([
            "-s",
            serial,
            "shell",
            &format!("CLASSPATH={DEVICE_SERVER_PATH}"),
            "app_process",
            "/",
            "com.genymobile.scrcpy.Server",
            SCRCPY_SERVER_VERSION,
            &scid_arg,
            "log_level=info",
            "tunnel_forward=true",
            "video_codec=h264",
            if audio_tx.is_some() { "audio=true" } else { "audio=false" },
            "audio_codec=opus",
            "control=true",
            "clipboard_autosync=false",
            &max_size_arg,
            &fps_arg,
            &bitrate_arg,
            "send_device_meta=true",
            "send_frame_meta=true",
            "send_dummy_byte=true",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("启动手机端 scrcpy-server 失败")?;

    let mut guard = ChildGuard {
        child: Some(child),
        adb: adb.clone(),
        serial: serial.to_string(),
        forward_port: Some(local_port),
    };

    // 4. 连接 video socket（tunnel_forward 模式需循环探测直到读到 1 字节 dummy byte）
    let mut video_stream = None;
    for attempt in 0..60 {
        if stop_flag.load(Ordering::Relaxed) {
            return Ok(SessionEnd::Stopped);
        }
        if let Some(c) = guard.child.as_mut() {
            if let Ok(Some(status)) = c.try_wait() {
                let mut err_buf = String::new();
                if let Some(mut se) = c.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut se, &mut err_buf);
                }
                bail!("手机端投屏服务意外退出 ({status}): {}", err_buf.trim());
            }
        }
        match TcpStream::connect(("127.0.0.1", local_port)).await {
            Ok(mut s) => {
                let mut dummy = [0u8; 1];
                match tokio::time::timeout(Duration::from_millis(500), s.read_exact(&mut dummy))
                    .await
                {
                    Ok(Ok(_)) => {
                        tracing::info!(attempt, local_port, "scrcpy video socket 已就绪");
                        video_stream = Some(s);
                        break;
                    }
                    _ => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    let mut video_stream = video_stream.ok_or_else(|| {
        anyhow!("等待手机端 scrcpy-server 响应超时，请确认手机已解锁并允许调试")
    })?;

    // 5. 按 scrcpy v5.0.1 固定顺序连接 audio socket（若启用）与 control socket
    let audio_stream = if audio_tx.is_some() {
        Some(
            TcpStream::connect(("127.0.0.1", local_port))
                .await
                .context("连接 scrcpy 音频通道失败")?,
        )
    } else {
        None
    };
    let control_stream = TcpStream::connect(("127.0.0.1", local_port))
        .await
        .context("连接 scrcpy 控制通道失败")?;
    let _ = control_stream.set_nodelay(true);

    // 连接建立后即可移除本地 adb forward（参考官方 server.c）
    if let Some(port) = guard.forward_port.take() {
        let spec = format!("tcp:{port}");
        let _ = run_adb_output(&adb, &["-s", serial, "forward", "--remove", &spec]);
    }

    // 6. 读取 64 字节设备名 + 4 字节 codec_id
    let mut dev_name_buf = [0u8; 64];
    video_stream
        .read_exact(&mut dev_name_buf)
        .await
        .context("读取手机设备名失败")?;
    let dev_name_len = dev_name_buf
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(dev_name_buf.len());
    let device_name = String::from_utf8_lossy(&dev_name_buf[..dev_name_len])
        .trim()
        .to_string();
    if !device_name.is_empty() {
        *shared.device_name.lock().unwrap() = device_name.clone();
    }

    let mut codec_buf = [0u8; 4];
    video_stream
        .read_exact(&mut codec_buf)
        .await
        .context("读取视频编码头失败")?;
    let codec_id = u32::from_be_bytes(codec_buf);
    if codec_id != SC_CODEC_ID_H264 {
        bail!("暂不支持的视频编码 ID: 0x{codec_id:08x}");
    }

    let mode_tag = if serial.contains(':') {
        "无线 ADB 极速"
    } else {
        "USB 有线极速"
    };
    shared.set_status(format!("已连接 · {mode_tag}"));
    if serial.contains(':') {
        remember_wireless(serial);
    }
    shared.push_notice(format!("已连接手机「{}」（{mode_tag}）", device_name));
    tracing::info!(%serial, %device_name, "scrcpy v5.0.1 会话已连接");

    let video_w = Arc::new(AtomicU32::new(shared.width.load(Ordering::Relaxed).max(1080)));
    let video_h = Arc::new(AtomicU32::new(shared.height.load(Ordering::Relaxed).max(2400)));

    let (mut ctrl_read, mut ctrl_write) = control_stream.into_split();

    // 7.0 后台解复用 scrcpy v5.0.1 Opus 音频流（Android 11+ 系统声音直传到电脑扬声器）
    let audio_task = if let (Some(mut a_stream), Some(a_tx)) = (audio_stream, audio_tx.cloned()) {
        let stop_audio = stop_flag.clone();
        Some(tokio::spawn(async move {
            let mut codec_buf = [0u8; 4];
            if a_stream.read_exact(&mut codec_buf).await.is_err() {
                return;
            }
            let acodec = u32::from_be_bytes(codec_buf);
            if acodec == 0 || acodec == 1 {
                tracing::info!(acodec, "手机端不支持或未开启 scrcpy 音频流（需 Android 11+）");
                return;
            }
            if acodec != SC_CODEC_ID_OPUS {
                tracing::warn!(acodec = format_args!("0x{acodec:08x}"), "未知 scrcpy 音频编码");
                return;
            }
            tracing::info!("scrcpy Opus 音频通道已连接");
            let mut header = [0u8; 12];
            while !stop_audio.load(Ordering::Relaxed) {
                if a_stream.read_exact(&mut header).await.is_err() {
                    break;
                }
                let pts_flags = u64::from_be_bytes([
                    header[0], header[1], header[2], header[3], header[4], header[5], header[6],
                    header[7],
                ]);
                let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
                if len == 0 || len > 256 * 1024 {
                    break;
                }
                let mut payload = vec![0u8; len];
                if a_stream.read_exact(&mut payload).await.is_err() {
                    break;
                }
                if (pts_flags & SC_PACKET_FLAG_CONFIG) != 0 {
                    continue;
                }
                if a_tx
                    .send(crate::rtc::MediaPacket {
                        is_video: false,
                        payload: bytes::Bytes::from(payload),
                        marker: true,
                        timestamp: 0,
                        seq: 0,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }))
    } else {
        None
    };

    // 7A. 后台读取手机发来的设备消息（剪贴板同步）
    let shared_clip = shared.clone();
    let stop_clip = stop_flag.clone();
    let clip_enabled = clipboard.clone();
    let clip_task = tokio::spawn(async move {
        let mut typ = [0u8; 1];
        while !stop_clip.load(Ordering::Relaxed) {
            if ctrl_read.read_exact(&mut typ).await.is_err() {
                break;
            }
            match typ[0] {
                0 => {
                    // DEVICE_MSG_TYPE_CLIPBOARD: u32 len + utf8
                    let mut len_buf = [0u8; 4];
                    if ctrl_read.read_exact(&mut len_buf).await.is_err() {
                        break;
                    }
                    let len = u32::from_be_bytes(len_buf) as usize;
                    if len > 512 * 1024 {
                        break;
                    }
                    let mut text_buf = vec![0u8; len];
                    if ctrl_read.read_exact(&mut text_buf).await.is_err() {
                        break;
                    }
                    if shared_clip.clipboard_enabled.load(Ordering::Relaxed) {
                        if let Ok(text) = String::from_utf8(text_buf) {
                            if !text.is_empty() {
                                clip_enabled.set_remote(&text);
                            }
                        }
                    }
                }
                1 => {
                    // DEVICE_MSG_TYPE_ACK_CLIPBOARD: u64 seq
                    let mut seq_buf = [0u8; 8];
                    if ctrl_read.read_exact(&mut seq_buf).await.is_err() {
                        break;
                    }
                }
                2 => {
                    // DEVICE_MSG_TYPE_UHID_OUTPUT: u16 id + u16 size + bytes
                    let mut hdr = [0u8; 4];
                    if ctrl_read.read_exact(&mut hdr).await.is_err() {
                        break;
                    }
                    let sz = u16::from_be_bytes([hdr[2], hdr[3]]) as usize;
                    let mut skip = vec![0u8; sz];
                    if ctrl_read.read_exact(&mut skip).await.is_err() {
                        break;
                    }
                }
                _ => break,
            }
        }
    });

    // 7B. 后台解复用 scrcpy v5.0.1 视频包并直送 H.264 Annex-B 解码器
    let vw_demux = video_w.clone();
    let vh_demux = video_h.clone();
    let stop_video = stop_flag.clone();
    let shared_video = shared.clone();
    let recorder_sink = recorder.clone();
    let au_tx_video = au_tx.clone();
    let video_task = tokio::spawn(async move {
        let mut header = [0u8; 12];
        let mut cached_config: Vec<u8> = Vec::new();
        let mut need_config_prefix = true;

        while !stop_video.load(Ordering::Relaxed) {
            if video_stream.read_exact(&mut header).await.is_err() {
                break;
            }
            if (header[0] & 0x80) != 0 {
                // scrcpy v5.0.1 Session Packet: 更新屏幕宽高（含竖屏/横屏旋转）
                let w = u32::from_be_bytes([header[4], header[5], header[6], header[7]]);
                let h = u32::from_be_bytes([header[8], header[9], header[10], header[11]]);
                if w > 0 && h > 0 {
                    vw_demux.store(w, Ordering::Relaxed);
                    vh_demux.store(h, Ordering::Relaxed);
                    shared_video.width.store(w, Ordering::Relaxed);
                    shared_video.height.store(h, Ordering::Relaxed);
                    tracing::info!(w, h, "scrcpy 手机画面尺寸更新");
                }
                continue;
            }

            let pts_flags = u64::from_be_bytes([
                header[0], header[1], header[2], header[3], header[4], header[5], header[6],
                header[7],
            ]);
            let len = u32::from_be_bytes([header[8], header[9], header[10], header[11]]) as usize;
            if len == 0 || len > 16 * 1024 * 1024 {
                break;
            }
            let mut payload = vec![0u8; len];
            if video_stream.read_exact(&mut payload).await.is_err() {
                break;
            }

            if (pts_flags & SC_PACKET_FLAG_CONFIG) != 0 {
                cached_config = payload.clone();
                need_config_prefix = true;
                // 录制时写入 SPS/PPS，保证裸流可独立播放
                if let Ok(mut guard) = recorder_sink.lock() {
                    if let Some(rec) = guard.as_mut() {
                        let _ = rec.file.write_all(&payload);
                    }
                }
                continue;
            }

            let is_key = (pts_flags & SC_PACKET_FLAG_KEY_FRAME) != 0;
            let frame = if !cached_config.is_empty() && (is_key || need_config_prefix) {
                need_config_prefix = false;
                let mut combined = Vec::with_capacity(cached_config.len() + payload.len());
                combined.extend_from_slice(&cached_config);
                combined.extend_from_slice(&payload);
                combined
            } else {
                payload
            };

            if let Ok(mut guard) = recorder_sink.lock() {
                if let Some(rec) = guard.as_mut() {
                    let _ = rec.file.write_all(&frame);
                }
            }

            if au_tx_video.send(frame).is_err() {
                break;
            }
        }
        shared_video.set_status("手机连接已断开");
    });

    // 7C. 控制指令发送循环（鼠标->触控/返回/主页/滚轮、键盘->Android KeyEvent、底栏按钮、息屏、剪贴板）
    let mut left_down = false;
    let mut shift_held = false;
    let mut ctrl_held = false;
    let mut alt_held = false;
    let mut clip_seq = 1u64;
    let mut screen_off_sent = false;
    let mut saved_phone_vol: Option<u32> = None;
    let mut restart = false;
    let mut stopped = false;
    let mut tick = tokio::time::interval(Duration::from_millis(200));

    loop {
        if stop_flag.load(Ordering::Relaxed) || video_task.is_finished() {
            break;
        }
        tokio::select! {
            _ = tick.tick() => {}
            ev = input_rx.recv() => {
                let Some(ev) = ev else { break };
                match ev {
                    InputEvent::Pointer(frame) => {
                        let w = video_w.load(Ordering::Relaxed).max(1) as u16;
                        let h = video_h.load(Ordering::Relaxed).max(1) as u16;
                        let x = (frame.norm_x.clamp(0.0, 1.0) * (w as f32)).round() as i32;
                        let y = (frame.norm_y.clamp(0.0, 1.0) * (h as f32)).round() as i32;
                        let x = x.clamp(0, w.saturating_sub(1) as i32);
                        let y = y.clamp(0, h.saturating_sub(1) as i32);

                        match frame.action {
                            PointerAction::Down => match frame.button {
                                MouseButton::Left => {
                                    left_down = true;
                                    let pkt = encode_touch(
                                        AMOTION_EVENT_ACTION_DOWN,
                                        SC_POINTER_ID_GENERIC_FINGER,
                                        x, y, w, h,
                                        1.0,
                                        AMOTION_EVENT_BUTTON_PRIMARY,
                                        AMOTION_EVENT_BUTTON_PRIMARY,
                                    );
                                    if ctrl_write.write_all(&pkt).await.is_err() { break; }
                                }
                                MouseButton::Right => {
                                    let _ = ctrl_write.write_all(&[SC_MSG_BACK_OR_SCREEN_ON, AKEY_EVENT_ACTION_DOWN]).await;
                                }
                                MouseButton::Middle => {
                                    let pkt = encode_keycode(AKEY_EVENT_ACTION_DOWN, 3, 0, 0);
                                    let _ = ctrl_write.write_all(&pkt).await;
                                }
                                _ => {}
                            },
                            PointerAction::Move => {
                                if left_down {
                                    let pkt = encode_touch(
                                        AMOTION_EVENT_ACTION_MOVE,
                                        SC_POINTER_ID_GENERIC_FINGER,
                                        x, y, w, h,
                                        1.0,
                                        0,
                                        AMOTION_EVENT_BUTTON_PRIMARY,
                                    );
                                    if ctrl_write.write_all(&pkt).await.is_err() { break; }
                                }
                            }
                            PointerAction::Up => match frame.button {
                                MouseButton::Left => {
                                    if left_down {
                                        left_down = false;
                                        let pkt = encode_touch(
                                            AMOTION_EVENT_ACTION_UP,
                                            SC_POINTER_ID_GENERIC_FINGER,
                                            x, y, w, h,
                                            0.0,
                                            AMOTION_EVENT_BUTTON_PRIMARY,
                                            0,
                                        );
                                        if ctrl_write.write_all(&pkt).await.is_err() { break; }
                                    }
                                }
                                MouseButton::Right => {
                                    let _ = ctrl_write.write_all(&[SC_MSG_BACK_OR_SCREEN_ON, AKEY_EVENT_ACTION_UP]).await;
                                }
                                MouseButton::Middle => {
                                    let pkt = encode_keycode(AKEY_EVENT_ACTION_UP, 3, 0, 0);
                                    let _ = ctrl_write.write_all(&pkt).await;
                                }
                                _ => {}
                            },
                            PointerAction::Wheel => {
                                let vscroll = (frame.wheel_delta as f32 / 120.0) * 1.6;
                                let pkt = encode_scroll(x, y, w, h, 0.0, vscroll, 0);
                                if ctrl_write.write_all(&pkt).await.is_err() { break; }
                            }
                            PointerAction::HWheel => {
                                let hscroll = (frame.wheel_delta as f32 / 120.0) * 1.6;
                                let pkt = encode_scroll(x, y, w, h, hscroll, 0.0, 0);
                                if ctrl_write.write_all(&pkt).await.is_err() { break; }
                            }
                            _ => {}
                        }
                    }
                    InputEvent::Key(frame) => {
                        match frame.vk_code {
                            0x10 | 0xA0 | 0xA1 => shift_held = frame.is_down,
                            0x11 | 0xA2 | 0xA3 => ctrl_held = frame.is_down,
                            0x12 | 0xA4 | 0xA5 => alt_held = frame.is_down,
                            _ => {}
                        }
                        // Ctrl+V：直接把 Windows 剪贴板（含中文）粘贴到手机当前输入框
                        if frame.is_down && ctrl_held && !alt_held && frame.vk_code == b'V' as u16 {
                            if let Some(text) = read_clipboard_text_sync() {
                                if !text.is_empty() {
                                    let pkt = encode_set_clipboard(clip_seq, true, &text);
                                    clip_seq += 1;
                                    let _ = ctrl_write.write_all(&pkt).await;
                                    continue;
                                }
                            }
                        }
                        // Ctrl+C：从手机复制并同步回 Windows 剪贴板
                        if frame.is_down && ctrl_held && !alt_held && frame.vk_code == b'C' as u16 {
                            let _ = ctrl_write.write_all(&[SC_MSG_GET_CLIPBOARD, 1]).await;
                            continue;
                        }
                        if let Some(akey) = vk_to_android_keycode(frame.vk_code) {
                            let action = if frame.is_down { AKEY_EVENT_ACTION_DOWN } else { AKEY_EVENT_ACTION_UP };
                            let mut meta = 0u32;
                            if shift_held { meta |= AMETA_SHIFT_ON; }
                            if ctrl_held { meta |= AMETA_CTRL_ON; }
                            if alt_held { meta |= AMETA_ALT_ON; }
                            let pkt = encode_keycode(action, akey, 0, meta);
                            if ctrl_write.write_all(&pkt).await.is_err() { break; }
                        }
                    }
                    InputEvent::Gamepad(_) => {}
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { break };
                match cmd {
                    PhoneCommand::Stop => {
                        stopped = true;
                        break;
                    }
                    PhoneCommand::Restart { max_size, target_fps } => {
                        let mut c = shared.config.lock().unwrap();
                        c.max_size = max_size;
                        c.target_fps = target_fps.max(30).min(240);
                        drop(c);
                        restart = true;
                        break;
                    }
                    PhoneCommand::ToggleRecord => {
                        toggle_recording(shared, recorder);
                    }
                    PhoneCommand::Action(act) => {
                        match act {
                            "back" => {
                                let _ = ctrl_write.write_all(&[SC_MSG_BACK_OR_SCREEN_ON, AKEY_EVENT_ACTION_DOWN]).await;
                                let _ = ctrl_write.write_all(&[SC_MSG_BACK_OR_SCREEN_ON, AKEY_EVENT_ACTION_UP]).await;
                            }
                            "home" => {
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_DOWN, 3, 0, 0)).await;
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_UP, 3, 0, 0)).await;
                            }
                            "recents" => {
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_DOWN, 187, 0, 0)).await;
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_UP, 187, 0, 0)).await;
                            }
                            "notifications" => {
                                let _ = ctrl_write.write_all(&[SC_MSG_EXPAND_NOTIFICATION_PANEL]).await;
                            }
                            "rotate" => {
                                let _ = ctrl_write.write_all(&[SC_MSG_ROTATE_DEVICE]).await;
                            }
                            "toggle_screen_power" => {
                                let next_off = !shared.screen_off.load(Ordering::Relaxed);
                                shared.screen_off.store(next_off, Ordering::Relaxed);
                                screen_off_sent = next_off;
                                let _ = ctrl_write.write_all(&[SC_MSG_SET_DISPLAY_POWER, if next_off { 0 } else { 1 }]).await;
                                shared.push_notice(if next_off {
                                    "已开启手机息屏控制（手机物理屏幕关闭，电脑继续操控）"
                                } else {
                                    "已点亮手机屏幕"
                                });
                            }
                            "vol_up" => {
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_DOWN, 24, 0, 0)).await;
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_UP, 24, 0, 0)).await;
                            }
                            "vol_down" => {
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_DOWN, 25, 0, 0)).await;
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_UP, 25, 0, 0)).await;
                            }
                            "toggle_phone_mute" => {
                                let next = !shared.phone_muted.load(Ordering::Relaxed);
                                shared.phone_muted.store(next, Ordering::Relaxed);
                                if next {
                                    // 开启「手机静音、仅电脑出声」时同步确保电脑端解除静音
                                    if let Some(m) = shared.audio_mute.as_ref() {
                                        m.store(false, Ordering::Relaxed);
                                    }
                                    if saved_phone_vol.is_none() {
                                        saved_phone_vol = query_adb_media_volume(&adb, serial);
                                    }
                                    let _ = run_adb_output(&adb, &["-s", serial, "shell", "media", "volume", "--stream", "3", "--set", "0"]);
                                    shared.push_notice("手机已静音 · 声音仅从电脑输出");
                                } else {
                                    let restore = saved_phone_vol.take().unwrap_or(7).max(1).to_string();
                                    let _ = run_adb_output(&adb, &["-s", serial, "shell", "media", "volume", "--stream", "3", "--set", &restore]);
                                    shared.push_notice("已恢复手机本地声音输出");
                                }
                            }
                            "power" => {
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_DOWN, 26, 0, 0)).await;
                                let _ = ctrl_write.write_all(&encode_keycode(AKEY_EVENT_ACTION_UP, 26, 0, 0)).await;
                            }
                            "paste_clipboard" => {
                                if let Some(text) = read_clipboard_text_sync() {
                                    if !text.is_empty() {
                                        let pkt = encode_set_clipboard(clip_seq, true, &text);
                                        clip_seq += 1;
                                        let _ = ctrl_write.write_all(&pkt).await;
                                        shared.push_notice("已将电脑剪贴板粘贴到手机");
                                    } else {
                                        shared.push_notice("电脑剪贴板为空");
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            clip = clipboard_rx.recv() => {
                if let Some((text, _hash)) = clip {
                    if shared.clipboard_enabled.load(Ordering::Relaxed) && !text.is_empty() {
                        let pkt = encode_set_clipboard(clip_seq, false, &text);
                        clip_seq += 1;
                        let _ = ctrl_write.write_all(&pkt).await;
                    }
                }
            }
        }
    }

    // 退出前自动恢复手机屏幕点亮与媒体音量，避免用户断开后手机黑屏或一直静音
    if screen_off_sent {
        let _ = ctrl_write.write_all(&[SC_MSG_SET_DISPLAY_POWER, 1]).await;
        shared.screen_off.store(false, Ordering::Relaxed);
    }
    if shared.phone_muted.swap(false, Ordering::Relaxed) {
        let restore = saved_phone_vol.take().unwrap_or(7).max(1).to_string();
        let _ = run_adb_output(
            &adb,
            &["-s", serial, "shell", "media", "volume", "--stream", "3", "--set", &restore],
        );
    }
    video_task.abort();
    clip_task.abort();
    if let Some(t) = audio_task {
        t.abort();
    }
    stop_recording(shared, recorder);
    drop(guard);

    if stopped {
        Ok(SessionEnd::Stopped)
    } else if restart {
        Ok(SessionEnd::Restart)
    } else {
        Ok(SessionEnd::Lost("手机端视频流已断开".to_string()))
    }
}

fn query_adb_media_volume(adb: &Path, serial: &str) -> Option<u32> {
    let out = run_adb_output(
        adb,
        &["-s", serial, "shell", "media", "volume", "--stream", "3", "--get"],
    )
    .ok()?;
    for line in out.lines() {
        if let Some(pos) = line.find("volume is ") {
            let num: String = line[pos + "volume is ".len()..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(v) = num.parse::<u32>() {
                if v > 0 {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn toggle_recording(shared: &PhoneShared, recorder: &Arc<Mutex<Option<Recorder>>>) {
    let mut guard = recorder.lock().unwrap();
    if let Some(rec) = guard.take() {
        shared.recording.store(false, Ordering::Relaxed);
        shared.push_notice(format!("录像已保存：{}", rec.path));
        drop(rec);
    } else {
        match Recorder::new() {
            Ok(rec) => {
                shared.recording.store(true, Ordering::Relaxed);
                shared.push_notice(format!("开始录制：{}", rec.path));
                *guard = Some(rec);
            }
            Err(err) => {
                shared.recording.store(false, Ordering::Relaxed);
                shared.push_notice(format!("录制失败：{err:#}"));
            }
        }
    }
}

fn stop_recording(shared: &PhoneShared, recorder: &Arc<Mutex<Option<Recorder>>>) {
    let mut guard = recorder.lock().unwrap();
    if let Some(rec) = guard.take() {
        shared.recording.store(false, Ordering::Relaxed);
        shared.push_notice(format!("录像已保存：{}", rec.path));
    }
}

fn read_clipboard_text_sync() -> Option<String> {
    use windows::Win32::Foundation::{HGLOBAL, HWND};
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        OpenClipboard(HWND::default()).ok()?;
        let handle = GetClipboardData(CF_UNICODETEXT).ok();
        let result = handle.and_then(|h| {
            if h.is_invalid() {
                return None;
            }
            let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 128_000 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            let _ = GlobalUnlock(HGLOBAL(h.0));
            Some(text)
        });
        let _ = CloseClipboard();
        result
    }
}

/// 序列化 scrcpy v5.0.1 `INJECT_TOUCH_EVENT`（严格 32 字节）。
#[allow(clippy::too_many_arguments)]
fn encode_touch(
    action: u8,
    pointer_id: u64,
    x: i32,
    y: i32,
    w: u16,
    h: u16,
    pressure: f32,
    action_button: u32,
    buttons: u32,
) -> [u8; 32] {
    let mut buf = [0u8; 32];
    buf[0] = SC_MSG_INJECT_TOUCH_EVENT;
    buf[1] = action;
    buf[2..10].copy_from_slice(&pointer_id.to_be_bytes());
    buf[10..14].copy_from_slice(&x.to_be_bytes());
    buf[14..18].copy_from_slice(&y.to_be_bytes());
    buf[18..20].copy_from_slice(&w.to_be_bytes());
    buf[20..22].copy_from_slice(&h.to_be_bytes());
    let p_fp = ((pressure.clamp(0.0, 1.0) * 65535.0).round() as u32).min(0xFFFF) as u16;
    buf[22..24].copy_from_slice(&p_fp.to_be_bytes());
    buf[24..28].copy_from_slice(&action_button.to_be_bytes());
    buf[28..32].copy_from_slice(&buttons.to_be_bytes());
    buf
}

/// 序列化 scrcpy v5.0.1 `INJECT_SCROLL_EVENT`（严格 21 字节）。
fn encode_scroll(
    x: i32,
    y: i32,
    w: u16,
    h: u16,
    hscroll: f32,
    vscroll: f32,
    buttons: u32,
) -> [u8; 21] {
    let mut buf = [0u8; 21];
    buf[0] = SC_MSG_INJECT_SCROLL_EVENT;
    buf[1..5].copy_from_slice(&x.to_be_bytes());
    buf[5..9].copy_from_slice(&y.to_be_bytes());
    buf[9..11].copy_from_slice(&w.to_be_bytes());
    buf[11..13].copy_from_slice(&h.to_be_bytes());
    let hs = ((hscroll / 16.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    let vs = ((vscroll / 16.0).clamp(-1.0, 1.0) * 32767.0).round() as i16;
    buf[13..15].copy_from_slice(&hs.to_be_bytes());
    buf[15..17].copy_from_slice(&vs.to_be_bytes());
    buf[17..21].copy_from_slice(&buttons.to_be_bytes());
    buf
}

/// 序列化 scrcpy v5.0.1 `INJECT_KEYCODE`（严格 14 字节）。
fn encode_keycode(action: u8, keycode: u32, repeat: u32, metastate: u32) -> [u8; 14] {
    let mut buf = [0u8; 14];
    buf[0] = SC_MSG_INJECT_KEYCODE;
    buf[1] = action;
    buf[2..6].copy_from_slice(&keycode.to_be_bytes());
    buf[6..10].copy_from_slice(&repeat.to_be_bytes());
    buf[10..14].copy_from_slice(&metastate.to_be_bytes());
    buf
}

/// 序列化 scrcpy v5.0.1 `SET_CLIPBOARD`。
fn encode_set_clipboard(seq: u64, paste: bool, text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let max_len = bytes.len().min(65536);
    // 保证 UTF-8 截断不拆半个多字节字符
    let mut cut = max_len;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let slice = &bytes[..cut];
    let mut buf = Vec::with_capacity(14 + slice.len());
    buf.push(SC_MSG_SET_CLIPBOARD);
    buf.extend_from_slice(&seq.to_be_bytes());
    buf.push(if paste { 1 } else { 0 });
    buf.extend_from_slice(&(slice.len() as u32).to_be_bytes());
    buf.extend_from_slice(slice);
    buf
}

fn vk_to_android_keycode(vk: u16) -> Option<u32> {
    match vk {
        0x08 => Some(67),  // BACKSPACE -> DEL
        0x09 => Some(61),  // TAB
        0x0D => Some(66),  // RETURN -> ENTER
        0x1B => Some(4),   // ESC -> BACK
        0x20 => Some(62),  // SPACE
        0x21 => Some(92),  // PAGE_UP
        0x22 => Some(93),  // PAGE_DOWN
        0x23 => Some(123), // END -> MOVE_END
        0x24 => Some(122), // HOME -> MOVE_HOME
        0x25 => Some(21),  // LEFT -> DPAD_LEFT
        0x26 => Some(19),  // UP -> DPAD_UP
        0x27 => Some(22),  // RIGHT -> DPAD_RIGHT
        0x28 => Some(20),  // DOWN -> DPAD_DOWN
        0x2E => Some(112), // DELETE -> FORWARD_DEL
        0x30..=0x39 => Some(7 + (vk - 0x30) as u32),  // 0..9
        0x41..=0x5A => Some(29 + (vk - 0x41) as u32), // A..Z
        0xBA => Some(74),  // ;
        0xBB => Some(70),  // =
        0xBC => Some(55),  // ,
        0xBD => Some(69),  // -
        0xBE => Some(56),  // .
        0xBF => Some(76),  // /
        0xC0 => Some(68),  // `
        0xDB => Some(71),  // [
        0xDC => Some(73),  // \
        0xDD => Some(72),  // ]
        0xDE => Some(75),  // '
        _ => None,
    }
}
