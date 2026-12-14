#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod clipboard;
mod connect;
mod gamepad;
mod gui;
mod gui_phone;
mod mf_dec;
mod nectar;
mod phone;
mod rtc;
mod scrcpy;
mod signaling;
mod udp_video;
mod video;

use anyhow::{bail, Context, Result};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;
use windows::core::w;
use windows::Win32::Foundation::HWND;

#[link(name = "shell32")]
extern "system" {
    fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
}

fn init_file_logging() -> tracing_appender::non_blocking::WorkerGuard {
    let log_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|dir| dir.join("logs")))
        .unwrap_or_else(|| std::path::PathBuf::from("logs"));
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::daily(&log_dir, "pc-client.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                // webrtc_ice 打开 debug：ICE 配对/失败原因默认不落盘，连接卡住时无从定位。
                .unwrap_or_else(|_| {
                    "info,webrtc=warn,webrtc_ice=debug,webrtc_mdns=warn,webrtc_dtls=warn".into()
                }),
        )
        .with_ansi(false)
        .with_writer(non_blocking)
        .init();
    // release 是无控制台的 windows 子系统：panic 也要落盘，否则进程"凭空消失"。
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("pc-client panic: {info}");
    }));
    // rustls 0.23：依赖图里同时有 ring 与 aws-lc-rs 时不会自动选默认 CryptoProvider，
    // WebRTC 的 DTLS 握手会直接 panic。这里显式装一个（与 NectarLink core 用的一致）。
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    guard
}

#[tokio::main]
async fn main() -> Result<()> {
    // 与 pc-agent 共享同一个 AppUserModelID，使主窗口与多个远程控制窗口在 Windows 任务栏自动叠合分组。
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("AgileCapsule.P2PRemotePC").as_ptr());
        // 声明 Per-Monitor DPI 感知：避免高分屏（125%/150% 缩放）下 Windows DWM 对整个窗口
        // 做位图二次放大导致桌面文字发糊。
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        );
    }
    // GUI 程序没有控制台，日志必须落盘，便于排查黑屏/断流等问题。
    let _log_guard = init_file_logging();

    let raw: Vec<String> = std::env::args().skip(1).collect();
    // 调试入口：pc-client.exe --phone <serial> [--size 1080] [--fps 60]
    if raw.first().map(String::as_str) == Some("--phone") {
        let serial = raw.get(1).cloned().unwrap_or_default();
        if serial.is_empty() {
            show_error_box("用法：pc-client.exe --phone <设备序列号> [--size 1080] [--fps 60]");
            return Ok(());
        }
        let flag = |name: &str| {
            raw.iter()
                .position(|a| a == name)
                .and_then(|i| raw.get(i + 1))
                .and_then(|v| v.parse::<u32>().ok())
        };
        let cfg = scrcpy::PhoneConfig {
            max_size: flag("--size").unwrap_or(1080),
            target_fps: flag("--fps").unwrap_or(60),
            bitrate_bps: 0,
        };
        let name = scrcpy::device_model(&serial);
        run_phone_window(serial, cfg, name);
        return Ok(());
    }
    // 联调探针：pc-client.exe --nectar-probe [秒数]（无窗口，只输出解码统计）
    if raw.first().map(String::as_str) == Some("--nectar-probe") {
        let seconds = raw.get(1).and_then(|v| v.parse::<u64>().ok()).unwrap_or(30);
        std::thread::spawn(move || nectar::run_probe(seconds)).join().ok();
        return Ok(());
    }
    // NectarLink 引擎：pc-client.exe --nectar <配对链接> [--size 1024] [--fps 60] [--bitrate 10000000]
    // 不带链接时沿用已配对的手机（身份与信任列表存于 %LOCALAPPDATA%\BlinkDesk\nectar）。
    if raw.first().map(String::as_str) == Some("--nectar") {
        let link = raw
            .get(1)
            .filter(|a| !a.is_empty() && !a.starts_with("--"))
            .cloned();
        let flag = |name: &str| {
            raw.iter()
                .position(|a| a == name)
                .and_then(|i| raw.get(i + 1))
                .and_then(|v| v.parse::<u32>().ok())
        };
        let cfg = scrcpy::PhoneConfig {
            max_size: flag("--size").unwrap_or(1024),
            target_fps: flag("--fps").unwrap_or(60),
            bitrate_bps: flag("--bitrate").unwrap_or(0),
        };
        // 窗口消息循环会阻塞线程，且它自建 tokio runtime，故放到独立线程。
        std::thread::spawn(move || nectar::run_nectar_window(link, cfg, "手机".to_string()))
            .join()
            .ok();
        return Ok(());
    }
    let mut args = raw.into_iter();    let ws_arg = args.next();
    let target_arg = args.next();
    let password_arg = args.next();
    if let (Some(ws), Some(target), Some(password)) = (ws_arg, target_arg, password_arg) {
        if let Err(err) = session_main(ws, target, password, None).await {
            show_error_box(&format!("{err:#}"));
        }
        return Ok(());
    }
    connect::run(start_session)?;
    Ok(())
}

/// 给发往远端的 SDP Offer 补充标准 Google WebRTC 码率提示，避免 Android libwebrtc 从 300kbps
/// 慢起步并在滑动时因带宽估计偏低触发 FrameDropper 降帧。
fn boost_h264_offer_bitrate(sdp: &str) -> String {
    let mut out = String::with_capacity(sdp.len() + 256);
    for line in sdp.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        if line.starts_with("a=fmtp:") && line.contains("profile-level-id=") {
            out.push_str(line);
            if !line.contains("x-google-start-bitrate=") {
                out.push_str(";x-google-start-bitrate=6000;x-google-min-bitrate=2000;x-google-max-bitrate=15000");
            }
            out.push_str("\r\n");
        } else {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out
}

/// 只挑出 SDP 里每个媒体段的方向行，黑屏时用来判断到底是被控端不推流还是我们收不到。
fn sdp_media_summary(sdp: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in sdp.lines() {
        let l = line.trim();
        if l.starts_with("m=")
            || l == "a=recvonly"
            || l == "a=sendonly"
            || l == "a=sendrecv"
            || l == "a=inactive"
            || l.starts_with("a=mid:")
            || l.starts_with("a=rtpmap:")
            || l.starts_with("a=fmtp:")
        {
            out.push(l.to_string());
        }
    }
    out.join("\n")
}

pub(crate) fn show_error_box(message: &str) {    use windows::core::PCWSTR;    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let text: Vec<u16> = format!("{message}\0").encode_utf16().collect();
    let title: Vec<u16> = "BlinkDesk\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(text.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn start_session(ws: String, target: String, password: String, notify: HWND) {
    let notify_raw = notify.0 as isize;
    std::thread::spawn(move || {
        let notify = HWND(notify_raw as *mut _);
        let runtime = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime,
            Err(err) => {
                connect::notify_failed(notify, format!("创建异步运行时失败: {err}"));
                return;
            }
        };
        match runtime.block_on(session_main(ws, target, password, Some(notify))) {
            Ok(()) => connect::notify_ended(notify),
            Err(err) => connect::notify_failed(notify, format!("{err:#}")),
        }
    });
}

/// 启动一台手机的 scrcpy 投屏控制会话：独立线程 + 独立窗口，可多台并行。
pub(crate) fn start_phone_session(
    serial: String,
    cfg: scrcpy::PhoneConfig,
    device_name: String,
    busy: Option<Arc<AtomicBool>>,
) {
    std::thread::spawn(move || {
        run_phone_window(serial, cfg, device_name);
        if let Some(flag) = busy {
            flag.store(false, Ordering::SeqCst);
        }
    });
}

/// 在当前线程创建手机控制窗口并进入消息循环（阻塞到窗口关闭）。
pub(crate) fn run_phone_window(serial: String, cfg: scrcpy::PhoneConfig, device_name: String) {
    // 无线调试设备先确保 adb 已连接（失败也继续，交给会话内重连逻辑重试）。
    if serial.contains(':') {
        let _ = scrcpy::adb_connect(&serial);
        scrcpy::remember_wireless(&serial);
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            tracing::error!("创建手机投屏运行时失败: {err}");
            return;
        }
    };

    let store = Arc::new(video::FrameStore::new());
    let (input_tx, input_rx) = gui::input_sender();
    let (cmd_tx, cmd_rx) = scrcpy::phone_command_channel();
    let (clipboard, clipboard_rx) = clipboard::spawn();
    let clipboard = Arc::new(clipboard);
    let (au_tx, au_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    video::spawn_au_decoder(au_rx, store.clone());

    let (audio_tx, audio_rx) = tokio::sync::mpsc::unbounded_channel();
    let audio = {
        let _enter = runtime.enter();
        match audio::spawn(audio_rx) {
            Ok(player) => Some(player),
            Err(err) => {
                tracing::warn!("手机音频播放不可用: {err:#}");
                None
            }
        }
    };
    let mut shared = scrcpy::PhoneShared::new(&serial);
    *shared.config.lock().unwrap() = cfg;
    *shared.device_name.lock().unwrap() = device_name.clone();
    shared.audio_mute = audio.as_ref().map(|p| p.mute_flag());
    if std::env::var("BLINKDESK_AUDIO_ENABLED").ok().as_deref() == Some("0") {
        if let Some(m) = shared.audio_mute.as_ref() {
            m.store(true, Ordering::Relaxed);
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let recorder = Arc::new(Mutex::new(None));

    {
        let _enter = runtime.enter();
        runtime.spawn(scrcpy::run_phone_control(
            serial.clone(),
            store.clone(),
            au_tx,
            audio.as_ref().map(|_| audio_tx),
            input_rx,
            cmd_rx,
            clipboard,
            clipboard_rx,
            shared.clone(),
            stop.clone(),
            recorder,
        ));
    }

    let title = format!("BlinkDesk 手机 · {device_name}");
    if let Err(err) = gui_phone::run(store, title, input_tx, cmd_tx, shared, stop.clone()) {
        tracing::error!("手机控制窗口异常: {err:#}");
    }
    stop.store(true, Ordering::Relaxed);
    drop(audio);
    runtime.shutdown_background();
}

async fn session_main(
    ws_url: String,
    target: String,
    password: String,
    notify: Option<HWND>,
) -> Result<()> {
    let client_id = format!("pc_client_{}", &Uuid::new_v4().simple().to_string()[..8]);
    let client_name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows PC".to_string());

    tracing::info!(%ws_url, %target, "正在连接信令服务器");
    let mut handshake = signaling::SignalingHandshake::connect(&ws_url).await?;
    if target == "*" {
        let devices = handshake.query("").await?;
        println!("在线设备 {} 台", devices.len());
        for d in devices {
            println!(
                "{}  code={}  name={}  auth={}  fp={}",
                d.device_id, d.pair_code, d.device_name, d.auth_mode, d.identity_fingerprint
            );
        }
        return Ok(());
    }
    let auth = handshake
        .authenticate(&target, &password, &client_id, &client_name)
        .await?;
    println!(
        "已连接被控端「{}」\nSAS 核验码: {}\n指纹: {}",
        auth.device_name, auth.sas_code, auth.identity_fingerprint
    );

    let mut rtc = rtc::create(&auth.ice_servers, true).await?;
    let channel = handshake.into_channel();
    let offer_sdp_for_peer = boost_h264_offer_bitrate(&rtc.offer_sdp);
    tracing::info!("local offer media sections:\n{}", sdp_media_summary(&offer_sdp_for_peer));
    channel.send(
        "offer",
        json!({
            "session_token": channel.session_token,
            "sdp": offer_sdp_for_peer,
        }),
    )?;

    let media_rx = rtc.take_media().context("媒体接收通道未初始化")?;
    let store = Arc::new(video::FrameStore::new());
    // B1：UDP 通道解出来的完整访问单元从这里插队进解码队列。
    let (au_tx, au_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
    let (audio_tx, audio_rx) = tokio::sync::mpsc::unbounded_channel();
    let (pli_tx, pli_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    video::spawn_decoder(
        media_rx,
        Some(au_rx),
        store.clone(),
        Some(audio_tx),
        Some(pli_tx),
    );
    let udp_stats = Arc::new(udp_video::UdpStats::default());
    let (udp_evt_tx, udp_evt_rx) = tokio::sync::mpsc::unbounded_channel();
    let audio = match audio::spawn(audio_rx) {
        Ok(player) => Some(player),
        Err(err) => {
            tracing::warn!("音频播放不可用: {err:#}");
            None
        }
    };
    let audio_mute = audio.as_ref().map(|player| player.mute_flag());

    let (input_tx, input_rx) = gui::input_sender();
    gamepad::spawn(input_tx.clone());
    let (clipboard, clipboard_rx) = clipboard::spawn();
    let mut shared = gui::GuiShared::new();
    shared.codec = rtc.codec_label.clone();
    shared.ice = rtc.ice_state.clone();
    shared.cursor = rtc.cursor_state.clone();
    shared.cursor_seq = rtc.cursor_seq.clone();
    let os_low = auth.os.to_ascii_lowercase();
    let is_android = os_low.contains("android")
        || std::env::var("BLINKDESK_TARGET_ANDROID").ok().as_deref() == Some("1");
    tracing::info!(os = %auth.os, is_android, "识别被控端系统类型");
    let (cmd_tx, cmd_rx) = gui::command_channel();
    let (phone_cmd_tx, phone_cmd_rx) = scrcpy::phone_command_channel();
    let phone_shared = if is_android {
        let mut ps = scrcpy::PhoneShared::new(&auth.device_name);
        *ps.device_name.lock().unwrap() = auth.device_name.clone();
        ps.is_webrtc = true;
        ps.audio_mute = audio_mute.clone();
        ps.set_status("正在建立手机视频通道…");
        Some(ps)
    } else {
        None
    };

    let session_store = store.clone();
    let session_shared = shared.clone();
    let session_phone_shared = phone_shared.clone();
    tokio::spawn(async move {
        if let Err(err) = session_loop(
            channel,
            rtc,
            input_rx,
            session_store,
            clipboard,
            clipboard_rx,
            session_shared,
            cmd_rx,
            if is_android { Some(phone_cmd_rx) } else { None },
            session_phone_shared,
            udp_evt_rx,
            udp_evt_tx,
            au_tx,
            udp_stats,
            pli_rx,
        )
        .await
        {
            tracing::error!("会话结束: {err:#}");
        }
    });

    if let Some(hwnd) = notify {
        connect::notify_started(hwnd);
    }
    if std::env::var("BLINKDESK_AUDIO_ENABLED").ok().as_deref() == Some("0") {
        if let Some(m) = audio_mute.as_ref() {
            m.store(true, Ordering::Relaxed);
        }
    }
    if let Some(ps) = phone_shared {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let title = format!("BlinkDesk 手机 · {}", auth.device_name);
        gui_phone::run(store, title, input_tx, phone_cmd_tx, ps, stop_flag)?;
    } else {
        let title = format!("BlinkDesk · {} · SAS {}", auth.device_name, auth.sas_code);
        gui::run(store, title, input_tx, audio_mute, shared, cmd_tx)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn session_loop(
    mut channel: signaling::SignalingChannel,
    mut rtc: rtc::ClientRtc,
    mut input_rx: UnboundedReceiver<gui::InputEvent>,
    store: Arc<video::FrameStore>,
    clipboard: crate::clipboard::Clipboard,
    mut clipboard_rx: UnboundedReceiver<(String, String)>,
    shared: gui::GuiShared,
    mut cmd_rx: UnboundedReceiver<gui::GuiCommand>,
    mut phone_cmd_rx: Option<UnboundedReceiver<scrcpy::PhoneCommand>>,
    phone_shared: Option<scrcpy::PhoneShared>,
    mut udp_evt_rx: tokio::sync::mpsc::UnboundedReceiver<udp_video::UdpEvent>,
    udp_evt_tx: tokio::sync::mpsc::UnboundedSender<udp_video::UdpEvent>,
    au_tx: tokio::sync::mpsc::UnboundedSender<Vec<u8>>,
    udp_stats: Arc<udp_video::UdpStats>,
    mut pli_rx: tokio::sync::mpsc::UnboundedReceiver<()>,
) -> Result<()> {
    // 心跳
    {
        let heartbeat_tx = channel.outgoing.clone();
        let session_id = channel.session_id.clone();
        tokio::spawn(async move {
            let mut seq = 1u64;
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                let env = pc_core::protocol::SignalingEnvelope {
                    msg_type: "heartbeat".to_string(),
                    request_id: Some(Uuid::new_v4().to_string()),
                    session_id: Some(session_id.clone()),
                    ts_ms: signaling::now_millis(),
                    payload: json!({ "seq": seq }),
                };
                seq += 1;
                if heartbeat_tx.send(env).is_err() {
                    break;
                }
            }
        });
    }

    let mut stats_tick = tokio::time::interval(Duration::from_secs(1));
    let mut last_decoded = 0u64;
    let mut last_udp_frames = 0u64;
    let mut last_udp_dropped = 0u64;
    let mut last_udp_fec = 0u64;
    let mut last_report = Instant::now();
    let mut stats_seq = 1u64;
    let mut clipboard_seq = 1u64;
    let mut cmd_seq = 1u64;
    // 黑屏自愈：记录最后一帧时间，长时间无新帧就向被控端请求关键帧。
    let mut last_frame_at = Instant::now();
    let mut last_key_request: Option<Instant> = None;
    // B1：连上之后请求一次 UDP 通道；被控端拒绝或没通就一直走 WebRTC。
    let mut conn_tick = tokio::time::interval(Duration::from_millis(200));
    let mut udp_probed = false;
    // ICE 时序保护：必须等被控端 Answer 应用完成（设置好 remote_ufrag/pwd 并进入 controlling 态）
    // 后，才注入远端候选并发送本地候选。否则本地候选提前发出去会引发对端 STUN 抢跑，
    // 在 add_remote_ice 之前触发 webrtc-ice 0.12 重复创建 prflx 候选并偶发 30s 提名死锁。
    let mut answer_applied = false;
    let mut pending_local_ice: Vec<webrtc::ice_transport::ice_candidate::RTCIceCandidateInit> =
        Vec::new();
    let mut pending_remote_ice: Vec<webrtc::ice_transport::ice_candidate::RTCIceCandidateInit> =
        Vec::new();
    // 连接看门狗：ICE 长时间建立不起来就结束会话，避免窗口永久卡在「正在建立加密连接」。
    let connect_deadline = Instant::now() + Duration::from_secs(25);
    let mut connect_tick = tokio::time::interval(Duration::from_secs(1));

    loop {
        tokio::select! {
            _ = connect_tick.tick() => {
                if !rtc.connected.load(Ordering::Relaxed) && Instant::now() >= connect_deadline {
                    // 让窗口从"一直连接中"变成明确的失败态，用户可以直接关窗重试。
                    if let Ok(mut s) = shared.ice.lock() {
                        *s = "连接失败".to_string();
                    }
                    shared.push_notice("连接超时：25 秒内未能建立 P2P 通道，请重试");
                    bail!("连接超时：25 秒内未能建立 P2P 通道，请重试（可切换 Wi-Fi / 关闭移动数据后再连）");
                }
            }
            env = channel.incoming.recv() => {
                let Some(env) = env else { bail!("信令连接已关闭") };
                match env.msg_type.as_str() {
                    "answer" => {
                        if let Some(sdp) = env.payload.get("sdp").and_then(|v| v.as_str()) {
                            let cands = sdp
                                .lines()
                                .filter(|l| l.trim_start().starts_with("a=candidate"))
                                .count();
                            rtc.apply_answer(sdp).await?;
                            answer_applied = true;
                            tracing::info!(
                                "已应用被控端 Answer，开始 ICE 协商 candidates_in_sdp={cands}"
                            );
                            tracing::info!("remote answer media sections:\n{}", sdp_media_summary(sdp));

                            // 先注入缓存的远端候选，再按 IPv4 host 优先顺序发送本地候选，
                            // 确保对端 STUN 抵达时远端 host 候选已就位，不产生重复 prflx。
                            for remote_init in pending_remote_ice.drain(..) {
                                rtc.add_remote_ice(remote_init).await;
                            }
                            pending_local_ice.sort_by_key(|c| {
                                let s = &c.candidate;
                                let is_host = s.contains(" typ host");
                                let is_v4 = s
                                    .split_whitespace()
                                    .nth(4)
                                    .map(|ip| !ip.contains(':'))
                                    .unwrap_or(false);
                                match (is_host, is_v4) {
                                    (true, true) => 0u8,
                                    (true, false) => 1u8,
                                    (false, true) => 2u8,
                                    (false, false) => 3u8,
                                }
                            });
                            for init in pending_local_ice.drain(..) {
                                tracing::info!(candidate = %init.candidate, "发送本地 ICE 候选");
                                channel.send(
                                    "ice_candidate",
                                    json!({
                                        "session_token": channel.session_token,
                                        "candidate": init.candidate,
                                        "sdp_mid": init.sdp_mid.unwrap_or_default(),
                                        "sdp_m_line_index": init.sdp_mline_index.unwrap_or(0),
                                    }),
                                )?;
                            }
                        }
                    }
                    "ice_candidate" => {
                        tracing::info!(
                            "收到远端 ICE 候选 payload={}",
                            serde_json::to_string(&env.payload).unwrap_or_default()
                        );
                        if let (Some(candidate), Some(mid), Some(idx)) = (
                            env.payload.get("candidate").and_then(|v| v.as_str()),
                            env.payload.get("sdp_mid").and_then(|v| v.as_str()),
                            env.payload.get("sdp_m_line_index").and_then(|v| v.as_u64()),
                        ) {
                            let init = webrtc::ice_transport::ice_candidate::RTCIceCandidateInit {
                                candidate: candidate.to_string(),
                                sdp_mid: Some(mid.to_string()),
                                sdp_mline_index: Some(idx as u16),
                                username_fragment: None,
                            };
                            if answer_applied {
                                rtc.add_remote_ice(init).await;
                            } else {
                                pending_remote_ice.push(init);
                            }
                        } else {
                            tracing::warn!("ICE 候选字段缺失，已丢弃");
                        }
                    }
                    "disconnect" => {
                        let reason = env.payload.get("error")
                            .and_then(|v| v.as_str())
                            .or_else(|| env.payload.get("reason").and_then(|v| v.as_str()))
                            .unwrap_or("被控端断开");
                        bail!("会话结束: {reason}");
                    }
                    _ => {}
                }
            }
            init = rtc.ice_tx.recv() => {
                let Some(init) = init else { continue };
                if !answer_applied {
                    pending_local_ice.push(init);
                    continue;
                }
                tracing::info!(candidate = %init.candidate, "发送本地 ICE 候选");
                channel.send(
                    "ice_candidate",
                    json!({
                        "session_token": channel.session_token,
                        "candidate": init.candidate,
                        "sdp_mid": init.sdp_mid.unwrap_or_default(),
                        "sdp_m_line_index": init.sdp_mline_index.unwrap_or(0),
                    }),
                )?;
            }
            event = input_rx.recv() => {
                let Some(event) = event else { continue };
                match event {
                    gui::InputEvent::Pointer(frame) => {
                        let _ = rtc.send_pointer_frame(&frame.encode()).await;
                    }
                    gui::InputEvent::Key(frame) => {
                        let ok = rtc.send_input_frame(&frame.encode()).await;
                        if !ok {
                            tracing::warn!(vk = frame.vk_code, is_down = frame.is_down, "键盘帧发送失败");
                        }
                    }
                    gui::InputEvent::Gamepad(frame) => {
                        let _ = rtc.send_input_frame(&frame.encode()).await;
                    }
                }
            }
            text = rtc.control_rx.recv() => {
                let Some(text) = text else { continue };
                if text.starts_with("IN") {
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let op = value.get("op").and_then(|v| v.as_str()).unwrap_or("");
                    match op {
                        "udp_video_offer" => {
                            let ok = value.pointer("/data/ok").and_then(|v| v.as_bool()).unwrap_or(false);
                            if !ok {
                                let reason = value
                                    .pointer("/data/reason")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("unknown");
                                tracing::info!(reason, "被控端拒绝 B1 UDP 视频通道，继续用 WebRTC");
                                continue;
                            }
                            let token_hex = value
                                .pointer("/data/token")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let mut candidates: Vec<(String, u16)> = Vec::new();
                            if let Some(list) = value.pointer("/data/candidates").and_then(|v| v.as_array()) {
                                for item in list {
                                    let addr = item.get("addr").and_then(|v| v.as_str()).unwrap_or("");
                                    let port = item.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                                    if !addr.is_empty() && port > 0 {
                                        candidates.push((addr.to_string(), port));
                                    }
                                }
                            }
                            let token = hex::decode(token_hex).unwrap_or_default();
                            if token.len() != 8 || candidates.is_empty() {
                                tracing::warn!(%token_hex, n = candidates.len(), "UDP 通道协商参数无效");
                                continue;
                            }
                            let mut key = [0u8; 8];
                            key.copy_from_slice(&token);
                            tracing::info!(?candidates, "收到 UDP 通道候选，开始握手");
                            let stats = udp_stats.clone();
                            let ftx = au_tx.clone();
                            let etx = udp_evt_tx.clone();
                            tokio::spawn(async move {
                                udp_video::run(candidates, key, stats, ftx, etx).await;
                            });
                        }
                        "gamepad_status" => {
                            let msg = value.pointer("/data/message").and_then(|v| v.as_str()).unwrap_or("");
                            tracing::info!("虚拟手柄: {msg}");
                        }
                        "clipboard_sync" => {
                            if !shared.clipboard_enabled.load(Ordering::Relaxed) {
                                continue;
                            }
                            if let (Some(text), Some(_hash)) = (
                                value.pointer("/data/utf8_text").and_then(|v| v.as_str()),
                                value.pointer("/data/hash_sha256").and_then(|v| v.as_str()),
                            ) {
                                clipboard.set_remote(text);
                                tracing::debug!("已应用远端剪贴板（{} 字符）", text.chars().count());
                            }
                        }
                        "display_topology" => {
                            let mut monitors = Vec::new();
                            if let Some(list) = value.pointer("/data/monitors").and_then(|v| v.as_array()) {
                                for item in list {
                                    let index = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as u8;
                                    let name = item
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("显示器")
                                        .to_string();
                                    let is_virtual = item
                                        .get("is_virtual")
                                        .and_then(|v| v.as_bool())
                                        .unwrap_or(false);
                                    monitors.push(gui::MonitorInfo { index, name, is_virtual });
                                }
                            }
                            if let Some(active) = value.pointer("/data/active_monitor").and_then(|v| v.as_u64()) {
                                shared.active_monitor.store(active as u8, Ordering::Relaxed);
                            }
                            tracing::info!("收到显示器拓扑，共 {} 台", monitors.len());
                            *shared.monitors.lock().unwrap() = monitors;
                        }
                        "virtual_display_notice" => {
                            if let Some(msg) = value.pointer("/data/message").and_then(|v| v.as_str()) {
                                tracing::info!(notice = msg, "收到被控端状态提示");
                                shared.push_notice(msg);
                            }
                        }
                        "host_telemetry" => {
                            let data = value.get("data").unwrap_or(&serde_json::Value::Null);
                            tracing::info!(telemetry = %data, "收到被控端遥测信息");
                            let enc = data
                                .get("encoder_backend")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let gpu = data
                                .get("encoder_gpu")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let label = match (gpu.is_empty(), enc.is_empty()) {
                                (false, false) => format!("{gpu} ({enc})"),
                                (false, true) => gpu.to_string(),
                                (true, false) => enc.to_string(),
                                (true, true) => String::new(),
                            };
                            if !label.is_empty() {
                                *shared.host_encoder.lock().unwrap() = label;
                            }
                            if let Some(tfps) = data.get("target_fps").and_then(|v| v.as_u64()) {
                                if tfps >= 15 {
                                    shared
                                        .host_target_fps
                                        .store(tfps.min(240) as u8, Ordering::Relaxed);
                                }
                            }
                        }
                        "phone_orientation" => {
                            if let (Some(w), Some(h)) = (
                                value.pointer("/data/width").and_then(|v| v.as_u64()),
                                value.pointer("/data/height").and_then(|v| v.as_u64()),
                            ) {
                                tracing::info!(width = w, height = h, "收到手机横竖屏方向变更通知");
                                if let Some(ps) = phone_shared.as_ref() {
                                    ps.width.store(w as u32, Ordering::Relaxed);
                                    ps.height.store(h as u32, Ordering::Relaxed);
                                }
                            }
                        }
                        "phone_state" => {
                            let muted = value.pointer("/data/phone_muted").and_then(|v| v.as_bool()).unwrap_or(false);
                            let before_vol = value.pointer("/data/before_vol").and_then(|v| v.as_i64());
                            let vol = value.pointer("/data/vol").and_then(|v| v.as_i64());
                            let stream_muted = value.pointer("/data/stream_muted").and_then(|v| v.as_bool());
                            let err = value.pointer("/data/err").and_then(|v| v.as_str()).unwrap_or("");
                            tracing::info!(
                                phone_muted = muted,
                                ?before_vol,
                                ?vol,
                                ?stream_muted,
                                err,
                                "收到手机音量/静音状态回执"
                            );
                            if let Some(ps) = phone_shared.as_ref() {
                                ps.phone_muted.store(muted, Ordering::Relaxed);
                                if let Some(v) = vol {
                                    if !muted && v > 0 && !err.is_empty() {
                                        ps.push_notice(format!("手机拒绝静音({err})"));
                                    } else if muted {
                                        ps.push_notice("手机已静音 · 声音仅从电脑输出");
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            cmd = cmd_rx.recv() => {
                let Some(cmd) = cmd else { continue };
                cmd_seq += 1;
                let payload = match cmd {
                    gui::GuiCommand::SwitchMonitor(index) => json!({
                        "op": "switch_monitor",
                        "seq": cmd_seq,
                        "data": { "monitor_index": index },
                    }),
                    gui::GuiCommand::Shortcut(preset) => json!({
                        "op": "shortcut_action",
                        "seq": cmd_seq,
                        "data": { "preset": preset },
                    }),
                    gui::GuiCommand::StreamConfig {
                        max_width,
                        max_height,
                        target_fps,
                        max_bitrate_kbps,
                        apply_display_mode,
                        display_width,
                        display_height,
                        restore_display_mode,
                    } => json!({
                        "op": "stream_config",
                        "seq": cmd_seq,
                        "data": {
                            "max_width": max_width,
                            "max_height": max_height,
                            "target_fps": target_fps,
                            "max_bitrate_kbps": max_bitrate_kbps,
                            "codec_pref": "H264",
                            "apply_display_mode": apply_display_mode,
                            "display_width": display_width,
                            "display_height": display_height,
                            "restore_display_mode": restore_display_mode
                        },
                    }),
                    gui::GuiCommand::RequestKeyframe => json!({
                        "op": "request_keyframe",
                        "seq": cmd_seq,
                        "data": { "reason": "client_request" },
                    }),
                };
                let sent = rtc.send_control_json(payload.to_string()).await;
                tracing::info!(sent, %payload, "发送控制命令");
            }
            event = udp_evt_rx.recv() => {
                let Some(event) = event else { continue };
                match event {
                    udp_video::UdpEvent::Punch { addr, port } => {
                        let payload = json!({
                            "op": "udp_video_punch",
                            "seq": 2,
                            "data": { "addr": addr, "port": port },
                        });
                        let sent = rtc.send_control_json(payload.to_string()).await;
                        tracing::info!(sent, %addr, port, "请求服务端向本机 UDP 打洞");
                    }
                    udp_video::UdpEvent::Up { peer, local_port } => {
                        tracing::info!(%peer, local_port, "B1 UDP 视频通道已启用");
                    }
                    udp_video::UdpEvent::Down { reason } => {
                        tracing::warn!(%reason, "B1 UDP 视频通道停止，回退 WebRTC");
                    }
                }
            }
            _ = conn_tick.tick() => {
                if !udp_probed && rtc.connected.load(Ordering::Relaxed) {
                    udp_probed = true;
                    if let Some(ps) = phone_shared.as_ref() {
                        ps.set_status("已连接 · WebRTC");
                    }
                    // 按设备独立偏好起跑（未指定环境变量时默认 2560x1440 @ 60fps / 16Mbps）
                    let init_w = std::env::var("BLINKDESK_MAX_WIDTH")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|&v| (640..=3840).contains(&v))
                        .unwrap_or(2560);
                    let init_h = std::env::var("BLINKDESK_MAX_HEIGHT")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|&v| (360..=2160).contains(&v))
                        .unwrap_or(1440);
                    let init_fps = std::env::var("BLINKDESK_TARGET_FPS")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|&v| (15..=240).contains(&v))
                        .unwrap_or(0);
                    let init_bitrate = std::env::var("BLINKDESK_BITRATE_KBPS")
                        .ok()
                        .and_then(|v| v.parse::<u32>().ok())
                        .filter(|&v| (1000..=50000).contains(&v))
                        .unwrap_or(24000);
                    cmd_seq += 1;
                    let init_cfg = json!({
                        "op": "stream_config",
                        "seq": cmd_seq,
                        "data": {
                            "max_width": init_w,
                            "max_height": init_h,
                            "target_fps": init_fps,
                            "max_bitrate_kbps": init_bitrate,
                            "codec_pref": "H264",
                            "apply_display_mode": false
                        }
                    });
                    let _ = rtc.send_control_json(init_cfg.to_string()).await;

                    let payload = json!({ "op": "udp_video_probe", "seq": 3, "data": {} });
                    let sent = rtc.send_control_json(payload.to_string()).await;
                    tracing::info!(sent, "请求 B1 UDP 视频通道");
                }
            }
            result = clipboard_rx.recv() => {
                let Some((text, hash)) = result else { continue };
                if !shared.clipboard_enabled.load(Ordering::Relaxed) {
                    continue;
                }
                clipboard_seq += 1;
                let payload = json!({
                    "op": "clipboard_sync",
                    "seq": clipboard_seq,
                    "data": {
                        "mime": "TEXT_PLAIN",
                        "utf8_text": text,
                        "hash_sha256": hash,
                    }
                });
                let _ = rtc.send_control_json(payload.to_string()).await;
            }
            pcmd = async {
                match phone_cmd_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            } => {
                let Some(pcmd) = pcmd else { continue };
                match pcmd {
                    scrcpy::PhoneCommand::Stop => {
                        let _ = channel.send("disconnect", json!({ "reason": "CLIENT_QUIT" }));
                        break;
                    }
                    scrcpy::PhoneCommand::Action("paste_clipboard") => {
                        if let Some(text) = clipboard.read_local() {
                            if !text.is_empty() {
                                cmd_seq += 1;
                                let req = json!({
                                    "op": "text_input",
                                    "seq": cmd_seq,
                                    "data": { "text": text }
                                });
                                let _ = rtc.send_control_json(req.to_string()).await;
                                if let Some(ps) = phone_shared.as_ref() {
                                    ps.push_notice("已将电脑剪贴板内容发送到手机");
                                }
                            } else if let Some(ps) = phone_shared.as_ref() {
                                ps.push_notice("电脑剪贴板为空");
                            }
                        }
                    }
                    scrcpy::PhoneCommand::Action("toggle_phone_mute") => {
                        let next = phone_shared
                            .as_ref()
                            .map(|ps| {
                                let n = !ps.phone_muted.load(Ordering::Relaxed);
                                ps.phone_muted.store(n, Ordering::Relaxed);
                                if n {
                                    // 开启「手机静音、仅电脑播」时自动确保电脑声音处于开启状态
                                    if let Some(m) = ps.audio_mute.as_ref() {
                                        m.store(false, Ordering::Relaxed);
                                    }
                                    ps.push_notice("正在将手机静音（仅电脑播）…");
                                } else {
                                    ps.push_notice("已恢复手机本地声音输出");
                                }
                                n
                            })
                            .unwrap_or(true);
                        cmd_seq += 1;
                        let action_str = if next { "phone_mute_on" } else { "phone_mute_off" };
                        let req = json!({
                            "op": "android_action",
                            "seq": cmd_seq,
                            "data": { "action": action_str }
                        });
                        let sent = rtc.send_control_json(req.to_string()).await;
                        tracing::info!(sent, action = action_str, "发送手机静音切换指令");
                    }
                    scrcpy::PhoneCommand::Action(act) => {
                        cmd_seq += 1;
                        let req = json!({
                            "op": "android_action",
                            "seq": cmd_seq,
                            "data": { "action": act }
                        });
                        let sent = rtc.send_control_json(req.to_string()).await;
                        tracing::info!(sent, action = act, "发送手机快捷控制指令");
                    }
                    scrcpy::PhoneCommand::ToggleRecord | scrcpy::PhoneCommand::Restart { .. } => {}
                }
            }
            _ = pli_rx.recv() => {
                // 丢包或解码队列溢出导致参考帧断裂：发标准 RTCP PLI + 控制通道请求关键帧
                let _ = rtc.send_pli().await;
                cmd_seq += 1;
                let req = json!({
                    "op": "request_keyframe",
                    "seq": cmd_seq,
                    "data": { "reason": "rtp_loss_recovery" }
                });
                let _ = rtc.send_control_json(req.to_string()).await;
            }
            _ = stats_tick.tick() => {
                let decoded = store.decoded_frames.load(Ordering::Relaxed);
                let delta = decoded.saturating_sub(last_decoded);
                if delta > 0 {
                    last_frame_at = Instant::now();
                }
                let elapsed = last_report.elapsed().as_secs_f32().max(0.001);
                let fps = delta as f32 / elapsed;
                let decode_ms = store.decode_ms.load(Ordering::Relaxed);
                let connected = rtc.connected.load(Ordering::Relaxed);
                let udp_active = udp_stats.active.load(Ordering::Relaxed);
                let udp_frames = udp_stats.frames.load(Ordering::Relaxed);
                let udp_dropped = udp_stats.dropped.load(Ordering::Relaxed);
                let udp_fec = udp_stats.fec.load(Ordering::Relaxed);
                let d_udp_frames = udp_frames.saturating_sub(last_udp_frames);
                let d_udp_dropped = udp_dropped.saturating_sub(last_udp_dropped);
                let d_udp_fec = udp_fec.saturating_sub(last_udp_fec);
                last_udp_frames = udp_frames;
                last_udp_dropped = udp_dropped;
                last_udp_fec = udp_fec;
                let (stat_rtt_ms, stat_loss_pct, stat_dropped) = if udp_active {
                    let window = d_udp_frames + d_udp_dropped;
                    let loss_pct = if window > 0 {
                        (((d_udp_dropped as f32) + (d_udp_fec as f32) * 0.35) / window as f32 * 100.0)
                            .clamp(0.0, 100.0)
                    } else {
                        0.0
                    };
                    let rtt_us = udp_stats.last_rtt_us.load(Ordering::Relaxed);
                    let rtt_ms = if rtt_us > 0 {
                        (rtt_us / 1000).max(1)
                    } else {
                        udp_stats.rtt_us.load(Ordering::Relaxed) / 1000
                    };
                    (rtt_ms, loss_pct, d_udp_dropped)
                } else {
                    (0, 0.0, 0)
                };
                println!(
                    "[1s] decoded={decoded} (+{delta}) fps={fps:.1} decode={decode_ms}ms connected={connected} udp={udp_active} udp_frames={udp_frames} rtt={stat_rtt_ms}ms loss={stat_loss_pct:.1}%"
                );
                last_decoded = decoded;
                last_report = Instant::now();

                // 走 WebRTC 视频通道时定期发送 RTCP REMB，保持远端带宽估计在高位跑满帧率
                if connected && !udp_active {
                    rtc.send_remb(12_000_000.0).await;
                }

                if connected
                    && last_frame_at.elapsed() >= Duration::from_secs(3)
                    && last_key_request
                        .map(|at| at.elapsed() >= Duration::from_secs(2))
                        .unwrap_or(true)
                {
                    let _ = rtc.send_pli().await;
                    cmd_seq += 1;
                    let req = json!({
                        "op": "request_keyframe",
                        "seq": cmd_seq,
                        "data": { "reason": "no_frame_watchdog" }
                    });
                    let _ = rtc.send_control_json(req.to_string()).await;
                    last_key_request = Some(Instant::now());
                    tracing::warn!("超过 3 秒没有新画面，已向被控端请求关键帧 (RTCP PLI + control)");
                }

                let stats = json!({
                    "op": "client_stats",
                    "seq": stats_seq,
                    "data": {
                        "rtt_ms": stat_rtt_ms,
                        "loss_pct": stat_loss_pct,
                        "decode_fps": fps,
                        "bitrate_kbps": 0,
                        "decode_ms": decode_ms,
                        "frames_decoded": decoded,
                        "jb_delay_ms": 0,
                        "frames_dropped": stat_dropped,
                        "jitter_ms": 0,
                        "frames_emitted": decoded,
                        "jb_target_ms": 0,
                        "jb_min_ms": 0,
                        "jb_flush": 0
                    }
                });
                stats_seq += 1;
                let _ = rtc.send_control_json(stats.to_string()).await;
            }
            _ = tokio::signal::ctrl_c() => {
                let _ = channel.send("disconnect", json!({ "reason": "CLIENT_QUIT" }));
                break;
            }
        }
    }

    let _ = rtc.pc.close().await;
    Ok(())
}
