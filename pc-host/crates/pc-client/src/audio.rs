use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat;
use opus_rs::OpusDecoder;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::rtc::MediaPacket;

const SRC_SAMPLE_RATE: u32 = 48_000;
const SRC_CHANNELS: usize = 2;
/// 兼容 10/20/40/60/120ms Opus 帧（scrcpy 音频包可能为 20~60ms）。
const MAX_FRAME_SAMPLES: usize = 5760;

/// Android WebRTC DataChannel 自定义音频包头（与 Android `HostAudioCapturer.kt` 一致）：
/// - `0xA2`: 原始 48kHz Stereo PCM16 LE（1 字节魔数 + N*4 字节）
/// - `0xA3`: 48kHz Stereo IMA-ADPCM（10 字节头 + N 字节交错半字节，4:1 压缩 ~388kbps）
pub const AUDIO_MAGIC_PCM16: u8 = 0xA2;
pub const AUDIO_MAGIC_IMA_ADPCM: u8 = 0xA3;

const IMA_INDEX_TABLE: [i32; 16] = [
    -1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8,
];

const IMA_STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[inline]
fn ima_decode_nibble(nibble: u8, predictor: &mut i32, step_index: &mut i32) -> f32 {
    let step = IMA_STEP_TABLE[(*step_index).clamp(0, 88) as usize];
    let mut diff = step >> 3;
    if (nibble & 1) != 0 {
        diff += step >> 2;
    }
    if (nibble & 2) != 0 {
        diff += step >> 1;
    }
    if (nibble & 4) != 0 {
        diff += step;
    }
    if (nibble & 8) != 0 {
        *predictor -= diff;
    } else {
        *predictor += diff;
    }
    *predictor = (*predictor).clamp(-32768, 32767);
    *step_index = (*step_index + IMA_INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
    *predictor as f32 / 32768.0
}

fn decode_ima_adpcm_stereo(data: &[u8], out: &mut Vec<f32>) -> bool {
    if data.len() < 10 || data[0] != AUDIO_MAGIC_IMA_ADPCM {
        return false;
    }
    let mut l_pred = i16::from_le_bytes([data[2], data[3]]) as i32;
    let mut l_idx = (data[4] as i32).clamp(0, 88);
    let mut r_pred = i16::from_le_bytes([data[5], data[6]]) as i32;
    let mut r_idx = (data[7] as i32).clamp(0, 88);
    let frames = u16::from_le_bytes([data[8], data[9]]) as usize;
    let body = &data[10..];
    let n = frames.min(body.len());
    if n == 0 {
        return false;
    }
    out.clear();
    out.reserve(n * 2);
    for &packed in &body[..n] {
        let l = ima_decode_nibble(packed & 0x0F, &mut l_pred, &mut l_idx);
        let r = ima_decode_nibble((packed >> 4) & 0x0F, &mut r_pred, &mut r_idx);
        out.push(l);
        out.push(r);
    }
    true
}

fn decode_pcm16_stereo(data: &[u8], out: &mut Vec<f32>) -> bool {
    if data.len() < 5 || data[0] != AUDIO_MAGIC_PCM16 {
        return false;
    }
    let body = &data[1..];
    let samples = body.len() / 2;
    out.clear();
    out.reserve(samples);
    for chunk in body.chunks_exact(2) {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]);
        out.push(s as f32 / 32768.0);
    }
    !out.is_empty()
}

/// 将 48kHz 立体声 PCM 重采样并映射到当前默认输出设备的采样率与声道数。
fn push_resampled(
    stereo_48k: &[f32],
    out_sr: u32,
    out_ch: usize,
    queue: &mut VecDeque<f32>,
    max_queue_samples: usize,
) {
    let in_frames = stereo_48k.len() / 2;
    if in_frames == 0 || out_ch == 0 {
        return;
    }
    if queue.len() > max_queue_samples {
        queue.clear();
    }

    if out_sr == SRC_SAMPLE_RATE && out_ch == 2 {
        queue.extend(stereo_48k.iter().copied());
        return;
    }

    let out_frames = ((in_frames as u64 * out_sr as u64) / SRC_SAMPLE_RATE as u64).max(1) as usize;
    let ratio = (in_frames as f64) / (out_frames as f64);
    for i in 0..out_frames {
        let pos = i as f64 * ratio;
        let idx0 = (pos as usize).min(in_frames - 1);
        let idx1 = (idx0 + 1).min(in_frames - 1);
        let frac = (pos - idx0 as f64) as f32;
        let l = stereo_48k[idx0 * 2] * (1.0 - frac) + stereo_48k[idx1 * 2] * frac;
        let r = stereo_48k[idx0 * 2 + 1] * (1.0 - frac) + stereo_48k[idx1 * 2 + 1] * frac;
        match out_ch {
            1 => queue.push_back((l + r) * 0.5),
            2 => {
                queue.push_back(l);
                queue.push_back(r);
            }
            n => {
                queue.push_back(l);
                queue.push_back(r);
                for _ in 2..n {
                    queue.push_back(0.0);
                }
            }
        }
    }
}

struct OpenedStream {
    _stream: cpal::Stream,
    dev_name: String,
    out_sr: u32,
    out_ch: usize,
}

fn open_default_stream(
    queue: &Arc<Mutex<VecDeque<f32>>>,
    muted: &Arc<AtomicBool>,
    cb_calls: &Arc<AtomicU64>,
    stream_broken: &Arc<AtomicBool>,
) -> Result<OpenedStream> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .context("没有可用的音频输出设备")?;
    let dev_name = device.name().unwrap_or_else(|_| "unknown".to_string());
    let supported = device
        .default_output_config()
        .context("读取默认音频输出格式失败")?;
    let sample_format = supported.sample_format();
    let out_sr = supported.sample_rate().0;
    let out_ch = supported.channels() as usize;
    let config: cpal::StreamConfig = supported.into();

    let broken_flag = stream_broken.clone();
    let err_fn = move |err| {
        tracing::warn!("音频输出设备断开或异常，将自动重连默认声卡: {err}");
        broken_flag.store(true, Ordering::Release);
    };

    let stream = match sample_format {
        SampleFormat::F32 => {
            let pq = queue.clone();
            let mf = muted.clone();
            let cc = cb_calls.clone();
            device.build_output_stream(
                &config,
                move |data: &mut [f32], _| {
                    cc.fetch_add(1, Ordering::Relaxed);
                    let mut q = pq.lock().unwrap();
                    if mf.load(Ordering::Relaxed) {
                        q.clear();
                        data.fill(0.0);
                        return;
                    }
                    for s in data.iter_mut() {
                        *s = q.pop_front().unwrap_or(0.0);
                    }
                },
                err_fn,
                None,
            )?
        }
        SampleFormat::I16 => {
            let pq = queue.clone();
            let mf = muted.clone();
            let cc = cb_calls.clone();
            device.build_output_stream(
                &config,
                move |data: &mut [i16], _| {
                    cc.fetch_add(1, Ordering::Relaxed);
                    let mut q = pq.lock().unwrap();
                    if mf.load(Ordering::Relaxed) {
                        q.clear();
                        data.fill(0);
                        return;
                    }
                    for s in data.iter_mut() {
                        let v = q.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        *s = (v * 32767.0) as i16;
                    }
                },
                err_fn,
                None,
            )?
        }
        SampleFormat::U16 => {
            let pq = queue.clone();
            let mf = muted.clone();
            let cc = cb_calls.clone();
            device.build_output_stream(
                &config,
                move |data: &mut [u16], _| {
                    cc.fetch_add(1, Ordering::Relaxed);
                    let mut q = pq.lock().unwrap();
                    if mf.load(Ordering::Relaxed) {
                        q.clear();
                        data.fill(32768);
                        return;
                    }
                    for s in data.iter_mut() {
                        let v = q.pop_front().unwrap_or(0.0).clamp(-1.0, 1.0);
                        *s = ((v * 32767.0) + 32768.0).clamp(0.0, 65535.0) as u16;
                    }
                },
                err_fn,
                None,
            )?
        }
        other => anyhow::bail!("不支持的音频输出采样格式: {other:?}"),
    };
    stream.play().context("启动音频输出失败")?;
    stream_broken.store(false, Ordering::Release);

    // 若 Windows 音量合成器曾将本程序静音或把单应用音量拉到 0%，自动恢复为 100% 未静音
    ensure_own_session_audible();

    tracing::info!(
        device = %dev_name,
        sample_rate = out_sr,
        channels = out_ch,
        format = ?sample_format,
        "音频输出流已匹配本机默认设备"
    );

    Ok(OpenedStream {
        _stream: stream,
        dev_name,
        out_sr,
        out_ch,
    })
}

/// 检查当前进程在 Windows 默认播放设备上的独立音量会话（音量合成器）：
/// 若之前被用户静音或拉到 0%，则恢复为未静音且 100% 音量，避免界面显示「声音开」却无声。
fn ensure_own_session_audible() {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioSessionManager, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return;
        };

        // 1. 记录系统主音量状态便于排查
        if let Ok(ep_vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
            let sys_vol = ep_vol.GetMasterVolumeLevelScalar().unwrap_or(-1.0);
            let sys_mute = ep_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
            if sys_mute || sys_vol < 0.05 {
                tracing::warn!(
                    sys_vol = format_args!("{:.0}%", sys_vol * 100.0),
                    sys_mute,
                    "本机默认播放设备主音量静音或过低"
                );
            }
        }

        // 2. 自动解除 Windows 音量合成器对本进程（pc-client）的历史静音 / 0% 音量
        let Ok(mgr) = device.Activate::<IAudioSessionManager>(CLSCTX_ALL, None) else {
            return;
        };
        let Ok(simple_vol) = mgr.GetSimpleAudioVolume(None, 0) else {
            return;
        };
        let app_vol = simple_vol.GetMasterVolume().unwrap_or(1.0);
        let app_mute = simple_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
        if app_mute || app_vol < 0.05 {
            let _ = simple_vol.SetMute(false, std::ptr::null());
            if app_vol < 0.05 {
                let _ = simple_vol.SetMasterVolume(1.0, std::ptr::null());
            }
            tracing::warn!(
                old_vol = format_args!("{:.0}%", app_vol * 100.0),
                old_mute = app_mute,
                "检测到 Windows 音量合成器将本程序静音或音量设为 0%，已自动恢复为 100% 未静音"
            );
        }
    }
}

pub struct AudioPlayer {
    stop: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl AudioPlayer {
    /// 供界面读取/切换静音状态的共享标志。
    pub fn mute_flag(&self) -> Arc<AtomicBool> {
        self.muted.clone()
    }
}

/// 解码被控端音频并送到本机默认输出设备；支持在用户切换 Windows 播放设备后自动热重连新声卡。
pub fn spawn(mut rx: UnboundedReceiver<MediaPacket>) -> Result<AudioPlayer> {
    let queue: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
    let muted = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let cb_calls = Arc::new(AtomicU64::new(0));
    let stream_broken = Arc::new(AtomicBool::new(false));

    let active_sr = Arc::new(AtomicU32::new(SRC_SAMPLE_RATE));
    let active_ch = Arc::new(AtomicU32::new(SRC_CHANNELS as u32));

    // 专属音频输出管理线程：在线程内创建并持有 cpal::Stream（!Send），
    // 并在切换 Windows 默认声卡或设备断开时自动热切换
    let (init_tx, init_rx) = std::sync::mpsc::sync_channel::<Result<(u32, usize)>>(1);
    let q_mgr = queue.clone();
    let m_mgr = muted.clone();
    let s_mgr = stop.clone();
    let cb_mgr = cb_calls.clone();
    let brk_mgr = stream_broken.clone();
    let sr_mgr = active_sr.clone();
    let ch_mgr = active_ch.clone();
    std::thread::Builder::new()
        .name("audio-output-mgr".to_string())
        .spawn(move || {
            let initial = match open_default_stream(&q_mgr, &m_mgr, &cb_mgr, &brk_mgr) {
                Ok(opened) => {
                    sr_mgr.store(opened.out_sr, Ordering::Relaxed);
                    ch_mgr.store(opened.out_ch as u32, Ordering::Relaxed);
                    let _ = init_tx.send(Ok((opened.out_sr, opened.out_ch)));
                    opened
                }
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    return;
                }
            };
            let mut current: Option<OpenedStream> = Some(initial);
            let mut last_check = Instant::now();
            while !s_mgr.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(250));
                if s_mgr.load(Ordering::Acquire) {
                    break;
                }
                let broken = brk_mgr.load(Ordering::Acquire);
                let should_check_default = last_check.elapsed() >= Duration::from_secs(2);
                if !broken && !should_check_default {
                    continue;
                }
                last_check = Instant::now();
                let cur_name = current.as_ref().map(|c| c.dev_name.as_str()).unwrap_or("");
                let default_changed = if !broken {
                    cpal::default_host()
                        .default_output_device()
                        .and_then(|d| d.name().ok())
                        .map(|n| n != cur_name)
                        .unwrap_or(false)
                } else {
                    false
                };
                if broken || default_changed {
                    if default_changed {
                        tracing::info!(old = %cur_name, "检测到 Windows 默认播放设备变更，正在无缝切换声卡");
                    }
                    // 先释放旧流再打开新默认设备
                    current = None;
                    q_mgr.lock().unwrap().clear();
                    match open_default_stream(&q_mgr, &m_mgr, &cb_mgr, &brk_mgr) {
                        Ok(opened) => {
                            sr_mgr.store(opened.out_sr, Ordering::Relaxed);
                            ch_mgr.store(opened.out_ch as u32, Ordering::Relaxed);
                            current = Some(opened);
                        }
                        Err(err) => {
                            tracing::warn!("重连默认音频设备失败，稍后重试: {err:#}");
                        }
                    }
                }
            }
            drop(current);
        })
        .context("创建音频输出管理线程失败")?;

    // 等待音频线程完成首次设备打开，若无可用输出设备则立即返回错误
    init_rx
        .recv()
        .map_err(|_| anyhow::anyhow!("音频输出管理线程异常退出"))??;

    let muted_log = muted.clone();
    let cb_log = cb_calls.clone();
    let stop_dec = stop.clone();
    tokio::task::spawn_blocking(move || {
        let mut decoder = match OpusDecoder::new(SRC_SAMPLE_RATE as i32, SRC_CHANNELS) {
            Ok(d) => Some(d),
            Err(err) => {
                tracing::warn!("Opus 解码器初始化失败（仍支持 ADPCM/PCM）: {err}");
                None
            }
        };
        let mut opus_pcm = vec![0f32; MAX_FRAME_SAMPLES * SRC_CHANNELS];
        let mut custom_pcm: Vec<f32> = Vec::with_capacity(2048);
        let mut logged_first = false;
        let mut pkts = 0u64;
        let mut window_min = 0.0f32;
        let mut window_max = 0.0f32;
        let mut last_stat = Instant::now();

        while !stop_dec.load(Ordering::Acquire) {
            let Some(packet) = rx.blocking_recv() else {
                break;
            };
            if packet.is_video || packet.payload.is_empty() {
                continue;
            }
            let payload = &packet.payload;
            let decoded_slice: Option<(&[f32], &'static str)> =
                if payload[0] == AUDIO_MAGIC_IMA_ADPCM && payload.len() >= 10 {
                    if decode_ima_adpcm_stereo(payload, &mut custom_pcm) {
                        Some((&custom_pcm[..], "IMA-ADPCM"))
                    } else {
                        None
                    }
                } else if payload[0] == AUDIO_MAGIC_PCM16 && payload.len() >= 5 {
                    if decode_pcm16_stereo(payload, &mut custom_pcm) {
                        Some((&custom_pcm[..], "PCM16"))
                    } else {
                        None
                    }
                } else if let Some(dec) = decoder.as_mut() {
                    match dec.decode(payload, MAX_FRAME_SAMPLES, &mut opus_pcm) {
                        Ok(frames) if frames > 0 => {
                            Some((&opus_pcm[..frames * SRC_CHANNELS], "Opus"))
                        }
                        Ok(_) => None,
                        Err(err) => {
                            tracing::debug!("Opus 解码失败: {err}");
                            None
                        }
                    }
                } else {
                    None
                };

            if let Some((samples, kind)) = decoded_slice {
                pkts += 1;
                for &s in samples.iter().step_by(4) {
                    if s < window_min {
                        window_min = s;
                    }
                    if s > window_max {
                        window_max = s;
                    }
                }
                if !logged_first {
                    logged_first = true;
                    tracing::info!(
                        kind,
                        samples = samples.len(),
                        min = format_args!("{window_min:.4}"),
                        max = format_args!("{window_max:.4}"),
                        "收到首个音频帧"
                    );
                }
                let out_sr = active_sr.load(Ordering::Relaxed).max(8000);
                let out_ch = active_ch.load(Ordering::Relaxed).max(1) as usize;
                let max_queue_samples = (out_sr as usize * out_ch) / 4;
                let q_len = {
                    let mut q = queue.lock().unwrap();
                    push_resampled(samples, out_sr, out_ch, &mut q, max_queue_samples);
                    q.len()
                };
                if last_stat.elapsed() >= Duration::from_secs(2) {
                    tracing::info!(
                        kind,
                        pkts,
                        min = format_args!("{window_min:.4}"),
                        max = format_args!("{window_max:.4}"),
                        muted = muted_log.load(Ordering::Relaxed),
                        cb_calls = cb_log.load(Ordering::Relaxed),
                        q_len,
                        "音频播放状态"
                    );
                    window_min = 0.0;
                    window_max = 0.0;
                    last_stat = Instant::now();
                }
            }
        }
    });

    Ok(AudioPlayer { stop, muted })
}
