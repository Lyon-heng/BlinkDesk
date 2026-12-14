// SPDX-License-Identifier: GPL-3.0-or-later
//! NectarLink core 的电脑端接入：与手机建立配对、请求投屏并转发鼠标/键盘。
//!
//! 与 scrcpy（无线 ADB）和 WebRTC 两条旧链路并行存在：本模块只负责
//! 「同一 core + 同一协议」的新会话，视频仍复用现有的 H.264 软解与
//! 手机控制窗口（[`gui_phone`](crate::gui_phone)）。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use nectarlink_core::{
    DeviceId, DeviceInfo, DeviceKind, LinkState, MirrorConfig, MirrorInput, MirrorSink, MirrorStart, Node,
    NodeConfig, NodeEvent, PairingEvent, Platform, TouchAction,
};
use pc_core::protocol::{MouseButton, PointerAction};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use crate::clipboard::Clipboard;
use crate::gui::InputEvent;
use crate::scrcpy::{self, PhoneCommand, PhoneShared};

/// 屏幕投屏在协议里的会话编号。
const SCREEN_SESSION: u32 = 0;

/// 配对/投屏使用的数据目录：身份、信任列表与缓存都放这里，重启后复用。
fn data_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("BlinkDesk")
        .join("nectar");
    let _ = std::fs::create_dir_all(&base);
    base
}

fn device_info() -> DeviceInfo {
    let host = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());
    let machine_id = std::env::var("COMPUTERNAME").unwrap_or_default()
        + "|"
        + &std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default();
    DeviceInfo {
        name: host,
        kind: DeviceKind::Desktop,
        os: "windows".to_string(),
        os_ver: "Windows".to_string(),
        model: None,
        accent: None,
        screen: None,
        install_id: nectarlink_core::install_id_from(&machine_id),
    }
}

/// 手机投屏的接收端：把 core 送来的 H.264 Annex-B 包直接喂给现有软解。
struct NectarSink {
    tx: UnboundedSender<Vec<u8>>,
    shared: PhoneShared,
    packets: std::sync::atomic::AtomicU64,
}

impl MirrorSink for NectarSink {
    fn config(&self, config: MirrorConfig) {
        tracing::info!(
            codec = %config.codec,
            width = config.width,
            height = config.height,
            "NectarLink 投屏格式"
        );
        self.shared.width.store(config.width, Ordering::Relaxed);
        self.shared.height.store(config.height, Ordering::Relaxed);
        *self.shared.codec.lock().unwrap() = format!("{}/{}", config.codec, "NectarLink");
        self.shared.set_status(format!("已连接 · {}×{}", config.width, config.height));
    }

    fn packet(&self, _keyframe: bool, _time_us: u64, data: Vec<u8>) {
        let n = self.packets.fetch_add(1, Ordering::Relaxed) + 1;
        if n <= 3 || n % 60 == 0 {
            tracing::info!(packets = n, bytes = data.len(), "投屏包");
        }
        let _ = self.tx.send(data);
    }

    fn ended(&self) {
        self.shared.set_status("投屏已结束");
        self.shared.push_notice("手机结束了投屏");
        tracing::info!("NectarLink 投屏结束");
    }
}

/// core 要求平台提供的回调；电脑端只用到投屏接收。
struct NectarPlatform {
    sink: Mutex<Option<Arc<NectarSink>>>,
}

impl Platform for NectarPlatform {
    fn mirror_sink(&self, _peer: &DeviceId, _session: u32) -> Option<Arc<dyn MirrorSink>> {
        let sink = self.sink.lock().ok()?.clone()?;
        Some(sink)
    }
}

/// 一个 NectarLink 节点（电脑端）。
pub struct NectarEngine {
    node: Arc<Node>,
    platform: Arc<NectarPlatform>,
}

impl NectarEngine {
    pub async fn start() -> Result<Self> {
        let mut config = NodeConfig::new(data_dir(), device_info(), env!("CARGO_PKG_VERSION"));
        config.lan_discovery = true;
        config.away_mode = false;
        config.usb_only = false;
        config.port = 0;
        // 电脑端要声明能显示手机屏幕，否则 core 会以「对方不支持」拒绝投屏请求。
        config.capabilities = vec![nectarlink_core::MIRROR_VIEW.to_string()];
        let platform = Arc::new(NectarPlatform {
            sink: Mutex::new(None),
        });
        let node = Node::start(config, platform.clone())
            .await
            .context("启动 NectarLink core 失败")?;
        tracing::info!(device = %node.device_id(), "NectarLink 节点已启动");
        Ok(Self {
            node: Arc::new(node),
            platform,
        })
    }

    /// 用手机界面上显示的配对链接完成配对（自动确认电脑侧的 6 位码）。
    pub async fn pair(&self, link: &str) -> Result<()> {
        let mut events = self.node.events();
        let node = self.node.clone();
        let confirmer = tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(NodeEvent::Pairing(PairingEvent::SasCode { peer, code })) => {
                        tracing::info!(%peer, %code, "配对码（与手机核对）");
                        // 手机侧仍需用户点「一致」；电脑侧由本程序自动确认。
                        let _ = node.pairing_confirm(true);
                    }
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(_) => break,
                }
            }
        });
        let result = self.node.pairing_join(link).await;
        confirmer.abort();
        result.map_err(|e| anyhow!("配对失败：{e}"))?;
        tracing::info!("配对完成");
        Ok(())
    }

    /// 已配对的手机（取最近配对的一台）。
    pub fn first_phone(&self) -> Result<(DeviceId, String)> {
        let mut devices = self.node.paired_devices().context("读取已配对设备失败")?;
        if devices.is_empty() {
            bail!("没有已配对的手机：请先在手机上生成配对码，再用 --nectar <链接> 配对");
        }
        let idx = devices
            .iter()
            .position(|d| matches!(d.info.kind, DeviceKind::Phone | DeviceKind::Tablet))
            .unwrap_or(0);
        let device = devices.swap_remove(idx);
        Ok((device.id, device.info.name))
    }

    /// 等设备真正连上（刚配对完时链路还在建立）。
    async fn wait_online(&self, peer: DeviceId, timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(devices) = self.node.paired_devices() {
                if let Some(device) = devices.iter().find(|d| d.id == peer) {
                    if matches!(device.link, LinkState::Online { .. }) {
                        return Ok(());
                    }
                }
            }
            if Instant::now() >= deadline {
                bail!("等待手机连接超时");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    /// 请求手机开始投屏，视频包经 `tx` 交给现有解码器。
    pub async fn start_mirror(
        &self,
        peer: DeviceId,
        cfg: &scrcpy::PhoneConfig,
        tx: UnboundedSender<Vec<u8>>,
        shared: PhoneShared,
    ) -> Result<()> {
        self.wait_online(peer, Duration::from_secs(20)).await?;
        *self.platform.sink.lock().unwrap() = Some(Arc::new(NectarSink {
            tx,
            shared,
            packets: std::sync::atomic::AtomicU64::new(0),
        }));
        // 设备级开关默认开；显式打开一次，兼容旧版本手机的默认值。
        let _ = self.node.set_device_toggle(peer, "mirroring", true);
        self.node
            .mirror_start(
                peer,
                MirrorStart {
                    max_size: if cfg.max_size == 0 { 1920 } else { cfg.max_size },
                    fps: cfg.target_fps.max(1),
                    bitrate: if cfg.bitrate_bps > 0 {
                        cfg.bitrate_bps
                    } else {
                        10_000_000
                    },
                    audio: false,
                    session: SCREEN_SESSION,
                    app: None,
                    stay_awake: true,
                    screen_off: false,
                    watch: None,
                    sound_only: false,
                    display: None,
                    app_user: None,
                    window: None,
                    no_prompt: true,
                    notification_key: None,
                },
            )
            .await
            .map_err(|e| anyhow!("请求投屏失败：{e}"))?;
        tracing::info!("已请求手机投屏");
        Ok(())
    }

    pub async fn send_input(&self, peer: DeviceId, input: MirrorInput) {
        if let Err(e) = self.node.mirror_input(peer, SCREEN_SESSION, input).await {
            tracing::debug!(error = %e, "投屏输入发送失败");
        }
    }

    pub async fn stop_mirror(&self, peer: DeviceId) {
        self.node.mirror_stop(peer, SCREEN_SESSION).await;
    }
}

/// 鼠标/键盘事件到 NectarLink 输入的映射状态。
#[derive(Default)]
struct InputState {
    left_down: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
}

impl InputState {
    fn map(&mut self, ev: InputEvent, clipboard: &Clipboard) -> Option<MirrorInput> {
        match ev {
            InputEvent::Pointer(frame) => {
                let x = frame.norm_x.clamp(0.0, 1.0);
                let y = frame.norm_y.clamp(0.0, 1.0);
                match frame.action {
                    PointerAction::Down => match frame.button {
                        MouseButton::Left => {
                            self.left_down = true;
                            Some(MirrorInput::Touch {
                                action: TouchAction::Down,
                                x,
                                y,
                                pointer: 0,
                            })
                        }
                        MouseButton::Right => Some(MirrorInput::Key {
                            key: "back".to_string(),
                        }),
                        MouseButton::Middle => Some(MirrorInput::Key {
                            key: "home".to_string(),
                        }),
                        _ => None,
                    },
                    PointerAction::Move => self.left_down.then_some(MirrorInput::Touch {
                        action: TouchAction::Move,
                        x,
                        y,
                        pointer: 0,
                    }),
                    PointerAction::Up => match frame.button {
                        MouseButton::Left => {
                            if !self.left_down {
                                return None;
                            }
                            self.left_down = false;
                            Some(MirrorInput::Touch {
                                action: TouchAction::Up,
                                x,
                                y,
                                pointer: 0,
                            })
                        }
                        _ => None,
                    },
                    PointerAction::Wheel => Some(MirrorInput::Scroll {
                        x,
                        y,
                        dx: 0.0,
                        dy: (frame.wheel_delta as f32 / 120.0) * 1.6,
                    }),
                    PointerAction::HWheel => Some(MirrorInput::Scroll {
                        x,
                        y,
                        dx: (frame.wheel_delta as f32 / 120.0) * 1.6,
                        dy: 0.0,
                    }),
                    _ => None,
                }
            }
            InputEvent::Key(frame) => {
                match frame.vk_code {
                    0x10 | 0xA0 | 0xA1 => self.shift = frame.is_down,
                    0x11 | 0xA2 | 0xA3 => self.ctrl = frame.is_down,
                    0x12 | 0xA4 | 0xA5 => self.alt = frame.is_down,
                    _ => {}
                }
                if !frame.is_down {
                    return None;
                }
                // Ctrl 组合键：协议提供 copy/cut/select_all，粘贴则把本机文本发过去。
                if self.ctrl && !self.alt {
                    match frame.vk_code {
                        0x43 => {
                            return Some(MirrorInput::Key {
                                key: "copy".to_string(),
                            })
                        }
                        0x58 => {
                            return Some(MirrorInput::Key {
                                key: "cut".to_string(),
                            })
                        }
                        0x41 => {
                            return Some(MirrorInput::Key {
                                key: "select_all".to_string(),
                            })
                        }
                        0x56 => {
                            let text = clipboard.read_local().unwrap_or_default();
                            if !text.is_empty() {
                                return Some(MirrorInput::Text { text });
                            }
                            return None;
                        }
                        _ => return None,
                    }
                }
                if self.alt {
                    return None;
                }
                if let Some(key) = special_key(frame.vk_code) {
                    return Some(MirrorInput::Key {
                        key: key.to_string(),
                    });
                }
                vk_text(frame.vk_code, self.shift).map(|c| MirrorInput::Text {
                    text: c.to_string(),
                })
            }
            InputEvent::Gamepad(_) => None,
        }
    }
}

fn special_key(vk: u16) -> Option<&'static str> {
    match vk {
        0x08 => Some("backspace"),
        0x09 => Some("tab"),
        0x0D => Some("enter"),
        0x2E => Some("delete"),
        0x25 => Some("left"),
        0x26 => Some("up"),
        0x27 => Some("right"),
        0x28 => Some("down"),
        0x1B => Some("back"),
        0x24 => Some("home"),
        0x2C => Some("notifications"),
        _ => None,
    }
}

/// 可打印键 → 字符（覆盖字母、数字与常用符号）。
fn vk_text(vk: u16, shift: bool) -> Option<char> {
    let ch = match vk {
        0x20 => ' ',
        0x30..=0x39 => (b'0' + (vk - 0x30) as u8) as char,
        0x41..=0x5A => {
            let c = (b'a' + (vk - 0x41) as u8) as char;
            if shift {
                c.to_ascii_uppercase()
            } else {
                c
            }
        }
        0xBA => {
            if shift {
                ':'
            } else {
                ';'
            }
        }
        0xBB => {
            if shift {
                '+'
            } else {
                '='
            }
        }
        0xBC => {
            if shift {
                '<'
            } else {
                ','
            }
        }
        0xBD => {
            if shift {
                '_'
            } else {
                '-'
            }
        }
        0xBE => {
            if shift {
                '>'
            } else {
                '.'
            }
        }
        0xBF => {
            if shift {
                '?'
            } else {
                '/'
            }
        }
        0xC0 => {
            if shift {
                '~'
            } else {
                '`'
            }
        }
        0xDB => {
            if shift {
                '{'
            } else {
                '['
            }
        }
        0xDC => {
            if shift {
                '|'
            } else {
                '\\'
            }
        }
        0xDD => {
            if shift {
                '}'
            } else {
                ']'
            }
        }
        0xDE => {
            if shift {
                '"'
            } else {
                '\''
            }
        }
        _ => return None,
    };
    Some(ch)
}

/// 无窗口的联调探针：请求投屏、解码 N 秒并输出帧统计，然后退出。
pub fn run_probe(seconds: u64) {
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("NectarLink 探针 panic: {info}");
    }));
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!("创建探针运行时失败: {err}");
            return;
        }
    };
    let store = Arc::new(crate::video::FrameStore::new());
    let (au_tx, au_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    {
        let _enter = runtime.enter();
        crate::video::spawn_au_decoder(au_rx, store.clone());
    }
    let shared = PhoneShared::new("probe");
    let cfg = scrcpy::PhoneConfig {
        max_size: 1024,
        target_fps: 60,
        bitrate_bps: 0,
    };
    let started = runtime.block_on(async {
        let engine = Arc::new(NectarEngine::start().await?);
        let (peer, name) = engine.first_phone()?;
        tracing::info!(peer = %peer, %name, "探针：已选中手机");
        engine.start_mirror(peer, &cfg, au_tx, shared.clone()).await?;
        Ok::<_, anyhow::Error>((engine, peer))
    });
    let (engine, peer) = match started {
        Ok(v) => v,
        Err(err) => {
            tracing::error!("NectarLink 探针启动失败: {err:#}");
            return;
        }
    };
    {
        // 输入注入自检：有画面后发一次 Home 键与中心点触摸，手机日志应能看到。
        let engine = engine.clone();
        let store = store.clone();
        runtime.spawn(async move {
            for _ in 0..200 {
                if store.decoded_frames.load(Ordering::Relaxed) > 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            tracing::info!("探针：发送按键 home");
            engine
                .send_input(
                    peer,
                    MirrorInput::Key {
                        key: "home".to_string(),
                    },
                )
                .await;
            tokio::time::sleep(Duration::from_millis(1200)).await;
            tracing::info!("探针：发送中心点触摸");
            engine
                .send_input(
                    peer,
                    MirrorInput::Touch {
                        action: TouchAction::Down,
                        x: 0.5,
                        y: 0.5,
                        pointer: 0,
                    },
                )
                .await;
            tokio::time::sleep(Duration::from_millis(120)).await;
            engine
                .send_input(
                    peer,
                    MirrorInput::Touch {
                        action: TouchAction::Up,
                        x: 0.5,
                        y: 0.5,
                        pointer: 0,
                    },
                )
                .await;
        });
    }
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_secs(2));
        let frames = store.decoded_frames.load(Ordering::Relaxed);
        let frame = store.latest();
        tracing::info!(
            frames,
            width = frame.src_width,
            height = frame.src_height,
            seq = frame.seq,
            "探针：累计解码帧"
        );
    }
    runtime.block_on(async { engine.stop_mirror(peer).await });
    runtime.shutdown_background();
    tracing::info!("探针结束");
}

/// 在当前线程创建手机控制窗口并进入消息循环（阻塞到窗口关闭）。
pub fn run_nectar_window(link: Option<String>, cfg: scrcpy::PhoneConfig, device_name: String) {
    // release 构建是没有控制台的 windows 子系统：panic 信息只能靠这里落盘。
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("NectarLink 线程 panic: {info}");
    }));
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!("创建 NectarLink 运行时失败: {err}");
            return;
        }
    };

    let store = Arc::new(crate::video::FrameStore::new());
    let (input_tx, input_rx) = crate::gui::input_sender();
    let (cmd_tx, cmd_rx) = scrcpy::phone_command_channel();
    let (au_tx, au_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    {
        // 解码泵内部用 tokio::spawn，需要当前线程处于 runtime 上下文。
        let _enter = runtime.enter();
        crate::video::spawn_au_decoder(au_rx, store.clone());
    }
    let (clipboard, _clipboard_rx) = crate::clipboard::spawn();
    let clipboard = Arc::new(clipboard);

    let shared = PhoneShared::new("nectar");
    *shared.config.lock().unwrap() = cfg;
    *shared.device_name.lock().unwrap() = device_name.clone();
    shared.set_status("正在启动 NectarLink 引擎…");
    let stop = Arc::new(AtomicBool::new(false));

    let session = runtime.block_on(async {
        let engine = Arc::new(NectarEngine::start().await?);
        if let Some(link) = link.as_deref().map(str::trim).filter(|l| !l.is_empty()) {
            shared.set_status("正在配对…");
            tracing::info!("正在与手机配对");
            engine.pair(link).await?;
            tracing::info!("配对完成，准备投屏");
        }
        let (peer, name) = engine.first_phone()?;
        *shared.device_name.lock().unwrap() = name.clone();
        shared.set_status("正在连接手机…");
        engine
            .start_mirror(peer, &cfg, au_tx, shared.clone())
            .await?;
        Ok::<_, anyhow::Error>((engine, peer, name))
    });

    let (engine, peer, phone_name) = match session {
        Ok(v) => v,
        Err(err) => {
            tracing::error!("NectarLink 会话启动失败: {err:#}");
            shared.set_status(format!("启动失败：{err:#}"));
            shared.push_notice(format!("{err:#}"));
            // 仍打开窗口，让用户看到失败原因。
            let title = format!("BlinkDesk · NectarLink · {device_name}");
            let _ = crate::gui_phone::run(store, title, input_tx, cmd_tx, shared, stop);
            return;
        }
    };

    runtime.spawn(pump_input(
        engine.clone(),
        peer,
        input_rx,
        clipboard.clone(),
        stop.clone(),
    ));
    runtime.spawn(pump_command(
        engine.clone(),
        peer,
        cmd_rx,
        shared.clone(),
        stop.clone(),
    ));

    *shared.device_name.lock().unwrap() = phone_name.clone();
    let title = format!("BlinkDesk 手机 · {phone_name}");
    if let Err(err) = crate::gui_phone::run(store, title, input_tx, cmd_tx, shared, stop.clone()) {
        tracing::error!("NectarLink 窗口异常: {err:#}");
    }
    stop.store(true, Ordering::Relaxed);
    runtime.block_on(async { engine.stop_mirror(peer).await });
    runtime.shutdown_background();
}

/// 把窗口里的鼠标/键盘事件转成 core 输入。
async fn pump_input(
    engine: Arc<NectarEngine>,
    peer: DeviceId,
    mut input_rx: UnboundedReceiver<InputEvent>,
    clipboard: Arc<Clipboard>,
    stop: Arc<AtomicBool>,
) {
    let mut state = InputState::default();
    while !stop.load(Ordering::Relaxed) {
        let Some(ev) = input_rx.recv().await else {
            break;
        };
        if let Some(input) = state.map(ev, &clipboard) {
            engine.send_input(peer, input).await;
        }
    }
}

/// 窗口工具栏的快捷操作。
async fn pump_command(
    engine: Arc<NectarEngine>,
    peer: DeviceId,
    mut cmd_rx: UnboundedReceiver<PhoneCommand>,
    shared: PhoneShared,
    stop: Arc<AtomicBool>,
) {
    while let Some(cmd) = cmd_rx.recv().await {
        match cmd {
            PhoneCommand::Stop => {
                stop.store(true, Ordering::Relaxed);
                break;
            }
            PhoneCommand::Action(action) => {
                let key = match action {
                    "back" => "back",
                    "home" => "home",
                    "recents" => "recents",
                    "notifications" => "notifications",
                    other => {
                        shared.push_notice(format!("NectarLink 暂不支持：{other}"));
                        tracing::info!(action = other, "NectarLink 暂不支持该快捷操作");
                        continue;
                    }
                };
                engine
                    .send_input(
                        peer,
                        MirrorInput::Key {
                            key: key.to_string(),
                        },
                    )
                    .await;
            }
            PhoneCommand::Restart { .. } => {
                shared.push_notice("NectarLink 引擎暂不支持切换画质");
            }
            PhoneCommand::ToggleRecord => {
                shared.push_notice("NectarLink 引擎暂不支持录制");
            }
        }
    }
}
