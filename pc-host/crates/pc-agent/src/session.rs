use crate::clipboard::ClipboardSync;
use pc_capture::cursor::query_host_cursor_snapshot;
use pc_capture::{CaptureBackendKind, CaptureError, CapturedFramePayload, HybridDesktopCapturer};
use pc_core::config::{detect_local_lan_ips, AgentConfig};
use pc_core::protocol::{CursorStateFrame, StreamConfigData};
use pc_encoder::fallback::AdaptiveEncoderManager;
use pc_encoder::quality::{AdaptiveQualityController, LatencyTracker};
use pc_encoder::EncoderConfig;
use pc_input::{
    execute_power_action, probe_vigem_availability, GamepadRumbleEvent, InputInjector,
    PowerActionKind, VigemXboxController, Win32InputInjector,
};
use pc_webrtc::{FastInputEvent, PeerSessionEvent, RtcPeerSession};
use serde_json::json;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use tracing::{error, info, warn};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod, TIMERR_NOERROR};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetPriorityClass, SetPriorityClass, SetThreadPriority,
    HIGH_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_CREATION_FLAGS,
    THREAD_PRIORITY_ABOVE_NORMAL,
};

struct HighResTimerGuard(bool);

impl HighResTimerGuard {
    fn acquire_1ms() -> Self {
        let ok = unsafe { timeBeginPeriod(1) } == TIMERR_NOERROR;
        Self(ok)
    }
}

impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                let _ = timeEndPeriod(1);
            }
        }
    }
}

struct HighPriorityProcessGuard(Option<PROCESS_CREATION_FLAGS>);

impl HighPriorityProcessGuard {
    fn acquire() -> Self {
        unsafe {
            let proc = GetCurrentProcess();
            let prev = GetPriorityClass(proc);
            let prev_flags = if prev != 0 && prev != HIGH_PRIORITY_CLASS.0 {
                if SetPriorityClass(proc, HIGH_PRIORITY_CLASS).is_ok() {
                    Some(PROCESS_CREATION_FLAGS(prev))
                } else {
                    None
                }
            } else {
                None
            };
            Self(prev_flags)
        }
    }
}

impl Drop for HighPriorityProcessGuard {
    fn drop(&mut self) {
        if let Some(prev) = self.0 {
            unsafe {
                let proc = GetCurrentProcess();
                let target = if prev.0 != 0 { prev } else { NORMAL_PRIORITY_CLASS };
                let _ = SetPriorityClass(proc, target);
            }
        }
    }
}

pub struct ActiveStreamHandle {
    stop_flag: Arc<AtomicBool>,
    cmd_tx: std::sync::mpsc::Sender<CaptureControl>,
    vid_notify: Arc<Notify>,
}

impl ActiveStreamHandle {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        self.vid_notify.notify_one();
    }

    pub fn refresh_topology(&self) {
        let _ = self.cmd_tx.send(CaptureControl::SendTopology);
    }
}

/// 启动采集（DXGI 优先 + GDI BitBlt 自动降级）-> 编码（NVENC H.265 优先 + OpenH264 软编自动降级）
/// -> WebRTC MediaTrack 推流，以及 DataChannel 控制指令/剪贴板/电源操作循环。
pub fn spawn_streaming_pipeline(
    rt_handle: tokio::runtime::Handle,
    peer: Arc<RtcPeerSession>,
    mut peer_events: mpsc::Receiver<PeerSessionEvent>,
    injector: Arc<Win32InputInjector>,
    device_id: String,
    agent_cfg: AgentConfig,
    initial_display_name: Option<String>,
    on_vdd_changed: Option<Arc<dyn Fn() + Send + Sync>>,
    on_stream_screen_changed: Option<Arc<dyn Fn(String) + Send + Sync>>,
) -> ActiveStreamHandle {
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_cap = stop_flag.clone();
    let stop_inp = stop_flag.clone();
    let stop_clip = stop_flag.clone();
    let dc_open_flag = Arc::new(AtomicBool::new(false));
    let dc_open_clip = dc_open_flag.clone();

    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<CaptureControl>();
    let cmd_tx_handle = cmd_tx.clone();

    // Bypass async tokio mpsc + clipboard/ViGEm contention by injecting mouse & keyboard frames
    // directly inside the DataChannel receive callback (<50us latency).
    let inj_fast = injector.clone();
    peer.set_fast_input_hook(Arc::new(move |ev| match ev {
        FastInputEvent::Pointer(ptr) => {
            if let Err(err) = inj_fast.inject_pointer(&ptr) {
                warn!("fast inject_pointer failed: {err}");
            }
        }
        FastInputEvent::Key(key) => {
            if let Err(err) = inj_fast.inject_key(&key) {
                warn!("fast inject_key failed: {err}");
            }
        }
    }));
    // Ordered FIFO video queue (never silently drop already-encoded P-frames which breaks reference
    // chains into H.264 macroblock mosaic). Backpressure skips frames BEFORE encoding instead.
    const VID_QUEUE_CAP: usize = 6;
    // A/B 开关：恒定帧节拍（测试用，默认关闭）。
    //
    // 静止屏时 DXGI 不再产出新帧，本实现连"重复帧"都不发；配合下面的 `skip_static`，
    // 接收端看到的帧间隔会在 16ms（活动）与 128ms（跳帧后每 8 帧发 1 帧）之间横跳。
    // libwebrtc 的 jitter 估计器正是按到达间隔方差抬高 jitter buffer 目标的，
    // 而"按内容跳帧"是所有对标产品（Sunshine/Moonlight/Parsec）都不做的事——
    // 这比 field trial 更可能是 174ms 固定基线的真因。
    //
    // 打开后：静止期按 frame_budget 重编上一帧（不强制 IDR、不跳帧），节拍恒定为 1/fps。
    //   set AGILECAPSULE_CONSTANT_CADENCE=1     （0 或空 = 关闭）
    let constant_cadence = std::env::var("AGILECAPSULE_CONSTANT_CADENCE")
        .map(|v| {
            let v = v.trim();
            !v.is_empty() && v != "0"
        })
        .unwrap_or(false);
    if constant_cadence {
        info!(
            "constant cadence mode ON: static frames re-encoded at frame_budget, skip_static disabled"
        );
    }
    let vid_queue: Arc<Mutex<VecDeque<(pc_encoder::EncodedPacket, u32)>>> =
        Arc::new(Mutex::new(VecDeque::with_capacity(VID_QUEUE_CAP)));
    let vid_notify = Arc::new(Notify::new());
    let q_cap = vid_queue.clone();
    let q_send = vid_queue.clone();
    let notify_cap = vid_notify.clone();
    let notify_send = vid_notify.clone();
    let notify_handle = vid_notify.clone();
    let stop_send = stop_flag.clone();
    let active_mon_rect = Arc::new(Mutex::new((0u8, 0i32, 0i32, 1920u32, 1080u32)));
    let mon_rect_cap = active_mon_rect.clone();
    let mon_rect_cursor = active_mon_rect.clone();

    // B1：独立 UDP 视频通道。只有控制端显式 probe 才启动，不占默认端口，
    // 启动后视频包走它、跳过 WebRTC RTP；对端 3 秒不发 PING 就自动停发回退。
    let udp_video_cell: Arc<Mutex<Option<Arc<crate::udp_video::UdpVideoServer>>>> =
        Arc::new(Mutex::new(None));
    // 0 = 由系统分配端口（推荐）：WebRTC/ICE 自己会占一批随机 UDP 端口，
    // 固定端口撞车的概率不低，撞上就静默起不来。
    let udp_video_port: u16 = std::env::var("AGILECAPSULE_UDP_VIDEO_PORT")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    let udp_video_send = udp_video_cell.clone();

    let real_rtt_ms = Arc::new(AtomicU32::new(30));
    // 窗口内 RTT 峰值：客户端每秒只报一个采样，5 秒才落一次日志，
    // 200ms 这种尖峰很容易正好落在两次日志之间而被漏掉。
    let real_rtt_peak_ms = Arc::new(AtomicU32::new(0));
    let rtt_peak_cap = real_rtt_peak_ms.clone();
    let rtt_peak_log = real_rtt_peak_ms.clone();
    // 接收侧拆解指标：抖动缓冲 / 解码耗时 / 丢帧，用来定位"200ms 到底花在哪一段"
    let real_jb_delay_ms = Arc::new(AtomicU32::new(0));
    let real_decode_ms = Arc::new(AtomicU32::new(0));
    let real_frames_dropped = Arc::new(AtomicU32::new(0));
    let jb_cap = real_jb_delay_ms.clone();
    let dec_ms_cap = real_decode_ms.clone();
    let drop_cap = real_frames_dropped.clone();
    let jb_log = real_jb_delay_ms.clone();
    let dec_ms_log = real_decode_ms.clone();
    let drop_log = real_frames_dropped.clone();
    // 到达抖动 / 缓冲送出帧数 / 成功解码帧数：区分下行节奏问题与解码阻塞
    let real_jitter_ms = Arc::new(AtomicU32::new(0));
    let real_frames_emitted = Arc::new(AtomicU32::new(0));
    let real_frames_decoded = Arc::new(AtomicU32::new(0));
    let jitter_cap = real_jitter_ms.clone();
    let emitted_cap = real_frames_emitted.clone();
    let decoded_cap = real_frames_decoded.clone();
    let jitter_log = real_jitter_ms.clone();
    let emitted_log = real_frames_emitted.clone();
    let decoded_log = real_frames_decoded.clone();
    let real_jb_target_ms = Arc::new(AtomicU32::new(0));
    let real_jb_min_ms = Arc::new(AtomicU32::new(0));
    let real_jb_flush = Arc::new(AtomicU32::new(0));
    let jb_target_cap = real_jb_target_ms.clone();
    let jb_min_cap = real_jb_min_ms.clone();
    let jb_flush_cap = real_jb_flush.clone();
    let jb_target_log = real_jb_target_ms.clone();
    let jb_min_log = real_jb_min_ms.clone();
    let jb_flush_log = real_jb_flush.clone();
    let real_loss_x100 = Arc::new(AtomicU32::new(0));
    let real_decode_fps_x10 = Arc::new(AtomicU32::new(0));
    let real_target_fps = Arc::new(AtomicU32::new(agent_cfg.max_fps as u32));
    let real_bitrate_kbps = Arc::new(AtomicU32::new(agent_cfg.default_bitrate_kbps.max(500)));
    let rtt_cap = real_rtt_ms.clone();
    let loss_cap = real_loss_x100.clone();
    let dec_fps_cap = real_decode_fps_x10.clone();
    let dec_fps_cap_log = real_decode_fps_x10.clone();
    let target_fps_cap = real_target_fps.clone();
    let bitrate_cap_send = real_bitrate_kbps.clone();
    let bitrate_cap_ev = real_bitrate_kbps.clone();

    let peer_sender_task = peer.clone();
    rt_handle.spawn(async move {
        let mut logged_first = false;
        loop {
            notify_send.notified().await;
            if stop_send.load(Ordering::Relaxed) {
                break;
            }
            loop {
                let next = q_send.lock().pop_front();
                let Some((pkt, samples)) = next else {
                    break;
                };
                if stop_send.load(Ordering::Relaxed) {
                    break;
                }
                if !logged_first {
                    logged_first = true;
                    info!(
                        codec = ?pkt.codec,
                        backend = pkt.backend.as_str(),
                        bytes = pkt.data.len(),
                        keyframe = pkt.is_keyframe,
                        "Sending video frames over WebRTC RTP track"
                    );
                }
                // 先把当前目标码率下发给整形器，再发包，保证整形速率与码控同步
                let cur_bitrate_kbps = bitrate_cap_send.load(Ordering::Relaxed);
                peer_sender_task.set_target_bitrate_kbps(cur_bitrate_kbps);
                // B1：UDP 通道已握手时视频走自己的路径，不再进 WebRTC RTP
                // （libwebrtc 的 jb 估计器是 50~70ms 延迟的主因，绕开它才有的赚）。
                let udp_lane = { udp_video_send.lock().clone() };
                if let Some(lane) = udp_lane {
                    if lane.is_active() {
                        lane.send_frame(&pkt, cur_bitrate_kbps, peer_sender_task.is_lan_direct())
                            .await;
                        continue;
                    }
                }
                if let Err(err) = peer_sender_task.send_video_packet(&pkt, samples).await {
                    warn!("send_video_packet failed: {err}");
                }
            }
        }
    });

    // Capture and stream PC system audio (WASAPI loopback -> Opus -> WebRTC RTP audio track)
    crate::audio::spawn_audio_capture_task(rt_handle.clone(), peer.clone(), stop_flag.clone());

    // Stream live Windows cursor state (visible, shape kind, normalized coordinates) when
    // compose_cursor = false so Android always renders a crisp, zero-ghosting cursor at 0ms.
    if !agent_cfg.compose_cursor {
        let peer_cur = peer.clone();
        let stop_cur = stop_flag.clone();
        let dc_open_cur = dc_open_flag.clone();
        let rect_cur = mon_rect_cursor;
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(Duration::from_millis(16));
            let mut prev_sent: Option<(bool, u8, u8, i32, i32)> = None;
            while !stop_cur.load(Ordering::Relaxed) {
                ticker.tick().await;
                if !dc_open_cur.load(Ordering::Relaxed) {
                    continue;
                }
                let snap = query_host_cursor_snapshot();
                let (mon_idx, mx, my, mw, mh) = *rect_cur.lock();
                let mw_f = mw.max(1) as f32;
                let mh_f = mh.max(1) as f32;
                let norm_x = ((snap.screen_x - mx) as f32 / mw_f).clamp(0.0, 1.0);
                let norm_y = ((snap.screen_y - my) as f32 / mh_f).clamp(0.0, 1.0);
                let qx = (norm_x * 4096.0).round() as i32;
                let qy = (norm_y * 4096.0).round() as i32;
                let key = (snap.visible, snap.kind, mon_idx, qx, qy);
                if prev_sent == Some(key) {
                    continue;
                }
                prev_sent = Some(key);
                let frame = CursorStateFrame {
                    visible: snap.visible,
                    kind: snap.kind,
                    monitor_index: mon_idx,
                    norm_x,
                    norm_y,
                };
                let _ = peer_cur.send_cursor_state(&frame).await;
            }
        });
    }

    let peer_vid = peer.clone();
    let inj_cap = injector.clone();
    let dev_id_cap = device_id.clone();
    let cfg_cap = agent_cfg.clone();
    let screen_cb_cap = on_stream_screen_changed.clone();

    // Dedicated OS thread for DXGI/D3D11/GDI capture & hardware encoding
    std::thread::Builder::new()
        .name("hybrid-capture-encode".to_string())
        .spawn(move || {
            // Enable 1 ms Windows scheduler resolution & elevated priority so capture/encode/input stay responsive.
            let _timer_guard = HighResTimerGuard::acquire_1ms();
            let _prio_guard = HighPriorityProcessGuard::acquire();
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
            }

            // 每会话按配置决定是否在服务端合成光标；默认 false，交给客户端本地绘制。
            pc_capture::set_compose_cursor(cfg_cap.compose_cursor);
            let mut capturer = HybridDesktopCapturer::new(0);
            let mut active_monitor: u8 = 0;
            let mut target_fps: u8 = cfg_cap.max_fps;
            // 客户端请求的帧率（未经修正），以及按实测单帧编码耗时推算出的帧率上限
            let mut requested_fps: u8 = cfg_cap.max_fps;
            let mut fps_hw_cap: u8 = 240;
            let mut last_idr_at = Instant::now() - Duration::from_secs(5);
            let mut idr_deferred = false;
            let mut static_idr_needed = true;
            let mut last_frame: Option<pc_capture::HybridCapturedFrame> = None;
            let mut last_static_idr_attempt = Instant::now() - Duration::from_secs(5);
            target_fps_cap.store(target_fps as u32, Ordering::Relaxed);
            let (mut max_w, mut max_h) = cfg_cap.default_quality.max_dimensions();
            let mut bitrate_kbps: u32 = cfg_cap.default_bitrate_kbps;

            let mut metrics = capturer.enumerate_displays();
            if let Some(ref target_name) = initial_display_name {
                if let Some(target_idx) = metrics
                    .displays
                    .iter()
                    .find(|d| d.device_name.eq_ignore_ascii_case(target_name))
                    .or_else(|| metrics.displays.iter().find(|d| d.is_virtual))
                    .map(|d| d.index)
                {
                    if capturer.select_display(target_idx).is_ok() {
                        active_monitor = target_idx;
                    }
                }
            }
            inj_cap.update_topology(metrics.clone());
            update_active_mon_rect(&mon_rect_cap, &metrics, active_monitor);
            notify_active_screen(&screen_cb_cap, &metrics, active_monitor);

            let primary = metrics
                .displays
                .iter()
                .find(|d| d.index == active_monitor)
                .or_else(|| metrics.displays.first())
                .cloned();
            let mut active_display_hz: u32 = primary
                .as_ref()
                .and_then(|d| pc_capture::query_display_mode(&d.device_name))
                .map(|(_, _, hz)| hz)
                .unwrap_or(60);
            // 启动会话时同时尊重：agent.toml max_fps、虚拟屏刷新率配置、以及当前显示器实际刷新率
            let vdd_target_hz = if primary.as_ref().is_some_and(|d| d.is_virtual) {
                cfg_cap.virtual_display_fps.clamp(30, 240) as u8
            } else {
                0
            };
            // 物理显示器初始帧率上限先收敛在 120fps 以内，避免连接尚未协商时 210Hz 显示器首帧过高引发部分手机拒流；
            // 一旦客户端在 DataChannel 下发 StreamConfig，即可按客户端请求提升到最高 240fps。
            let hz_cap = if vdd_target_hz > 0 {
                vdd_target_hz
            } else {
                (active_display_hz.clamp(30, 240) as u8).max(30)
            };
            target_fps = cfg_cap.max_fps.min(hz_cap).min(120).max(15);
            requested_fps = target_fps;
            target_fps_cap.store(target_fps as u32, Ordering::Relaxed);
            // 若是虚拟屏且用户配置了更高刷新率（如 120/144/240Hz），启动时即确保虚拟屏切到目标 Hz
            if let Some(ref mon) = primary {
                if mon.is_virtual && active_display_hz < target_fps as u32 {
                    if let Ok((_, _, ahz)) = pc_capture::set_display_resolution(
                        &mon.device_name,
                        true,
                        mon.phys_width.max(640),
                        mon.phys_height.max(360),
                        target_fps as u32,
                    ) {
                        active_display_hz = ahz;
                    }
                }
            }
            let (mut src_w, mut src_h) = primary
                .as_ref()
                .map(|d| (d.phys_width, d.phys_height))
                .unwrap_or((1920, 1080));
            let (mut enc_w, mut enc_h) = fit_resolution(src_w, src_h, max_w, max_h);

            let d3d_pair = capturer
                .d3d11_device_and_context()
                .map(|(d, c)| (d.clone(), c.clone()));

            let prefer_h265 = std::env::var("PCREMOTE_ENABLE_H265").as_deref() == Ok("1")
                && cfg_cap.prefer_nvenc_h265;
            // 编码档位必须服从协商结果：对端只声明了 Baseline 时，绝不能吐 High Profile
            // （CABAC + 8x8），否则手机这类只支持 Baseline 的硬解会直接拒流黑屏。
            let allow_high = peer_vid.h264_high_negotiated();
            pc_encoder::set_h264_high_allowed(allow_high);
            info!(
                allow_high,
                "H.264 profile 协商结果（false 时编码器强制 Base/Main）"
            );
            let mut encoder = match AdaptiveEncoderManager::new_with_preference(
                d3d_pair,
                src_w,
                src_h,
                EncoderConfig {
                    width: enc_w,
                    height: enc_h,
                    fps: target_fps,
                    bitrate_kbps,
                },
                prefer_h265,
            ) {
                Ok(e) => e,
                Err(e) => {
                    error!("Encoder pipeline init failed: {e}");
                    return;
                }
            };

            let mut topology_seq = 1u64;
            let mut cap_latency = LatencyTracker::new(240);
            let mut enc_latency = LatencyTracker::new(240);
            let mut quality_ctrl = AdaptiveQualityController::new(
                bitrate_kbps.min(cfg_cap.max_bitrate_cap_kbps.clamp(500, 50_000)),
                target_fps,
                max_w,
                max_h,
            );
            let mut last_perf_log = Instant::now();
            let mut last_qos_eval = Instant::now();
            let mut last_packet_sent_at: Option<Instant> = None;
            let mut last_cpu_hash: Option<u64> = None;
            let mut static_streak: u32 = 0;
            let mut prev_cap_backend = capturer.backend();
            let mut saved_physical_modes: Vec<(String, u32, u32, u32)> = Vec::new();
            let mut desktop_locked_streak: u32 = 0;
            let mut sent_locked_service_notice = false;

            while !stop_cap.load(Ordering::Relaxed) {
                while let Ok(ctrl) = cmd_rx.try_recv() {
                    match ctrl {
                        CaptureControl::ForceKeyframe => {
                            static_streak = 0;
                            static_idr_needed = true;
                            // 关键帧节流：1080p 一个 IDR 的码量相当于十几帧，
                            // PLI 风暴里连打 IDR 会把发送队列顶满，延迟反而更高。
                            if last_idr_at.elapsed() >= Duration::from_millis(250) {
                                last_idr_at = Instant::now();
                                encoder.force_keyframe();
                            } else {
                                idr_deferred = true;
                            }
                        }
                        CaptureControl::ForceSoftwareH264 => {
                            static_streak = 0;
                            static_idr_needed = true;
                            encoder.force_keyframe();
                            encoder.force_software_h264();
                        }
                        CaptureControl::SendTopology => {
                            metrics = capturer.enumerate_displays();
                            if !metrics.displays.is_empty()
                                && metrics.displays.iter().all(|d| d.index != active_monitor)
                            {
                                let fallback = metrics.displays[0].index;
                                if capturer.select_display(fallback).is_ok() {
                                    active_monitor = fallback;
                                    last_frame = None;
                                    static_idr_needed = true;
                                    encoder.force_keyframe();
                                }
                            }
                            sync_encoder_and_push_topology(
                                &metrics,
                                active_monitor,
                                &mon_rect_cap,
                                cfg_cap.compose_cursor,
                                &inj_cap,
                                &mut src_w,
                                &mut src_h,
                                max_w,
                                max_h,
                                &mut enc_w,
                                &mut enc_h,
                                &mut encoder,
                                target_fps,
                                bitrate_kbps,
                                &dev_id_cap,
                                &capturer,
                                &peer_vid,
                                &mut topology_seq,
                                &rt_handle,
                            );
                            notify_active_screen(&screen_cb_cap, &metrics, active_monitor);
                        }
                        CaptureControl::SwitchMonitor(idx) => {
                            if capturer.select_display(idx).is_ok() {
                                active_monitor = idx;
                                metrics = capturer.enumerate_displays();
                                sync_encoder_and_push_topology(
                                    &metrics,
                                    active_monitor,
                                    &mon_rect_cap,
                                    cfg_cap.compose_cursor,
                                    &inj_cap,
                                    &mut src_w,
                                    &mut src_h,
                                    max_w,
                                    max_h,
                                    &mut enc_w,
                                    &mut enc_h,
                                    &mut encoder,
                                    target_fps,
                                    bitrate_kbps,
                                    &dev_id_cap,
                                    &capturer,
                                    &peer_vid,
                                    &mut topology_seq,
                                    &rt_handle,
                                );
                                notify_active_screen(&screen_cb_cap, &metrics, active_monitor);
                                last_frame = None;
                                static_idr_needed = true;
                                encoder.force_keyframe();
                            }
                        }
                        CaptureControl::SwitchToDisplayName(gdi_name) => {
                            metrics = capturer.enumerate_displays();
                            if let Some(target_idx) = metrics
                                .displays
                                .iter()
                                .find(|d| d.device_name.eq_ignore_ascii_case(&gdi_name))
                                .map(|d| d.index)
                            {
                                if capturer.select_display(target_idx).is_ok() {
                                    active_monitor = target_idx;
                                }
                            }
                            sync_encoder_and_push_topology(
                                &metrics,
                                active_monitor,
                                &mon_rect_cap,
                                cfg_cap.compose_cursor,
                                &inj_cap,
                                &mut src_w,
                                &mut src_h,
                                max_w,
                                max_h,
                                &mut enc_w,
                                &mut enc_h,
                                &mut encoder,
                                target_fps,
                                bitrate_kbps,
                                &dev_id_cap,
                                &capturer,
                                &peer_vid,
                                &mut topology_seq,
                                &rt_handle,
                            );
                            notify_active_screen(&screen_cb_cap, &metrics, active_monitor);
                            last_frame = None;
                            static_idr_needed = true;
                            encoder.force_keyframe();
                        }
                        CaptureControl::QueryMonitorInfo(idx, reply_tx) => {
                            metrics = capturer.enumerate_displays();
                            let info = metrics
                                .displays
                                .iter()
                                .find(|d| d.index == idx)
                                .map(|d| (d.device_name.clone(), d.is_virtual));
                            let _ = reply_tx.send(info);
                        }
                        CaptureControl::ReconcileMonitorAfterRemoval { removed_index } => {
                            metrics = capturer.enumerate_displays();
                            if !metrics.displays.is_empty() {
                                let desired = if active_monitor == removed_index
                                    || active_monitor as usize >= metrics.displays.len()
                                {
                                    metrics.displays[0].index
                                } else if active_monitor > removed_index {
                                    active_monitor.saturating_sub(1)
                                } else {
                                    active_monitor
                                };
                                if capturer.select_display(desired).is_ok() {
                                    active_monitor = desired;
                                } else {
                                    let fallback = metrics.displays[0].index;
                                    if capturer.select_display(fallback).is_ok() {
                                        active_monitor = fallback;
                                    }
                                }
                            }
                            sync_encoder_and_push_topology(
                                &metrics,
                                active_monitor,
                                &mon_rect_cap,
                                cfg_cap.compose_cursor,
                                &inj_cap,
                                &mut src_w,
                                &mut src_h,
                                max_w,
                                max_h,
                                &mut enc_w,
                                &mut enc_h,
                                &mut encoder,
                                target_fps,
                                bitrate_kbps,
                                &dev_id_cap,
                                &capturer,
                                &peer_vid,
                                &mut topology_seq,
                                &rt_handle,
                            );
                            notify_active_screen(&screen_cb_cap, &metrics, active_monitor);
                            last_frame = None;
                            static_idr_needed = true;
                            encoder.force_keyframe();
                        }
                        CaptureControl::Reconfigure(cfg) => {
                            // cfg.target_fps == 0 表示客户端「跟随被控端帧率」，保留被控端自身配置/显示器刷新率不被覆盖
                            if cfg.target_fps > 0 {
                                // 客户端显式指定了高刷目标（如 120/144/240fps）时直接尊重，不再被旧版默认 max_fps=60 截断；
                                // 若主机编码器真实吞吐吃不消，由下方 encoder_fps_ceiling / QoS 自动向下限幅兜底。
                                requested_fps = cfg.target_fps.clamp(15, 240);
                            }
                            // 分辨率/帧率变更后按新参数重新评估编码器吞吐上限
                            fps_hw_cap = 240;
                            target_fps = requested_fps;
                            target_fps_cap.store(target_fps as u32, Ordering::Relaxed);
                            max_w = cfg.max_width.max(640);
                            max_h = cfg.max_height.max(360);
                            // 客户端滑块最高能给 35Mbps，照单全收会瞬间打爆上行：
                            // 实测直接丢 94% 的包（马赛克），紧接着码率被砸到 800（糊）。
                            // 这里按 agent.toml 的 max_bitrate_cap_kbps 做硬闸。
                            let br_cap = cfg_cap.max_bitrate_cap_kbps.clamp(500, 50_000);
                            bitrate_kbps = cfg.max_bitrate_kbps.clamp(500, br_cap);
                            bitrate_cap_ev.store(bitrate_kbps, Ordering::Relaxed);
                            let mut mode_notice: Option<(bool, String)> = None;

                            // 显式要求切显示模式，或者用户请求的高帧率高于当前屏幕刷新率时，
                            // 同步尝试提升显示器/虚拟屏刷新率（后者保持当前桌面分辨率不变，只升 Hz）。
                            metrics = capturer.enumerate_displays();
                            if let Some(active_mon) = metrics
                                .displays
                                .iter()
                                .find(|d| d.index == active_monitor)
                                .cloned()
                            {
                                let gdi_name = active_mon.device_name.clone();
                                let is_virt = active_mon.is_virtual;
                                let cur_mode = pc_capture::query_display_mode(&gdi_name);
                                let cur_hz = cur_mode.map(|(_, _, hz)| hz).unwrap_or(60);
                                active_display_hz = cur_hz;

                                if cfg.restore_display_mode {
                                    if let Some(pos) = saved_physical_modes
                                        .iter()
                                        .position(|(n, ..)| n == &gdi_name)
                                    {
                                        let (_, ow, oh, ohz) = saved_physical_modes.remove(pos);
                                        match pc_capture::set_display_resolution(
                                            &gdi_name, is_virt, ow, oh, ohz,
                                        ) {
                                            Ok((aw, ah, ahz)) => {
                                                info!(%gdi_name, aw, ah, ahz, "Restored original host display resolution");
                                                active_display_hz = ahz;
                                                let _ = capturer.select_display(active_monitor);
                                                metrics = capturer.enumerate_displays();
                                                if let Some(m) = metrics
                                                    .displays
                                                    .iter()
                                                    .find(|d| d.index == active_monitor)
                                                {
                                                    src_w = m.phys_width.max(2);
                                                    src_h = m.phys_height.max(2);
                                                } else {
                                                    src_w = aw.max(2);
                                                    src_h = ah.max(2);
                                                }
                                                inj_cap.update_topology(metrics.clone());
                                                notify_active_screen(
                                                    &screen_cb_cap,
                                                    &metrics,
                                                    active_monitor,
                                                );
                                                mode_notice = Some((
                                                    false,
                                                    format!("已恢复被控电脑原始分辨率 {}×{} @ {}Hz", aw, ah, ahz),
                                                ));
                                            }
                                            Err(err) => {
                                                warn!(%gdi_name, ow, oh, ohz, "Failed to restore display mode: {err}");
                                                mode_notice = Some((
                                                    false,
                                                    format!("恢复原始分辨率失败：{}", err),
                                                ));
                                            }
                                        }
                                    } else {
                                        mode_notice = Some((
                                            false,
                                            format!("被控电脑当前已是原始分辨率 {}×{}", src_w, src_h),
                                        ));
                                    }
                                } else {
                                    let want_hz_raise =
                                        !cfg.apply_display_mode && cur_hz < target_fps as u32;
                                    let (req_w, req_h) = if cfg.apply_display_mode {
                                        (
                                            cfg.display_width.unwrap_or(max_w),
                                            cfg.display_height.unwrap_or(max_h),
                                        )
                                    } else {
                                        cur_mode
                                            .map(|(cw, ch, _)| (cw, ch))
                                            .unwrap_or((src_w, src_h))
                                    };
                                    let already_meets_phys = !is_virt
                                        && cur_mode.is_some_and(|(cw, ch, chz)| {
                                            cw == req_w && ch == req_h && chz >= target_fps as u32
                                        });
                                    if (cfg.apply_display_mode || want_hz_raise) && !already_meets_phys {
                                        // 物理显示器只升不降（例如本机是 210Hz 而推流要 120fps/60fps，保持 210Hz 不把电脑屏幕锁死）
                                        let display_fps = if is_virt {
                                            target_fps as u32
                                        } else {
                                            (target_fps as u32).max(cur_hz)
                                        };
                                        if !is_virt
                                            && !saved_physical_modes
                                                .iter()
                                                .any(|(n, ..)| n == &gdi_name)
                                        {
                                            if let Some((ow, oh, ohz)) = cur_mode {
                                                saved_physical_modes.push((gdi_name.clone(), ow, oh, ohz));
                                            }
                                        }
                                        match pc_capture::set_display_resolution(
                                            &gdi_name,
                                            is_virt,
                                            req_w,
                                            req_h,
                                            display_fps,
                                        ) {
                                            Ok((aw, ah, ahz)) => {
                                                info!(
                                                    %gdi_name,
                                                    is_virt,
                                                    aw,
                                                    ah,
                                                    ahz,
                                                    want_hz_raise,
                                                    "Applied requested display resolution/refresh rate"
                                                );
                                                active_display_hz = ahz;
                                                if aw != src_w || ah != src_h || ahz != cur_hz {
                                                    let _ = capturer.select_display(active_monitor);
                                                    metrics = capturer.enumerate_displays();
                                                    if let Some(m) = metrics
                                                        .displays
                                                        .iter()
                                                        .find(|d| d.index == active_monitor)
                                                    {
                                                        src_w = m.phys_width.max(2);
                                                        src_h = m.phys_height.max(2);
                                                    } else {
                                                        src_w = aw.max(2);
                                                        src_h = ah.max(2);
                                                    }
                                                    inj_cap.update_topology(metrics.clone());
                                                    notify_active_screen(
                                                        &screen_cb_cap,
                                                        &metrics,
                                                        active_monitor,
                                                    );
                                                }
                                                if cfg.apply_display_mode {
                                                    mode_notice = Some((
                                                        false,
                                                        format!(
                                                            "被控电脑分辨率已切换为 {}×{} @ {}Hz",
                                                            aw, ah, ahz
                                                        ),
                                                    ));
                                                } else if ahz < target_fps as u32 {
                                                    mode_notice = Some((
                                                        false,
                                                        format!(
                                                            "当前显示器最高 {} Hz（已设流上限 {} FPS），更高帧率需高刷屏或虚拟屏",
                                                            ahz, target_fps
                                                        ),
                                                    ));
                                                }
                                            }
                                            Err(err) => {
                                                warn!(%gdi_name, is_virt, req_w, req_h, target_fps, "Display mode change skipped ({err}); using stream scaling");
                                                if cfg.apply_display_mode {
                                                    mode_notice = Some((
                                                        false,
                                                        format!(
                                                            "被控端显示器不支持 {}×{}（当前 {}×{}）；如需任意分辨率请切至虚拟屏",
                                                            req_w, req_h, src_w, src_h
                                                        ),
                                                    ));
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            quality_ctrl.set_manual_target(bitrate_kbps, target_fps, max_w, max_h);
                            enc_latency.clear();
                            cap_latency.clear();
                            let (nw, nh) = fit_resolution(src_w, src_h, max_w, max_h);
                            enc_w = nw;
                            enc_h = nh;
                            if let Err(err) = encoder.reconfigure_with_source(
                                src_w,
                                src_h,
                                EncoderConfig {
                                    width: nw,
                                    height: nh,
                                    fps: target_fps,
                                    bitrate_kbps,
                                },
                            ) {
                                warn!(nw, nh, target_fps, "encoder reconfigure_with_source failed: {err}");
                            }
                            last_frame = None;
                            static_idr_needed = true;
                            encoder.force_keyframe();
                            let dto = metrics.to_topology_dto(active_monitor, enc_w, enc_h);
                            let p = peer_vid.clone();
                            let seq1 = topology_seq;
                            topology_seq += 1;
                            let notice_seq = topology_seq;
                            if mode_notice.is_some() {
                                topology_seq += 1;
                            }
                            rt_handle.spawn(async move {
                                let _ = p.send_control_json("display_topology", seq1, &dto).await;
                                if let Some((ok, msg)) = mode_notice {
                                    let _ = p
                                        .send_control_json(
                                            "virtual_display_notice",
                                            notice_seq,
                                            &json!({ "ok": ok, "message": msg }),
                                        )
                                        .await;
                                }
                            });
                        }
                    }
                }

                let frame_budget = Duration::from_micros(1_000_000 / (target_fps.max(1) as u64));
                let acq_timeout = if static_streak >= 30 {
                    Duration::from_millis(16)
                } else {
                    frame_budget.clamp(Duration::from_millis(2), Duration::from_millis(16))
                };
                let loop_start = Instant::now();
                let mut produced_frame = false;

                let cap_t0 = Instant::now();
                match capturer.acquire_frame(acq_timeout) {
                    Ok(frame) => {
                        desktop_locked_streak = 0;
                        sent_locked_service_notice = false;
                        produced_frame = true;
                        if frame.backend != prev_cap_backend {
                            prev_cap_backend = frame.backend;
                            cap_latency.clear();
                            enc_latency.clear();
                        }
                        cap_latency.record_duration(cap_t0.elapsed());
                        // 恒定节拍模式下不跳帧：内容不变也照发，换取接收端帧间隔稳定。
                        let skip_static = !constant_cadence
                            && !static_idr_needed
                            && !idr_deferred
                            && match &frame.payload {
                                CapturedFramePayload::Cpu(cpu) => {
                                    let h = fnv_strided_hash(&cpu.bgra);
                                    if last_cpu_hash == Some(h) {
                                        static_streak = static_streak.saturating_add(1);
                                        static_streak > 15 && (static_streak % 8) != 0
                                    } else {
                                        last_cpu_hash = Some(h);
                                        static_streak = 0;
                                        false
                                    }
                                }
                                CapturedFramePayload::Gpu(_) => {
                                    static_streak = 0;
                                    false
                                }
                            };
                        let backpressured = !encoder_has_pending_idr_hint(&q_cap)
                            && q_cap.lock().len() >= 2;
                        if !skip_static && !backpressured {
                            encode_and_enqueue_frame(
                                &mut encoder,
                                &frame,
                                &q_cap,
                                &notify_cap,
                                VID_QUEUE_CAP,
                                &mut enc_latency,
                                &mut last_idr_at,
                                &mut idr_deferred,
                                &mut static_idr_needed,
                                &mut last_packet_sent_at,
                                frame_budget,
                            );
                        }
                        last_frame = Some(frame);
                    }
                    Err(CaptureError::Timeout) => {
                        static_streak = static_streak.saturating_add(1);
                        if idr_deferred && last_idr_at.elapsed() >= Duration::from_millis(250) {
                            idr_deferred = false;
                            last_idr_at = Instant::now();
                            encoder.force_keyframe();
                            static_idr_needed = true;
                        }
                        // Re-encode the last captured frame when a client keyframe/first-frame request
                        // arrives while the desktop is completely idle (DXGI timeout).
                        if static_idr_needed
                            && last_static_idr_attempt.elapsed() >= Duration::from_millis(30)
                        {
                            if let Some(cached) = last_frame.as_mut() {
                                if cached.width == src_w && cached.height == src_h {
                                    last_static_idr_attempt = Instant::now();
                                    cached.timestamp_us = cached.timestamp_us.saturating_add(
                                        frame_budget.as_micros().max(16_000) as u64,
                                    );
                                    encoder.force_keyframe();
                                    encode_and_enqueue_frame(
                                        &mut encoder,
                                        cached,
                                        &q_cap,
                                        &notify_cap,
                                        VID_QUEUE_CAP,
                                        &mut enc_latency,
                                        &mut last_idr_at,
                                        &mut idr_deferred,
                                        &mut static_idr_needed,
                                        &mut last_packet_sent_at,
                                        frame_budget,
                                    );
                                }
                            }
                        }
                        // 恒定节拍（A/B 开关）：桌面完全静止时 DXGI 只超时不产新帧，
                        // 发送端帧间隔会从 16ms 直接断档到几百毫秒。重编上一帧把节拍填满，
                        // 让接收端 jitter 估计器看到的是稳定的 1/fps 间隔，而不是"动一下、停一会"。
                        // 不强制 IDR：重复帧走 P 帧即可，避免把 GOP 拉回 2s。
                        if constant_cadence && !encoder_has_pending_idr_hint(&q_cap) {
                            let due = last_packet_sent_at
                                .map(|t| t.elapsed() >= frame_budget)
                                .unwrap_or(true);
                            // 先取出长度：guard 若留在 if 条件里会活到整个 if 块结束，
                            // 和下面 encode_and_enqueue_frame 内部的加锁撞成死锁。
                            let queue_len = q_cap.lock().len();
                            if due && queue_len < 2 {
                                let delta_us = last_packet_sent_at
                                    .map(|t| t.elapsed().as_micros() as u64)
                                    .unwrap_or(frame_budget.as_micros() as u64)
                                    .max(1_000);
                                if let Some(cached) = last_frame.as_mut() {
                                    if cached.width == src_w && cached.height == src_h {
                                        cached.timestamp_us =
                                            cached.timestamp_us.saturating_add(delta_us);
                                        encode_and_enqueue_frame(
                                            &mut encoder,
                                            cached,
                                            &q_cap,
                                            &notify_cap,
                                            VID_QUEUE_CAP,
                                            &mut enc_latency,
                                            &mut last_idr_at,
                                            &mut idr_deferred,
                                            &mut static_idr_needed,
                                            &mut last_packet_sent_at,
                                            frame_budget,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        warn!("capture error ({err}); waiting before retry");
                        if matches!(err, CaptureError::DesktopLocked) {
                            desktop_locked_streak = desktop_locked_streak.saturating_add(1);
                            if desktop_locked_streak >= 15 && !sent_locked_service_notice {
                                sent_locked_service_notice = true;
                                let pipe_ok =
                                    pc_core::secure_desktop::win32::is_secure_desktop_pipe_available();
                                let detail = capturer.last_secure_error().unwrap_or("");
                                let msg = if !pipe_ok {
                                    "被控电脑已锁屏，请在该电脑安装最新版并启动 P2PRemotePCService 系统服务以采集锁屏画面".to_string()
                                } else if detail.is_empty() {
                                    "被控电脑锁屏采集返回 DesktopLocked（请查看被控端 pc-desktop-helper.log）".to_string()
                                } else {
                                    format!("被控电脑锁屏采集失败: {detail}")
                                };
                                let p = peer_vid.clone();
                                let seq = topology_seq;
                                topology_seq += 1;
                                rt_handle.spawn(async move {
                                    let _ = p
                                        .send_control_json(
                                            "virtual_display_notice",
                                            seq,
                                            &json!({ "ok": false, "message": msg }),
                                        )
                                        .await;
                                });
                            }
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }

                if last_perf_log.elapsed() >= Duration::from_secs(5) {
                    last_perf_log = Instant::now();
                    let cur_cap_backend = capturer.backend();
                    if cur_cap_backend != prev_cap_backend {
                        prev_cap_backend = cur_cap_backend;
                        cap_latency.clear();
                        enc_latency.clear();
                    }
                    let cs = cap_latency.summary();
                    let es = enc_latency.summary();
                    let rtt = rtt_cap.load(Ordering::Relaxed);
                    let rtt_peak = rtt_peak_log.swap(0, Ordering::Relaxed);
                    let loss_pct = loss_cap.load(Ordering::Relaxed) as f32 / 100.0;
                    let eff_backend = if cur_cap_backend == CaptureBackendKind::GdiBitBlt {
                        "GDI_SW_H264"
                    } else {
                        encoder.backend().as_str()
                    };
                    // 尖峰取证：RTT 明显高出基线时单独打一条 WARN，带上当时的全部上下文，
                    // 这样下次再出现 200ms 就能直接判断是网络、编码还是关键帧引起的。
                    let baseline = quality_ctrl.baseline_rtt_ms();
                    let queue_now = quality_ctrl.queue_delay_ms();
                    if rtt_peak >= 120 && (rtt_peak as f32) > baseline + 70.0 {
                        warn!(
                            rtt_peak_ms = rtt_peak,
                            rtt_ms = rtt,
                            baseline_rtt_ms = baseline,
                            queue_delay_ms = queue_now,
                            loss_pct = loss_pct,
                            bitrate_kbps = bitrate_kbps,
                            target_fps = target_fps,
                            enc_w = enc_w,
                            enc_h = enc_h,
                            enc_p95_ms = es.p95_ms,
                            cap_p95_ms = cs.p95_ms,
                            client_decode_fps = dec_fps_cap_log.load(Ordering::Relaxed) as f32 / 10.0,
                            since_idr_ms = last_idr_at.elapsed().as_millis() as u64,
                            "延迟尖峰"
                        );
                    }
                    info!(
                        cap_p50_ms = cs.p50_ms,
                        cap_p95_ms = cs.p95_ms,
                        enc_p50_ms = es.p50_ms,
                        enc_p95_ms = es.p95_ms,
                        target_fps = target_fps,
                        enc_w = enc_w,
                        enc_h = enc_h,
                        bitrate_kbps = bitrate_kbps,
                        rtt_ms = rtt,
                        rtt_peak_ms = rtt_peak,
                        queue_delay_ms = quality_ctrl.queue_delay_ms(),
                        baseline_rtt_ms = quality_ctrl.baseline_rtt_ms(),
                        loss_pct = loss_pct,
                        client_decode_fps = dec_fps_cap_log.load(Ordering::Relaxed) as f32 / 10.0,
                        client_jb_delay_ms = jb_log.load(Ordering::Relaxed),
                        client_decode_ms = dec_ms_log.load(Ordering::Relaxed),
                        client_frames_dropped = drop_log.load(Ordering::Relaxed),
                        client_jitter_ms = jitter_log.load(Ordering::Relaxed),
                        client_frames_emitted = emitted_log.load(Ordering::Relaxed),
                        client_frames_decoded = decoded_log.load(Ordering::Relaxed),
                        client_jb_target_ms = jb_target_log.load(Ordering::Relaxed),
                        client_jb_min_ms = jb_min_log.load(Ordering::Relaxed),
                        client_jb_flush = jb_flush_log.load(Ordering::Relaxed),
                        backend = eff_backend,
                        "pipeline latency percentiles"
                    );

                    // 编码器吞吐保护：仅在编码 p50 耗时本身明显超出帧预算时下调，
                    // 避免硬件异步编码器（NVENC/AMF/QSV）偶发唤醒延迟把 120/144fps 误杀回 60fps。
                    if cur_cap_backend != CaptureBackendKind::GdiBitBlt && es.p50_ms > 0.0 {
                        let steady_enc_ms = es.p50_ms.max(es.p95_ms * 0.55);
                        let ceiling = encoder_fps_ceiling(steady_enc_ms, fps_hw_cap);
                        if ceiling != fps_hw_cap {
                            let prev_cap = fps_hw_cap;
                            fps_hw_cap = ceiling;
                            let applied = requested_fps.min(fps_hw_cap);
                            if applied != target_fps {
                                target_fps = applied;
                                target_fps_cap.store(target_fps as u32, Ordering::Relaxed);
                                if let Err(err) = encoder.reconfigure_with_source(
                                    src_w,
                                    src_h,
                                    EncoderConfig {
                                        width: enc_w,
                                        height: enc_h,
                                        fps: target_fps,
                                        bitrate_kbps,
                                    },
                                ) {
                                    warn!(target_fps, "encoder fps-cap reconfigure failed: {err}");
                                }
                                encoder.force_keyframe();
                                warn!(
                                    target_fps,
                                    requested_fps,
                                    enc_p95_ms = es.p95_ms,
                                    prev_cap,
                                    "编码耗时超出帧预算，已按编码器吞吐下调目标帧率"
                                );
                            }
                        }
                    }
                }

                if last_qos_eval.elapsed() >= Duration::from_millis(500) {
                    last_qos_eval = Instant::now();
                    let cur_cap_backend = capturer.backend();
                    let es = enc_latency.summary();
                    let rtt = rtt_cap.load(Ordering::Relaxed);
                    let loss_pct = loss_cap.load(Ordering::Relaxed) as f32 / 100.0;
                    // Only adjust quality based on steady-state DXGI hardware metrics, not transient GDI fallbacks.
                    let eval_enc_p95 = if cur_cap_backend == CaptureBackendKind::GdiBitBlt {
                        0.0
                    } else {
                        es.p95_ms
                    };
                    quality_ctrl.set_lan_mode(peer_vid.is_lan_direct());
                    let decision = quality_ctrl.evaluate(rtt, loss_pct, eval_enc_p95);
                    if decision.changed {
                        target_fps = decision.target_fps.min(requested_fps).min(fps_hw_cap);
                        target_fps_cap.store(target_fps as u32, Ordering::Relaxed);
                        bitrate_kbps = decision.bitrate_kbps;
                        bitrate_cap_ev.store(bitrate_kbps, Ordering::Relaxed);
                        let (nw, nh) = fit_resolution(src_w, src_h, decision.max_width, decision.max_height);
                        let size_changed = nw != enc_w || nh != enc_h;
                        enc_w = nw;
                        enc_h = nh;
                        let _ = encoder.reconfigure(EncoderConfig {
                            width: nw,
                            height: nh,
                            fps: target_fps,
                            bitrate_kbps,
                        });
                        // 只有分辨率变了才强制关键帧：改码率/帧率时 MF 走的是 SetValue 快路径，
                        // 不重建编码器也不需要 IDR。之前每次都 force_keyframe，配合画质抖动
                        // 等于每 1~2 秒灌一个 140KB 的 IDR，画面每两秒卡一次。
                        if size_changed {
                            encoder.force_keyframe();
                        }
                        info!(
                            bitrate_kbps,
                            target_fps,
                            enc_w,
                            enc_h,
                            rtt_ms = rtt,
                            queue_delay_ms = quality_ctrl.queue_delay_ms(),
                            baseline_rtt_ms = quality_ctrl.baseline_rtt_ms(),
                            loss_pct,
                            "画质档位已调整（按排队延迟判拥塞）"
                        );
                    }
                }

                // DXGI Desktop Duplication 本身由 Windows DWM 按显示器硬件刷新率节拍出帧：
                // 当目标帧率 >= 当前显示器刷新率（例如 120Hz 屏跑 120fps）时，不再额外 spin-sleep，
                // 避免与 DWM vsync 产生拍频错位导致 120fps 被腰斩为 60fps！
                let dxgi_vsync_paced = capturer.backend() != CaptureBackendKind::GdiBitBlt
                    && (target_fps as u32) >= active_display_hz.max(30);
                if produced_frame && !dxgi_vsync_paced {
                    let elapsed = loop_start.elapsed();
                    if elapsed < frame_budget {
                        let remaining = frame_budget - elapsed;
                        if target_fps >= 60 {
                            if remaining > Duration::from_millis(2) {
                                std::thread::sleep(remaining - Duration::from_millis(1));
                            }
                            while loop_start.elapsed() < frame_budget {
                                std::hint::spin_loop();
                            }
                        } else {
                            std::thread::sleep(remaining);
                        }
                    }
                }
            }

            unsafe {
                SetThreadExecutionState(ES_CONTINUOUS);
            }
            for (gdi_name, orig_w, orig_h, orig_hz) in saved_physical_modes {
                let _ = pc_capture::set_display_resolution(&gdi_name, false, orig_w, orig_h, orig_hz);
            }
            info!("Capture/encode loop exited");
        })
        .expect("spawn capture thread");

    // Bidirectional clipboard sync worker
    let clipboard = Arc::new(ClipboardSync::new());
    if agent_cfg.enable_clipboard_sync {
        let clip_poll = clipboard.clone();
        let peer_clip = peer.clone();
        tokio::spawn(async move {
            let mut seq = 10_000u64;
            let mut ticker = tokio::time::interval(Duration::from_millis(400));
            while !stop_clip.load(Ordering::Relaxed) {
                ticker.tick().await;
                if !dc_open_clip.load(Ordering::Relaxed) {
                    continue;
                }
                if let Some((text, hash)) = clip_poll.poll_local_change() {
                    let payload = json!({
                        "mime": "TEXT_PLAIN",
                        "utf8_text": text,
                        "hash_sha256": hash,
                    });
                    seq += 1;
                    let _ = peer_clip.send_control_json("clipboard_sync", seq, &payload).await;
                }
            }
        });
    }

    // DataChannel input, clipboard, and power command event loop
    let allow_power = agent_cfg.allow_power_commands;
    let peer_pong = peer.clone();
    tokio::spawn(async move {
        let mut pong_seq = 50_000u64;
        let mut vigem_pad: Option<VigemXboxController> = None;
        let mut vigem_failed_in_session = false;
        while let Some(ev) = peer_events.recv().await {
            if stop_inp.load(Ordering::Relaxed) {
                break;
            }
            match ev {
                PeerSessionEvent::DataChannelReady => {
                    dc_open_flag.store(true, Ordering::Relaxed);
                    let _ = cmd_tx.send(CaptureControl::SendTopology);
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                    let peer_status = peer_pong.clone();
                    tokio::spawn(async move {
                        if let Ok(avail) = tokio::task::spawn_blocking(probe_vigem_availability).await {
                            let _ = peer_status
                                .send_control_json(
                                    "gamepad_status",
                                    50_001,
                                    &json!({
                                        "available": avail.available,
                                        "backend": avail.backend,
                                        "message": avail.message,
                                    }),
                                )
                                .await;
                        }
                    });
                }
                PeerSessionEvent::DataChannelClosed => {
                    dc_open_flag.store(false, Ordering::Relaxed);
                    warn!("DataChannel closed; releasing all held modifier keys");
                    injector.release_all_modifiers();
                    vigem_pad = None;
                    vigem_failed_in_session = false;
                }
                PeerSessionEvent::KeyframeRequested => {
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                }
                PeerSessionEvent::UdpVideoProbe => {
                    if !agent_cfg.udp_video {
                        // 总开关关闭：明确回 ok=false，避免客户端把渲染面切到 UDP Surface 后黑屏。
                        info!("udp video probe rejected (udp_video = false in agent.toml)");
                        let peer_offer = peer_pong.clone();
                        tokio::spawn(async move {
                            let payload = json!({ "ok": false, "reason": "disabled" });
                            let _ = peer_offer
                                .send_control_json("udp_video_offer", 51_000, &payload)
                                .await;
                        });
                        continue;
                    }
                    let cell = udp_video_cell.clone();
                    let peer_offer = peer_pong.clone();
                    let tx_idr = cmd_tx.clone();
                    let port = udp_video_port;
                    tokio::spawn(async move {
                        let existing = { cell.lock().clone() };
                        let server = match existing {
                            Some(s) => Some(s),
                            None => match crate::udp_video::UdpVideoServer::start(port, tx_idr).await
                            {
                                Ok(s) => {
                                    *cell.lock() = Some(s.clone());
                                    Some(s)
                                }
                                Err(err) => {
                                    warn!("udp video channel bind {port} failed: {err}");
                                    None
                                }
                            },
                        };
                        let payload = match server {
                            Some(s) => {
                                let v4 = crate::udp_video::local_lan_ip().map(|ip| ip.to_string());
                                let v6 = s
                                    .addr_v6
                                    .map(|ip| ip.to_string())
                                    .or_else(|| crate::udp_video::local_ipv6().map(|ip| ip.to_string()));
                                // 客户端按顺序试，谁先回 HELLO_ACK 用谁：
                                // 局域网走 IPv4，公网优先 IPv6（没有 NAT，不需要 STUN）。
                                let mut candidates = Vec::new();
                                if let Some(ref ip) = v4 {
                                    candidates.push(json!({ "addr": ip, "port": s.port }));
                                }
                                if let (Some(ip), Some(p)) = (v6.as_ref(), s.port_v6) {
                                    candidates.push(json!({ "addr": ip, "port": p }));
                                }
                                json!({
                                    "ok": true,
                                    "port": s.port,
                                    "port_v6": s.port_v6,
                                    "token": s.token_hex(),
                                    "addr": v4,
                                    "addr_v6": v6,
                                    "candidates": candidates,
                                    "proto": 1,
                                })
                            }
                            None => json!({ "ok": false }),
                        };
                        match peer_offer
                            .send_control_json("udp_video_offer", 51_000, &payload)
                            .await
                        {
                            Ok(()) => info!("udp video offer sent: {payload}"),
                            Err(err) => warn!("udp video offer send failed: {err}"),
                        }
                    });
                }
                PeerSessionEvent::UdpVideoPunch { addr, port } => {
                    // 公网场景：先由本端出站打洞，否则对端的 HELLO 会被光猫的
                    // 有状态 IPv6 防火墙当成"新入站流"丢掉。
                    let cell = udp_video_cell.clone();
                    tokio::spawn(async move {
                        let server = { cell.lock().clone() };
                        let Some(server) = server else {
                            tracing::debug!("udp video punch ignored: channel not started yet");
                            return;
                        };
                        let target: Option<std::net::SocketAddr> =
                            match addr.parse::<std::net::Ipv6Addr>() {
                                Ok(v6) => Some(std::net::SocketAddr::V6(
                                    std::net::SocketAddrV6::new(v6, port, 0, 0),
                                )),
                                Err(_) => addr.parse::<std::net::Ipv4Addr>().ok().map(|v4| {
                                    std::net::SocketAddr::V4(std::net::SocketAddrV4::new(v4, port))
                                }),
                            };
                        let Some(target) = target else {
                            warn!(%addr, "udp video punch target unparsable");
                            return;
                        };
                        server.punch_to(target).await;
                    });
                }
                PeerSessionEvent::UdpVideoOff => {
                    let old = { udp_video_cell.lock().take() };
                    if old.is_some() {
                        info!("udp video channel closed by client");
                    }
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                }
                PeerSessionEvent::ForceH264Codec => {
                    let _ = cmd_tx.send(CaptureControl::ForceSoftwareH264);
                }
                PeerSessionEvent::SwitchMonitor(idx) => {
                    let _ = cmd_tx.send(CaptureControl::SwitchMonitor(idx));
                }
                PeerSessionEvent::CreateVirtualDisplay {
                    width,
                    height,
                    fps,
                    auto_switch,
                } => {
                    let tx_cap = cmd_tx.clone();
                    let peer_notice = peer_pong.clone();
                    let cb_vdd = on_vdd_changed.clone();
                    tokio::spawn(async move {
                        let res = tokio::task::spawn_blocking(move || {
                            pc_capture::vdd::create_virtual_display(width, height, fps)
                        })
                        .await;
                        match res {
                            Ok(Ok((snap, created_name))) => {
                                if auto_switch {
                                    if let Some(name) = created_name {
                                        let _ = tx_cap.send(CaptureControl::SwitchToDisplayName(name));
                                    } else {
                                        let _ = tx_cap.send(CaptureControl::SendTopology);
                                    }
                                } else {
                                    let _ = tx_cap.send(CaptureControl::SendTopology);
                                }
                                let msg = format!(
                                    "已新建虚拟屏 #{} ({}×{} @ {}Hz)",
                                    snap.virtual_display_count, width, height, fps
                                );
                                let _ = peer_notice
                                    .send_control_json(
                                        "virtual_display_notice",
                                        9001,
                                        &json!({ "ok": true, "message": msg }),
                                    )
                                    .await;
                                if let Some(cb) = cb_vdd {
                                    cb();
                                }
                            }
                            Ok(Err(e)) => {
                                let _ = peer_notice
                                    .send_control_json(
                                        "virtual_display_notice",
                                        9002,
                                        &json!({ "ok": false, "message": e.to_string() }),
                                    )
                                    .await;
                            }
                            Err(e) => {
                                let _ = peer_notice
                                    .send_control_json(
                                        "virtual_display_notice",
                                        9002,
                                        &json!({ "ok": false, "message": e.to_string() }),
                                    )
                                    .await;
                            }
                        }
                    });
                }
                PeerSessionEvent::RemoveVirtualDisplay { monitor_index } => {
                    let tx_cap = cmd_tx.clone();
                    let peer_notice = peer_pong.clone();
                    let cb_vdd = on_vdd_changed.clone();
                    tokio::spawn(async move {
                        let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
                        let _ = tx_cap.send(CaptureControl::QueryMonitorInfo(monitor_index, reply_tx));
                        let info = reply_rx.await.ok().flatten();
                        match info {
                            Some((_, false)) => {
                                let _ = peer_notice
                                    .send_control_json(
                                        "virtual_display_notice",
                                        9003,
                                        &json!({ "ok": false, "message": "物理显示器不支持移除，仅可移除虚拟屏" }),
                                    )
                                    .await;
                            }
                            _ => {
                                let target_name = info.map(|(n, _)| n);
                                let res = tokio::task::spawn_blocking(move || {
                                    pc_capture::vdd::remove_virtual_display(target_name.as_deref())
                                })
                                .await;
                                match res {
                                    Ok(Ok(snap)) => {
                                        let _ = tx_cap.send(
                                            CaptureControl::ReconcileMonitorAfterRemoval {
                                                removed_index: monitor_index,
                                            },
                                        );
                                        let msg = format!(
                                            "已移除虚拟屏（当前剩余 {} 块）",
                                            snap.virtual_display_count
                                        );
                                        let _ = peer_notice
                                            .send_control_json(
                                                "virtual_display_notice",
                                                9004,
                                                &json!({ "ok": true, "message": msg }),
                                            )
                                            .await;
                                        if let Some(cb) = cb_vdd {
                                            cb();
                                        }
                                    }
                                    Ok(Err(e)) => {
                                        let _ = peer_notice
                                            .send_control_json(
                                                "virtual_display_notice",
                                                9005,
                                                &json!({ "ok": false, "message": e.to_string() }),
                                            )
                                            .await;
                                    }
                                    Err(e) => {
                                        let _ = peer_notice
                                            .send_control_json(
                                                "virtual_display_notice",
                                                9005,
                                                &json!({ "ok": false, "message": e.to_string() }),
                                            )
                                            .await;
                                    }
                                }
                            }
                        }
                    });
                }
                PeerSessionEvent::StreamConfigChanged(cfg) => {
                    let _ = cmd_tx.send(CaptureControl::Reconfigure(cfg));
                }
                PeerSessionEvent::PointerInput(ptr) => {
                    if let Err(err) = injector.inject_pointer(&ptr) {
                        warn!("inject_pointer failed: {err}");
                    }
                }
                PeerSessionEvent::GamepadEnable(enabled) => {
                    if !enabled {
                        vigem_pad = None;
                        vigem_failed_in_session = false;
                    } else if vigem_pad.is_none() {
                        vigem_failed_in_session = false;
                        ensure_vigem_plugged(
                            &mut vigem_pad,
                            &mut vigem_failed_in_session,
                            &peer_pong,
                        )
                        .await;
                    }
                }
                PeerSessionEvent::GamepadInput(gf) => {
                    if vigem_pad.is_none() && !vigem_failed_in_session {
                        ensure_vigem_plugged(
                            &mut vigem_pad,
                            &mut vigem_failed_in_session,
                            &peer_pong,
                        )
                        .await;
                    }
                    if let Some(ctrl) = vigem_pad.as_ref() {
                        if let Err(err) = ctrl.submit_frame(&gf) {
                            warn!("ViGEmBus submit_frame failed: {err}");
                        }
                    }
                }
                PeerSessionEvent::KeyInput(key) => {
                    if let Err(err) = injector.inject_key(&key) {
                        warn!("inject_key failed: {err}");
                    }
                }
                PeerSessionEvent::TextInput(txt) => {
                    if let Err(err) = injector.inject_text(&txt) {
                        warn!("inject_text failed: {err}");
                    }
                }
                PeerSessionEvent::ShortcutPreset(preset) => {
                    if let Err(err) = injector.inject_shortcut(&preset) {
                        warn!("inject_shortcut failed: {err}");
                    }
                }
                PeerSessionEvent::PowerCommand { action, force } => {
                    match PowerActionKind::parse(&action) {
                        Some(kind) => {
                            // Never allow remote peer to unilaterally force-kill hanging local apps
                            let safe_force = false;
                            info!(?kind, requested_force = force, safe_force, "Audited remote power command");
                            if let Err(err) = execute_power_action(kind, safe_force, allow_power) {
                                warn!("Power command rejected/failed: {err}");
                            }
                        }
                        None => warn!(%action, "Unknown power action ignored"),
                    }
                }
                PeerSessionEvent::RemoteClipboard {
                    utf8_text,
                    hash_sha256,
                } => {
                    if let Err(err) = clipboard.apply_remote_text(&utf8_text, &hash_sha256) {
                        warn!("apply_remote_text failed: {err}");
                    }
                }
                PeerSessionEvent::PingRtt { client_ts_ms } => {
                    pong_seq += 1;
                    let payload = json!({
                        "client_ts_ms": client_ts_ms,
                        "capture_fps": real_target_fps.load(Ordering::Relaxed) as f32,
                        "encode_ms": 0.0,
                        "encoder_type": if agent_cfg.prefer_nvenc_h265 { "NVENC_H265" } else { "SW_H264" },
                    });
                    let _ = peer_pong.send_control_json("pong_rtt", pong_seq, &payload).await;
                }
                PeerSessionEvent::Closed(reason) => {
                    info!(%reason, "PeerSession closed");
                    dc_open_flag.store(false, Ordering::Relaxed);
                    injector.release_all_modifiers();
                    drop(vigem_pad);
                    stop_inp.store(true, Ordering::SeqCst);
                    break;
                }
                PeerSessionEvent::ClientStats(stats) => {
                    real_rtt_ms.store(stats.rtt_ms.max(1), Ordering::Relaxed);
                    rtt_peak_cap.fetch_max(stats.rtt_ms.max(1), Ordering::Relaxed);
                    jb_cap.store(stats.jb_delay_ms, Ordering::Relaxed);
                    dec_ms_cap.store(stats.decode_ms, Ordering::Relaxed);
                    drop_cap.store(stats.frames_dropped, Ordering::Relaxed);
                    jitter_cap.store(stats.jitter_ms, Ordering::Relaxed);
                    emitted_cap.store(stats.frames_emitted, Ordering::Relaxed);
                    decoded_cap.store(stats.frames_decoded, Ordering::Relaxed);
                    jb_target_cap.store(stats.jb_target_ms, Ordering::Relaxed);
                    jb_min_cap.store(stats.jb_min_ms, Ordering::Relaxed);
                    jb_flush_cap.store(stats.jb_flush, Ordering::Relaxed);
                    let scaled_loss = (stats.loss_pct.clamp(0.0, 100.0) * 100.0).round() as u32;
                    real_loss_x100.store(scaled_loss, Ordering::Relaxed);
                    if stats.decode_fps > 0.0 {
                        dec_fps_cap.store((stats.decode_fps * 10.0).round() as u32, Ordering::Relaxed);
                    }
                    if stats.rtt_ms > 0 && stats.rtt_ms <= 8 && stats.loss_pct < 0.2 {
                        peer_pong.set_lan_direct(true);
                    } else if stats.rtt_ms >= 18 {
                        // 5G/公网/WireGuard 隧道 RTT 通常 25~60ms，解除 LAN 锁以允许拥塞控制按需降码率
                        peer_pong.set_lan_direct(false);
                    }
                    // 播放延迟现在是固定值（agent.toml 的 playout_delay_ms），
                    // 不再根据解码帧率来回切换缓冲模式——那种切换本身就会让延迟忽高忽低。
                }
                PeerSessionEvent::LinkStateChanged(_) => {
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                }
            }
        }
    });

    ActiveStreamHandle {
        stop_flag,
        cmd_tx: cmd_tx_handle,
        vid_notify: notify_handle,
    }
}

pub(crate) enum CaptureControl {
    ForceKeyframe,
    ForceSoftwareH264,
    SendTopology,
    SwitchMonitor(u8),
    SwitchToDisplayName(String),
    QueryMonitorInfo(u8, tokio::sync::oneshot::Sender<Option<(String, bool)>>),
    ReconcileMonitorAfterRemoval { removed_index: u8 },
    Reconfigure(StreamConfigData),
}

async fn ensure_vigem_plugged(
    slot: &mut Option<VigemXboxController>,
    failed_flag: &mut bool,
    peer: &Arc<RtcPeerSession>,
) {
    match try_spawn_vigem_with_rumble(peer.clone()).await {
        Ok(ctrl) => {
            *slot = Some(ctrl);
            let _ = peer
                .send_control_json(
                    "gamepad_status",
                    50_002,
                    &json!({
                        "available": true,
                        "backend": "ViGEmBus",
                        "message": "Xbox 360 虚拟手柄已接入",
                    }),
                )
                .await;
        }
        Err(err) => {
            *failed_flag = true;
            warn!("ViGEmBus plug-in failed: {err}");
            let _ = peer
                .send_control_json(
                    "gamepad_status",
                    50_002,
                    &json!({
                        "available": false,
                        "backend": "Unavailable",
                        "message": err,
                    }),
                )
                .await;
        }
    }
}

async fn try_spawn_vigem_with_rumble(
    peer: Arc<RtcPeerSession>,
) -> Result<VigemXboxController, String> {
    let (std_tx, std_rx) = std::sync::mpsc::channel::<GamepadRumbleEvent>();
    let ctrl = tokio::task::spawn_blocking(move || VigemXboxController::connect_and_plugin(std_tx))
        .await
        .map_err(|e| format!("spawn_blocking failed: {e}"))??;

    let (tok_tx, mut tok_rx) = mpsc::unbounded_channel::<GamepadRumbleEvent>();
    tokio::task::spawn_blocking(move || {
        while let Ok(ev) = std_rx.recv() {
            if tok_tx.send(ev).is_err() {
                break;
            }
        }
    });
    tokio::spawn(async move {
        let mut seq = 60_000u64;
        while let Some(ev) = tok_rx.recv().await {
            seq += 1;
            let _ = peer
                .send_control_json(
                    "gamepad_rumble",
                    seq,
                    &json!({
                        "controller_index": ev.controller_index,
                        "large_motor": ev.large_motor,
                        "small_motor": ev.small_motor,
                    }),
                )
                .await;
        }
    });
    Ok(ctrl)
}

fn notify_active_screen(
    cb: &Option<Arc<dyn Fn(String) + Send + Sync>>,
    metrics: &pc_capture::dxgi::VirtualDesktopMetrics,
    active_monitor: u8,
) {
    let Some(cb) = cb.as_ref() else {
        return;
    };
    let mut phys_seq = 0usize;
    let mut virt_seq = 0usize;
    let mut label = None;
    for d in &metrics.displays {
        if d.is_virtual {
            virt_seq += 1;
            if d.index == active_monitor {
                label = Some(format!("虚拟屏 {virt_seq}"));
                break;
            }
        } else {
            phys_seq += 1;
            if d.index == active_monitor {
                label = Some(format!("物理屏 {phys_seq}"));
                break;
            }
        }
    }
    if let Some(txt) = label {
        cb(txt);
    }
}

fn update_active_mon_rect(
    rect_lock: &Mutex<(u8, i32, i32, u32, u32)>,
    metrics: &pc_capture::dxgi::VirtualDesktopMetrics,
    active_monitor: u8,
) {
    if let Some(m) = metrics
        .displays
        .iter()
        .find(|d| d.index == active_monitor)
        .or_else(|| metrics.displays.first())
    {
        *rect_lock.lock() = (m.index, m.phys_x, m.phys_y, m.phys_width.max(1), m.phys_height.max(1));
    }
}

fn encoder_has_pending_idr_hint(
    q: &Mutex<VecDeque<(pc_encoder::EncodedPacket, u32)>>,
) -> bool {
    q.lock().front().is_some_and(|(p, _)| p.is_keyframe)
}

#[allow(clippy::too_many_arguments)]
fn encode_and_enqueue_frame(
    encoder: &mut AdaptiveEncoderManager,
    frame: &pc_capture::HybridCapturedFrame,
    q_cap: &Arc<Mutex<VecDeque<(pc_encoder::EncodedPacket, u32)>>>,
    notify_cap: &Arc<Notify>,
    vid_queue_cap: usize,
    enc_latency: &mut LatencyTracker,
    last_idr_at: &mut Instant,
    idr_deferred: &mut bool,
    static_idr_needed: &mut bool,
    last_packet_sent_at: &mut Option<Instant>,
    frame_budget: Duration,
) {
    let enc_t0 = Instant::now();
    match encoder.encode_hybrid(frame) {
        Ok(Some(pkt)) => {
            enc_latency.record_duration(enc_t0.elapsed());
            if pkt.is_keyframe {
                *last_idr_at = Instant::now();
                *static_idr_needed = false;
            }
            // 被节流压下的关键帧请求，等冷却窗口过去后补一次
            if *idr_deferred && last_idr_at.elapsed() >= Duration::from_millis(250) {
                *idr_deferred = false;
                *last_idr_at = Instant::now();
                encoder.force_keyframe();
                *static_idr_needed = true;
            }
            let sent_now = Instant::now();
            let elapsed = last_packet_sent_at
                .map(|prev| sent_now.duration_since(prev))
                .unwrap_or(frame_budget)
                .clamp(Duration::from_millis(2), Duration::from_millis(250));
            *last_packet_sent_at = Some(sent_now);
            let samples = ((elapsed.as_micros() as u64 * 90_000) / 1_000_000).max(90) as u32;

            let mut reset_chain = false;
            {
                let mut q = q_cap.lock();
                if pkt.is_keyframe {
                    // An IDR starts a brand-new reference chain, so stale queued frames can be dropped cleanly.
                    q.clear();
                    q.push_back((pkt, samples));
                } else if q.len() >= vid_queue_cap {
                    // Never forward a P-frame after dropping its predecessors; flush & request a fresh IDR.
                    q.clear();
                    reset_chain = true;
                } else {
                    q.push_back((pkt, samples));
                }
            }
            if reset_chain {
                encoder.force_keyframe();
                *static_idr_needed = true;
            } else {
                notify_cap.notify_one();
            }
        }
        Ok(None) => {}
        Err(err) => warn!("encode_hybrid error: {err}"),
    }
}

#[allow(clippy::too_many_arguments)]
fn sync_encoder_and_push_topology(
    metrics: &pc_capture::dxgi::VirtualDesktopMetrics,
    active_monitor: u8,
    mon_rect_cap: &Mutex<(u8, i32, i32, u32, u32)>,
    compose_cursor: bool,
    inj_cap: &Arc<Win32InputInjector>,
    src_w: &mut u32,
    src_h: &mut u32,
    max_w: u32,
    max_h: u32,
    enc_w: &mut u32,
    enc_h: &mut u32,
    encoder: &mut AdaptiveEncoderManager,
    target_fps: u8,
    bitrate_kbps: u32,
    dev_id_cap: &str,
    capturer: &HybridDesktopCapturer,
    peer_vid: &Arc<RtcPeerSession>,
    topology_seq: &mut u64,
    rt_handle: &tokio::runtime::Handle,
) {
    inj_cap.update_topology(metrics.clone());
    update_active_mon_rect(mon_rect_cap, metrics, active_monitor);
    let mon = metrics
        .displays
        .iter()
        .find(|d| d.index == active_monitor)
        .or_else(|| metrics.displays.first());
    if let Some(m) = mon {
        if m.phys_width != *src_w || m.phys_height != *src_h {
            *src_w = m.phys_width;
            *src_h = m.phys_height;
            let (nw, nh) = fit_resolution(*src_w, *src_h, max_w, max_h);
            *enc_w = nw;
            *enc_h = nh;
            let _ = encoder.reconfigure_with_source(
                *src_w,
                *src_h,
                EncoderConfig {
                    width: nw,
                    height: nh,
                    fps: target_fps,
                    bitrate_kbps,
                },
            );
        }
    }
    let dto = metrics.to_topology_dto(active_monitor, *enc_w, *enc_h);
    let res_str = mon
        .map(|d| format!("{}x{}", d.phys_width, d.phys_height))
        .unwrap_or_else(|| format!("{}x{}", *src_w, *src_h));
    let scale = mon.map(|d| d.scale_factor).unwrap_or(1.0);
    let display_hz = mon
        .and_then(|d| pc_capture::query_display_mode(&d.device_name))
        .map(|(_, _, hz)| hz)
        .unwrap_or(60);
    let telemetry = json!({
        "device_id": dev_id_cap,
        "lan_ips": detect_local_lan_ips(),
        "resolution": res_str,
        "scale_factor": scale,
        "capture_backend": capturer.backend().as_str(),
        "encoder_backend": encoder.backend().as_str(),
        "encoder_gpu": encoder.adapter_name(),
        "locked_or_uac": capturer.backend() == CaptureBackendKind::GdiBitBlt,
        "secure_desktop_pipe": pc_core::secure_desktop::win32::is_secure_desktop_pipe_available(),
        "secure_desktop_error": capturer.last_secure_error(),
        "compose_cursor": compose_cursor,
        "target_fps": target_fps,
        "display_hz": display_hz,
    });

    let p = peer_vid.clone();
    let seq1 = *topology_seq;
    let seq2 = *topology_seq + 1;
    *topology_seq += 2;
    rt_handle.spawn(async move {
        let _ = p.send_control_json("display_topology", seq1, &dto).await;
        let _ = p.send_control_json("host_telemetry", seq2, &telemetry).await;
    });
}

/// 按实测单帧编码耗时（p95）推算这台机器能稳定跑到的帧率上限。
/// 留 25% 余量给抖动，支持最高 240/165/144/120/90/60/45/30/24/20/15 档位，且只降不升。
fn encoder_fps_ceiling(steady_ms: f32, current_cap: u8) -> u8 {
    if steady_ms <= 0.0 {
        return current_cap;
    }
    let budget_ms = steady_ms * 1.10;
    let raw = 1000.0 / budget_ms.max(0.5);
    let steps: [u8; 11] = [240, 165, 144, 120, 90, 60, 45, 30, 24, 20, 15];
    let mut want = 15u8;
    for s in steps {
        if raw >= s as f32 {
            want = s;
            break;
        }
    }
    // 只有明显吃不下（低于当前上限的 85%）时才下调，避免来回抖动
    if want < current_cap && (want as f32) < current_cap as f32 * 0.85 {
        want
    } else {
        current_cap
    }
}

fn fnv_strided_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let step = (bytes.len() / 2048).max(64);
    for &b in bytes.iter().step_by(step) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn fit_resolution(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w <= max_w && src_h <= max_h {
        return ((src_w + 1) & !1, (src_h + 1) & !1);
    }
    let scale = (max_w as f64 / src_w as f64).min(max_h as f64 / src_h as f64);
    let w = ((src_w as f64 * scale).round() as u32).max(2) & !1;
    let h = ((src_h as f64 * scale).round() as u32).max(2) & !1;
    (w, h)
}
