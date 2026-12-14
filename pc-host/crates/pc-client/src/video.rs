use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::Instant;

use openh264::decoder::Decoder;
use openh264::formats::YUVSource;
use openh264::nal_units;

use crate::rtc::MediaPacket;

/// 解码线程出新帧后发给 GUI 窗口的事件驱动唤醒消息，彻底绕开 Windows `SetTimer(16ms)` 的 32fps 时钟粒度上限。
pub const WM_APP_NEW_FRAME: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

#[derive(Default)]
pub struct Frame {
    /// BGRA 缓冲区实际像素尺寸（GPU 硬件缩放后等于窗口目标尺寸，1:1 直贴免去 GDI 劣质缩放）。
    pub width: i32,
    pub height: i32,
    /// 远端原始视频分辨率（用于保持正确宽高比与 HUD 显示）。
    pub src_width: i32,
    pub src_height: i32,
    pub bgra: Vec<u8>,
    pub seq: u64,
}

pub struct FrameStore {
    frame: Mutex<Arc<Frame>>,
    pub decoded_frames: AtomicU64,
    pub decode_ms: AtomicU32,
    /// GUI 期望的显示尺寸（高 32 位为宽、低 32 位为高；0 表示按原分辨率输出）。
    /// 供 GPU VideoProcessor 在硬解后直接完成高质量缩放，避免 GDI COLORONCOLOR 丢像素发糊。
    pub target_size: AtomicU64,
    /// 当前解码器与显卡名称（显示在连接信息浮层）。
    pub decoder_gpu: Mutex<String>,
    /// 解码器选择偏好（`"auto"` / `"dxgi:<idx>"` / `"cpu"` / `"openh264"`）与热切换版本号。
    decode_pref: Mutex<String>,
    decode_pref_gen: AtomicU64,
    notify_hwnd: AtomicIsize,
    notify_pending: AtomicBool,
}

fn initial_decode_pref() -> String {
    if std::env::var("PC_CLIENT_FORCE_SW")
        .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
        .unwrap_or(false)
    {
        return "openh264".to_string();
    }
    let disable_mf_hw = std::env::var("PC_CLIENT_MF_HW")
        .map(|v| v == "0" || v.eq_ignore_ascii_case("false"))
        .unwrap_or(false)
        || std::env::var("PC_CLIENT_MF_SW")
            .map(|v| v != "0" && !v.eq_ignore_ascii_case("false"))
            .unwrap_or(false);
    if disable_mf_hw {
        return "cpu".to_string();
    }
    if let Ok(v) = std::env::var("BLINKDESK_DECODE_GPU") {
        let t = v.trim();
        if !t.is_empty() {
            return t.to_ascii_lowercase();
        }
    }
    if let Some(idx) = std::env::var("PC_CLIENT_GPU_INDEX")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
    {
        return format!("dxgi:{idx}");
    }
    "auto".to_string()
}

impl FrameStore {
    pub fn new() -> Self {
        Self {
            frame: Mutex::new(Arc::new(Frame::default())),
            decoded_frames: AtomicU64::new(0),
            decode_ms: AtomicU32::new(0),
            target_size: AtomicU64::new(0),
            decoder_gpu: Mutex::new("初始化中…".to_string()),
            decode_pref: Mutex::new(initial_decode_pref()),
            decode_pref_gen: AtomicU64::new(0),
            notify_hwnd: AtomicIsize::new(0),
            notify_pending: AtomicBool::new(false),
        }
    }

    pub fn set_decode_pref(&self, pref: &str) {
        *self.decode_pref.lock().unwrap() = pref.trim().to_ascii_lowercase();
        self.decode_pref_gen.fetch_add(1, Ordering::Release);
    }

    pub fn decode_pref(&self) -> String {
        self.decode_pref.lock().unwrap().clone()
    }

    pub fn set_decoder_gpu(&self, label: impl Into<String>) {
        *self.decoder_gpu.lock().unwrap() = label.into();
    }

    pub fn decoder_gpu(&self) -> String {
        self.decoder_gpu.lock().unwrap().clone()
    }

    pub fn set_notify_hwnd(&self, hwnd: isize) {
        self.notify_hwnd.store(hwnd, Ordering::Release);
        self.notify_pending.store(false, Ordering::Release);
    }

    pub fn clear_notify_pending(&self) {
        self.notify_pending.store(false, Ordering::Release);
    }

    pub fn set_target_size(&self, w: u32, h: u32) {
        let packed = ((w as u64) << 32) | (h as u64);
        self.target_size.store(packed, Ordering::Relaxed);
    }

    pub fn target_size(&self) -> (u32, u32) {
        let packed = self.target_size.load(Ordering::Relaxed);
        ((packed >> 32) as u32, (packed & 0xFFFF_FFFF) as u32)
    }

    pub fn latest(&self) -> Arc<Frame> {
        self.frame.lock().unwrap().clone()
    }

    fn store(&self, frame: Frame) {
        *self.frame.lock().unwrap() = Arc::new(frame);
        self.decoded_frames.fetch_add(1, Ordering::Relaxed);
        let raw_hwnd = self.notify_hwnd.load(Ordering::Acquire);
        if raw_hwnd != 0 && !self.notify_pending.swap(true, Ordering::AcqRel) {
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    windows::Win32::Foundation::HWND(raw_hwnd as *mut _),
                    WM_APP_NEW_FRAME,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }
}

/// RFC 6184 H.264 RTP depacketizer: single NAL / STAP-A / FU-A -> Annex-B access unit.
/// 严格校验 RTP 序号连续性、时间戳边界与 FU-A 起止完整性，彻底杜绝把缺包残帧送进解码器导致花屏。
pub struct H264Depacketizer {
    nals: Vec<Vec<u8>>,
    frames_logged: u8,
    current_ts: Option<u32>,
    last_seq: Option<u16>,
    fu_active: bool,
    frame_corrupt: bool,
}

pub struct DepacketOut {
    pub au: Option<Vec<u8>>,
    pub corrupted: bool,
}

impl H264Depacketizer {
    pub fn new() -> Self {
        Self {
            nals: Vec::new(),
            frames_logged: 0,
            current_ts: None,
            last_seq: None,
            fu_active: false,
            frame_corrupt: false,
        }
    }

    pub fn push(&mut self, packet: &MediaPacket) -> DepacketOut {
        let mut lost_prev = false;

        // 1. 时间戳跳变但上一帧未收到 marker（丢了尾包）-> 丢弃残帧并上报损坏
        if let Some(ts) = self.current_ts {
            if ts != packet.timestamp && !self.nals.is_empty() {
                self.nals.clear();
                self.fu_active = false;
                self.frame_corrupt = false;
                lost_prev = true;
            }
        }
        self.current_ts = Some(packet.timestamp);

        // 2. RTP 序号跳变 -> 当前帧一定缺包，标记损坏，后续等 marker 一起丢弃并请求 IDR
        if let Some(prev) = self.last_seq {
            if packet.seq != prev.wrapping_add(1) {
                self.frame_corrupt = true;
                self.fu_active = false;
            }
        }
        self.last_seq = Some(packet.seq);

        let data = &packet.payload;
        if !data.is_empty() && !self.frame_corrupt {
            let nal_type = data[0] & 0x1F;
            match nal_type {
                1..=23 => {
                    self.fu_active = false;
                    self.nals.push(data.to_vec());
                }
                24 => {
                    // STAP-A
                    self.fu_active = false;
                    let mut offset = 1usize;
                    while offset + 2 <= data.len() {
                        let size = u16::from_be_bytes([data[offset], data[offset + 1]]) as usize;
                        offset += 2;
                        if size == 0 || offset + size > data.len() {
                            self.frame_corrupt = true;
                            break;
                        }
                        self.nals.push(data[offset..offset + size].to_vec());
                        offset += size;
                    }
                }
                28 => {
                    // FU-A
                    if data.len() < 3 {
                        self.frame_corrupt = true;
                        self.fu_active = false;
                    } else {
                        let fu_header = data[1];
                        let start = (fu_header & 0x80) != 0;
                        let end = (fu_header & 0x40) != 0;
                        let reconstructed_type = fu_header & 0x1F;
                        if start {
                            let mut nal = Vec::with_capacity(data.len() + 1);
                            nal.push((data[0] & 0xE0) | reconstructed_type);
                            nal.extend_from_slice(&data[2..]);
                            self.nals.push(nal);
                            self.fu_active = !end;
                        } else if self.fu_active {
                            if let Some(last) = self.nals.last_mut() {
                                last.extend_from_slice(&data[2..]);
                            } else {
                                self.frame_corrupt = true;
                            }
                            if end {
                                self.fu_active = false;
                            }
                        } else {
                            // 缺少 FU-A 起始包的孤立分片，绝不拼接到上一个 NAL
                            self.frame_corrupt = true;
                        }
                    }
                }
                _ => {}
            }
        }

        if packet.marker {
            let corrupt = self.frame_corrupt || self.fu_active;
            self.frame_corrupt = false;
            self.fu_active = false;
            self.current_ts = None;

            if corrupt {
                self.nals.clear();
                return DepacketOut {
                    au: None,
                    corrupted: true,
                };
            }
            if self.nals.is_empty() {
                return DepacketOut {
                    au: None,
                    corrupted: lost_prev,
                };
            }
            let mut annexb = Vec::with_capacity(1024);
            if self.frames_logged < 3 {
                self.frames_logged += 1;
                let types: Vec<u8> = self.nals.iter().map(|n| n[0] & 0x1F).collect();
                let sps = self.nals.iter().find(|n| (n[0] & 0x1F) == 7).map(|n| {
                    (
                        n.get(1).copied().unwrap_or(0),
                        n.get(2).copied().unwrap_or(0),
                        n.get(3).copied().unwrap_or(0),
                    )
                });
                tracing::info!(?types, bytes = self.nals.iter().map(|n| n.len()).sum::<usize>(), ?sps, "H264 访问单元");
            }
            for nal in self.nals.drain(..) {
                annexb.extend_from_slice(&[0, 0, 0, 1]);
                annexb.extend_from_slice(&nal);
            }
            DepacketOut {
                au: Some(annexb),
                corrupted: lost_prev,
            }
        } else {
            DepacketOut {
                au: None,
                corrupted: lost_prev,
            }
        }
    }
}

/// 判断 Annex-B 访问单元是否包含 H.264 IDR 关键帧（NAL type 5）。
fn au_is_keyframe(au: &[u8]) -> bool {
    let mut i = 0usize;
    while i + 4 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            if (au[i + 3] & 0x1F) == 5 {
                return true;
            }
            i += 3;
        } else if i + 5 <= au.len() && au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 0 && au[i + 3] == 1 {
            if (au[i + 4] & 0x1F) == 5 {
                return true;
            }
            i += 4;
        } else {
            i += 1;
        }
    }
    false
}

/// `au_rx`：B1 UDP 通道直送进来的完整 Annex-B 访问单元。
/// `pli_tx`：丢包或解码队列溢出导致参考帧断裂时，立即通知会话发送 RTCP PLI 请求刷新 IDR。
pub fn spawn_decoder(
    mut media_rx: tokio::sync::mpsc::UnboundedReceiver<MediaPacket>,
    mut au_rx: Option<tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>>,
    store: Arc<FrameStore>,
    audio_tx: Option<tokio::sync::mpsc::UnboundedSender<MediaPacket>>,
    pli_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
) {
    // 16 帧缓冲：彻底杜绝旧版 sync_channel(3) 在关键帧解码瞬间丢弃后续 P 帧导致整屏花屏。
    let (au_tx, au_out_rx) = std_mpsc::sync_channel::<Vec<u8>>(16);

    let pli_tx_thread = pli_tx.clone();
    std::thread::Builder::new()
        .name("h264-decoder".to_string())
        .spawn({
            let store = store.clone();
            move || decoder_thread(au_out_rx, store, pli_tx_thread)
        })
        .expect("spawn h264 decoder");

    tokio::spawn(async move {
        let mut depacketizer = H264Depacketizer::new();
        let mut logged_packet = false;
        let mut last_seq: Option<u16> = None;
        let mut packets = 0u64;
        let mut gaps = 0u32;
        let mut aus = 0u64;
        let mut queue_drops = 0u64;
        let mut waiting_for_idr = false;
        let mut last_pli: Option<Instant> = None;
        let mut stats_tick = tokio::time::interval(std::time::Duration::from_secs(2));

        let request_pli = |last_pli: &mut Option<Instant>| {
            let allow = last_pli
                .map(|t| t.elapsed() >= std::time::Duration::from_millis(450))
                .unwrap_or(true);
            if allow {
                *last_pli = Some(Instant::now());
                if let Some(tx) = pli_tx.as_ref() {
                    let _ = tx.send(());
                }
            }
        };

        loop {
            let access_unit = tokio::select! {
                _ = stats_tick.tick() => {
                    if packets > 0 {
                        let decoded = store.decoded_frames.load(Ordering::Relaxed);
                        let decode_ms = store.decode_ms.load(Ordering::Relaxed);
                        tracing::info!(packets, aus, gaps, queue_drops, waiting_for_idr, decoded, decode_ms, "RTP 收包统计");
                    }
                    continue;
                }
                packet = media_rx.recv() => {
                    let Some(packet) = packet else { break };
                    if !packet.is_video {
                        if let Some(tx) = audio_tx.as_ref() {
                            let _ = tx.send(packet);
                        }
                        continue;
                    }
                    if let Some(prev) = last_seq {
                        if packet.seq != prev.wrapping_add(1) {
                            gaps += 1;
                            if gaps <= 5 || gaps % 50 == 0 {
                                tracing::warn!(prev, seq = packet.seq, "RTP 序号不连续（丢包）");
                            }
                        }
                    }
                    last_seq = Some(packet.seq);
                    packets += 1;
                    if !logged_packet {
                        logged_packet = true;
                        tracing::info!(bytes = packet.payload.len(), "收到首个视频 RTP 包");
                    }
                    let out = depacketizer.push(&packet);
                    if out.corrupted {
                        waiting_for_idr = true;
                        request_pli(&mut last_pli);
                    }
                    if out.au.is_some() {
                        aus += 1;
                    }
                    out.au
                }
                au = async {
                    match au_rx.as_mut() {
                        Some(rx) => rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => {
                    let Some(au) = au else { break };
                    Some(au)
                }
            };
            if let Some(access_unit) = access_unit {
                let is_idr = au_is_keyframe(&access_unit);
                if waiting_for_idr {
                    if !is_idr {
                        // 参考帧已断裂时绝不把残缺 P 帧送进解码器，持续请求 IDR 直到收到干净关键帧。
                        request_pli(&mut last_pli);
                        continue;
                    }
                    waiting_for_idr = false;
                    tracing::info!("收到新 IDR 关键帧，恢复正常解码");
                }
                if au_tx.try_send(access_unit).is_err() {
                    queue_drops += 1;
                    waiting_for_idr = true;
                    request_pli(&mut last_pli);
                    tracing::warn!(queue_drops, is_idr, "解码队列已满，已进入等待 IDR 保护模式避免花屏");
                }
            }
        }
    });
}

/// scrcpy 等「已经是完整 Annex-B 访问单元」的视频源：只需要同名解码线程，
/// 不经过 RTP 解包，也没有音频轨。
pub fn spawn_au_decoder(
    mut au_rx: tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>,
    store: Arc<FrameStore>,
) {
    // 16 帧缓冲 + 丢帧后等待 IDR 保护，防止 P 帧断裂花屏。
    let (au_tx, au_out_rx) = std_mpsc::sync_channel::<Vec<u8>>(16);
    std::thread::Builder::new()
        .name("h264-decoder".to_string())
        .spawn({
            let store = store.clone();
            move || decoder_thread(au_out_rx, store, None)
        })
        .expect("spawn h264 decoder");
    tokio::spawn(async move {
        let mut waiting_for_idr = false;
        while let Some(au) = au_rx.recv().await {
            let is_idr = au_is_keyframe(&au);
            if waiting_for_idr {
                if !is_idr {
                    continue;
                }
                waiting_for_idr = false;
            }
            if au_tx.try_send(au).is_err() {
                waiting_for_idr = true;
                tracing::warn!("scrcpy 解码队列已满，等待下一关键帧恢复");
            }
        }
    });
}

enum ActiveDecoder {
    Mf(crate::mf_dec::MfHwDecoder),
    OpenH264(Decoder),
}

fn open_active_decoder(pref: &str, store: &FrameStore) -> Option<ActiveDecoder> {
    let p = pref.trim();
    if p.eq_ignore_ascii_case("openh264") {
        tracing::info!("使用 OpenH264 软解");
        store.set_decoder_gpu("OpenH264 软解");
        return match Decoder::new() {
            Ok(d) => Some(ActiveDecoder::OpenH264(d)),
            Err(e2) => {
                tracing::error!("OpenH264 解码器初始化失败: {e2}");
                None
            }
        };
    }
    if p.eq_ignore_ascii_case("cpu") || p.eq_ignore_ascii_case("sw") {
        return match crate::mf_dec::MfHwDecoder::try_new_sw() {
            Ok(mf) => {
                store.set_decoder_gpu("CPU (MF 软解)");
                tracing::info!("使用 Windows Media Foundation H.264 (CPU 软解)");
                Some(ActiveDecoder::Mf(mf))
            }
            Err(err) => {
                tracing::warn!("MF CPU 软解初始化失败 ({err:#})，回退 OpenH264 软解");
                store.set_decoder_gpu("OpenH264 软解");
                match Decoder::new() {
                    Ok(d) => Some(ActiveDecoder::OpenH264(d)),
                    Err(e2) => {
                        tracing::error!("OpenH264 解码器初始化失败: {e2}");
                        None
                    }
                }
            }
        };
    }

    match crate::mf_dec::MfHwDecoder::try_new_for_selection(p) {
        Ok(mf) => {
            let base = if mf.is_hw() {
                format!("{} (D3D11VA)", mf.adapter_name())
            } else {
                "CPU (MF 软解)".to_string()
            };
            let label = match mf.fallback_reason() {
                Some(reason) => format!("{base} · 回退[{reason}]"),
                None => base,
            };
            store.set_decoder_gpu(label);
            tracing::info!(
                pref = %p,
                d3d11va = mf.is_hw(),
                gpu_index = ?mf.gpu_index(),
                adapter = %mf.adapter_name(),
                fallback_reason = ?mf.fallback_reason(),
                "视频解码器已启动: Windows Media Foundation H.264"
            );
            Some(ActiveDecoder::Mf(mf))
        }
        Err(err) => {
            tracing::warn!(pref = %p, "MF 硬件解码器初始化失败 ({err:#})，回退 MF CPU 软解");
            match crate::mf_dec::MfHwDecoder::try_new_sw() {
                Ok(mf) => {
                    store.set_decoder_gpu("CPU (MF 软解)");
                    Some(ActiveDecoder::Mf(mf))
                }
                Err(_) => match Decoder::new() {
                    Ok(d) => {
                        store.set_decoder_gpu("OpenH264 软解");
                        Some(ActiveDecoder::OpenH264(d))
                    }
                    Err(e2) => {
                        tracing::error!("OpenH264 解码器初始化失败: {e2}");
                        None
                    }
                },
            }
        }
    }
}

fn decoder_thread(
    au_rx: std_mpsc::Receiver<Vec<u8>>,
    store: Arc<FrameStore>,
    pli_tx: Option<tokio::sync::mpsc::UnboundedSender<()>>,
) {
    let mut last_pref_gen = store.decode_pref_gen.load(Ordering::Acquire);
    let initial_pref = store.decode_pref();
    let Some(mut active) = open_active_decoder(&initial_pref, &store) else {
        return;
    };

    let mut seq = 0u64;
    let mut logged_first = false;
    let mut mf_err_streak = 0u32;
    let mut sw_err_streak = 0u32;
    let mut sw_full_range: Option<bool> = None;
    let mut wait_idr_after_swap = false;
    // 若当前处于 OpenH264 软解但收到 Main/High Profile（profile_idc >= 77），自动切到 MF CPU 软解。
    let mut mf_checked = matches!(active, ActiveDecoder::Mf(_));

    while let Ok(access_unit) = au_rx.recv() {
        let cur_gen = store.decode_pref_gen.load(Ordering::Acquire);
        if cur_gen != last_pref_gen {
            last_pref_gen = cur_gen;
            let new_pref = store.decode_pref();
            // 先用纯软解占位释放旧 D3D11/MFT 上下文，再按新显卡创建解码器，防止跨卡句柄/驱动冲突。
            if let Ok(placeholder) = Decoder::new() {
                active = ActiveDecoder::OpenH264(placeholder);
            }
            if let Some(new_dec) = open_active_decoder(&new_pref, &store) {
                active = new_dec;
                mf_err_streak = 0;
                sw_err_streak = 0;
                logged_first = false;
                sw_full_range = None;
                mf_checked = matches!(active, ActiveDecoder::Mf(_));
                if !au_is_keyframe(&access_unit) {
                    wait_idr_after_swap = true;
                    if let Some(tx) = pli_tx.as_ref() {
                        let _ = tx.send(());
                    }
                    continue;
                }
            }
        }
        if wait_idr_after_swap {
            if !au_is_keyframe(&access_unit) {
                continue;
            }
            wait_idr_after_swap = false;
            tracing::info!("切换解码显卡后已收到 IDR 关键帧，恢复输出");
        }
        if !mf_checked {
            if let Some(profile) = au_profile(&access_unit).filter(|p| *p >= 77) {
                mf_checked = true;
                match crate::mf_dec::MfHwDecoder::try_new_sw() {
                    Ok(mf) => {
                        tracing::info!(profile, "检测到 Main/High Profile 码流，自动切换 MF CPU 软解");
                        store.set_decoder_gpu("CPU (MF H.264)");
                        active = ActiveDecoder::Mf(mf);
                    }
                    Err(err) => tracing::warn!("High Profile 需要 MF CPU 软解但初始化失败: {err:#}"),
                }
            }
        }
        let start = Instant::now();
        let mut produced = false;

        match &mut active {
            ActiveDecoder::Mf(mf) => {
                let (tw, th) = store.target_size();
                match mf.decode(&access_unit, tw, th) {
                    Ok(frames) => {
                        mf_err_streak = 0;
                        for (src_w, src_h, width, height, bgra) in frames {
                            if width == 0 || height == 0 {
                                continue;
                            }
                            seq += 1;
                            if !logged_first {
                                logged_first = true;
                                tracing::info!(
                                    src_w,
                                    src_h,
                                    width,
                                    height,
                                    d3d11va = mf.is_hw(),
                                    "首个视频帧解码成功 (MF)"
                                );
                            }
                            store.store(Frame {
                                width: width as i32,
                                height: height as i32,
                                src_width: src_w as i32,
                                src_height: src_h as i32,
                                bgra,
                                seq,
                            });
                            produced = true;
                        }
                    }
                    Err(err) => {
                        mf_err_streak += 1;
                        tracing::warn!(streak = mf_err_streak, "MF 解码单帧异常: {err:#}");
                        if mf_err_streak >= 10 {
                            if mf.is_hw() {
                                if let Ok(sw_mf) = crate::mf_dec::MfHwDecoder::try_new_sw() {
                                    tracing::warn!("MF GPU 硬解连续失败，自动回退 MF CPU 软解");
                                    store.set_decoder_gpu("CPU (MF 软解)");
                                    mf_err_streak = 0;
                                    active = ActiveDecoder::Mf(sw_mf);
                                    continue;
                                }
                            }
                            tracing::warn!("MF 解码连续失败，自动回退 OpenH264 软解");
                            if let Ok(d) = Decoder::new() {
                                store.set_decoder_gpu("OpenH264 软解");
                                mf_err_streak = 0;
                                active = ActiveDecoder::OpenH264(d);
                            }
                        }
                    }
                }
            }
            ActiveDecoder::OpenH264(decoder) => {
                for packet in nal_units(&access_unit) {
                    match decoder.decode(packet) {
                        Ok(Some(yuv)) => {
                            sw_err_streak = 0;
                            let (width, height) = yuv.dimensions();
                            if width == 0 || height == 0 {
                                continue;
                            }
                            let full_range = *sw_full_range.get_or_insert_with(|| {
                                let y_plane = yuv.y();
                                let outside = y_plane.iter().step_by(64).filter(|&&v| v > 239 || v < 12).count();
                                let total = (y_plane.len() + 63) / 64;
                                total > 0 && outside * 100 >= total * 2
                            });
                            let mut bgra = vec![0u8; width * height * 4];
                            i420_to_bgra_bt709(
                                yuv.y(),
                                yuv.u(),
                                yuv.v(),
                                width,
                                height,
                                yuv.strides(),
                                full_range,
                                &mut bgra,
                            );
                            seq += 1;
                            if !logged_first {
                                logged_first = true;
                                tracing::info!(width, height, full_range, "首个视频帧解码成功 (OpenH264)");
                            }
                            store.store(Frame {
                                width: width as i32,
                                height: height as i32,
                                src_width: width as i32,
                                src_height: height as i32,
                                bgra,
                                seq,
                            });
                            produced = true;
                        }
                        Ok(None) => {}
                        Err(err) => {
                            // 解码错误大量出现时（例如被控端码流不受支持）打出前几条，便于定位花屏。
                            sw_err_streak += 1;
                            if sw_err_streak <= 5 || sw_err_streak % 120 == 0 {
                                tracing::warn!(streak = sw_err_streak, bytes = packet.len(), "OpenH264 解码失败: {err}");
                            }
                        }
                    }
                }
            }
        }
        if produced {
            store
                .decode_ms
                .store(start.elapsed().as_millis() as u32, Ordering::Relaxed);
        }
    }
}

/// Annex-B 访问单元里第一个 SPS（NAL 类型 7）的 profile_idc。
fn au_profile(au: &[u8]) -> Option<u8> {
    let mut i = 0usize;
    while i + 5 <= au.len() {
        if au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 {
            let header = au[i + 3];
            if header & 0x1F == 7 {
                return au.get(i + 4).copied();
            }
            i += 3;
        } else if i + 6 <= au.len() && au[i + 3] == 0 && au[i + 4] == 1 {
            let header = au[i + 5];
            if header & 0x1F == 7 {
                return au.get(i + 6).copied();
            }
            i += 5;
        } else {
            i += 1;
        }
    }
    None
}

/// BT.709 YUV420 -> BGRA（支持自动识别 Full 0-255 与 Studio 16-235）。
fn i420_to_bgra_bt709(
    y: &[u8],
    u: &[u8],
    v: &[u8],
    width: usize,
    height: usize,
    strides: (usize, usize, usize),
    full_range: bool,
    dst: &mut [u8],
) {
    // 16.16 定点查找表
    let mut y_lut = [0i32; 256];
    let mut rv_lut = [0i32; 256];
    let mut gu_lut = [0i32; 256];
    let mut gv_lut = [0i32; 256];
    let mut bu_lut = [0i32; 256];
    for i in 0..256 {
        let uv = i as f32 - 128.0;
        if full_range {
            y_lut[i] = (i as f32 * 65536.0) as i32;
            rv_lut[i] = (1.5748 * uv * 65536.0) as i32;
            gu_lut[i] = (-0.1873 * uv * 65536.0) as i32;
            gv_lut[i] = (-0.4681 * uv * 65536.0) as i32;
            bu_lut[i] = (1.8556 * uv * 65536.0) as i32;
        } else {
            let yv = i as f32 - 16.0;
            y_lut[i] = (1.164 * yv * 65536.0) as i32;
            rv_lut[i] = (1.793 * uv * 65536.0) as i32;
            gu_lut[i] = (-0.213 * uv * 65536.0) as i32;
            gv_lut[i] = (-0.533 * uv * 65536.0) as i32;
            bu_lut[i] = (2.112 * uv * 65536.0) as i32;
        }
    }

    let (sy, su, sv) = strides;
    let dst_u32 = dst.as_mut_ptr() as *mut u32;
    let chroma_w = (width + 1) / 2;
    for row in 0..height {
        let y_row = &y[row * sy..row * sy + width];
        let u_row = &u[(row / 2) * su..(row / 2) * su + chroma_w];
        let v_row = &v[(row / 2) * sv..(row / 2) * sv + chroma_w];
        for col in 0..width {
            let yy = y_lut[y_row[col] as usize];
            let uu = u_row[col >> 1] as usize;
            let vv = v_row[col >> 1] as usize;
            let r = ((yy + rv_lut[vv]) >> 16).clamp(0, 255) as u32;
            let g = ((yy + gu_lut[uu] + gv_lut[vv]) >> 16).clamp(0, 255) as u32;
            let b = ((yy + bu_lut[uu]) >> 16).clamp(0, 255) as u32;
            unsafe {
                *dst_u32.add(row * width + col) = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
    }
}
