use opus_rs::{Application, OpusEncoder};
use pc_webrtc::RtcPeerSession;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{info, warn};
use windows::core::GUID;
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
    MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

const TARGET_SAMPLE_RATE: u32 = 48_000;
const TARGET_CHANNELS: usize = 2;
const OPUS_FRAME_SAMPLES_PER_CH: usize = 960; // 20 ms @ 48 kHz
const OPUS_FRAME_FLOATS: usize = OPUS_FRAME_SAMPLES_PER_CH * TARGET_CHANNELS;
const WAVE_FORMAT_PCM_TAG: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT_TAG: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE_TAG: u16 = 0xFFFE;
const GUID_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const GUID_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopbackSampleFormat {
    Float32,
    Pcm16,
}

/// Starts Windows WASAPI system audio loopback capture + pure-Rust Opus encoding + WebRTC RTP sender.
pub fn spawn_audio_capture_task(
    rt_handle: tokio::runtime::Handle,
    peer: Arc<RtcPeerSession>,
    stop_flag: Arc<AtomicBool>,
) {
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(16);
    let stop_tx = stop_flag.clone();

    std::thread::Builder::new()
        .name("wasapi-loopback-opus".to_string())
        .spawn(move || {
            let mut encoder = match OpusEncoder::new(
                TARGET_SAMPLE_RATE as i32,
                TARGET_CHANNELS,
                Application::RestrictedLowDelay,
            ) {
                Ok(mut enc) => {
                    enc.bitrate_bps = 128_000;
                    enc.complexity = 5;
                    enc
                }
                Err(err) => {
                    warn!("Opus encoder init failed: {err}; audio streaming disabled");
                    return;
                }
            };

            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }

            while !stop_tx.load(Ordering::Relaxed) {
                match run_wasapi_loopback_session(&stop_tx, &mut encoder, &tx) {
                    Ok(()) => break,
                    Err(err) => {
                        if stop_tx.load(Ordering::Relaxed) {
                            break;
                        }
                        warn!("WASAPI loopback session interrupted ({err}); retrying in 500ms");
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }

            unsafe {
                CoUninitialize();
            }
            info!("WASAPI audio capture thread exited");
        })
        .expect("spawn audio capture thread");

    rt_handle.spawn(async move {
        while let Some(pkt) = rx.recv().await {
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            if let Err(err) = peer
                .send_audio_packet(&pkt, OPUS_FRAME_SAMPLES_PER_CH as u32)
                .await
            {
                warn!("send_audio_packet failed: {err}");
            }
        }
    });
}

fn run_wasapi_loopback_session(
    stop_flag: &AtomicBool,
    encoder: &mut OpusEncoder,
    tx: &mpsc::Sender<Vec<u8>>,
) -> anyhow::Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device: IMMDevice = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let audio_client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;

        let mix_ptr = audio_client.GetMixFormat()?;
        if mix_ptr.is_null() {
            anyhow::bail!("GetMixFormat returned null");
        }

        let parsed = parse_wave_format(mix_ptr);
        let (in_rate, in_channels, fmt) = match parsed {
            Ok(v) => v,
            Err(e) => {
                CoTaskMemFree(Some(mix_ptr as *const _));
                return Err(e);
            }
        };

        let init_res = audio_client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            400_000, // 40 ms shared ring buffer (in 100ns units)
            0,
            mix_ptr,
            None,
        );
        CoTaskMemFree(Some(mix_ptr as *const _));
        init_res?;

        let capture_client: IAudioCaptureClient = audio_client.GetService()?;
        audio_client.Start()?;
        info!(
            in_rate,
            in_channels,
            ?fmt,
            "Initialized Windows WASAPI loopback audio capture -> Opus 48kHz stereo"
        );

        let mut pending_stereo: Vec<f32> = Vec::with_capacity(OPUS_FRAME_FLOATS * 4);
        let mut resampler = LinearStereoResampler::new(in_rate, TARGET_SAMPLE_RATE);
        let mut opus_out = [0u8; 1276];
        let mut silence_frames_sent = 0u32;

        while !stop_flag.load(Ordering::Relaxed) {
            let packet_frames = match capture_client.GetNextPacketSize() {
                Ok(n) => n,
                Err(e) if e.code().0 == AUDCLNT_E_DEVICE_INVALIDATED => {
                    let _ = audio_client.Stop();
                    anyhow::bail!("Default audio endpoint invalidated");
                }
                Err(e) => {
                    let _ = audio_client.Stop();
                    return Err(e.into());
                }
            };

            if packet_frames == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }

            loop {
                let next_sz = capture_client.GetNextPacketSize().unwrap_or(0);
                if next_sz == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames: u32 = 0;
                let mut flags: u32 = 0;
                if let Err(e) = capture_client.GetBuffer(
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    None,
                    None,
                ) {
                    if e.code().0 == AUDCLNT_E_DEVICE_INVALIDATED {
                        let _ = audio_client.Stop();
                        anyhow::bail!("Default audio endpoint invalidated");
                    }
                    break;
                }

                let is_silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                if num_frames > 0 {
                    if is_silent || data_ptr.is_null() {
                        if silence_frames_sent < 5 {
                            resampler.push_silence(num_frames as usize, &mut pending_stereo);
                        }
                    } else {
                        silence_frames_sent = 0;
                        let stereo = decode_to_stereo_f32(
                            data_ptr,
                            num_frames as usize,
                            in_channels,
                            fmt,
                        );
                        resampler.push_interleaved(&stereo, &mut pending_stereo);
                    }
                }
                let _ = capture_client.ReleaseBuffer(num_frames);

                while pending_stereo.len() >= OPUS_FRAME_FLOATS {
                    let frame: Vec<f32> = pending_stereo.drain(..OPUS_FRAME_FLOATS).collect();
                    let all_silent = frame.iter().all(|&s| s.abs() < 1e-6);
                    if all_silent {
                        if silence_frames_sent >= 5 {
                            continue;
                        }
                        silence_frames_sent += 1;
                    } else {
                        silence_frames_sent = 0;
                    }

                    if let Ok(len) = encoder.encode(&frame, OPUS_FRAME_SAMPLES_PER_CH, &mut opus_out) {
                        if len > 0 {
                            let _ = tx.try_send(opus_out[..len].to_vec());
                        }
                    }
                }
            }
        }

        let _ = audio_client.Stop();
        Ok(())
    }
}

unsafe fn parse_wave_format(
    fmt_ptr: *const WAVEFORMATEX,
) -> anyhow::Result<(u32, usize, LoopbackSampleFormat)> {
    let wf = std::ptr::read_unaligned(fmt_ptr);
    let tag = wf.wFormatTag;
    let rate = wf.nSamplesPerSec;
    let channels = wf.nChannels.max(1) as usize;
    let bits = wf.wBitsPerSample;

    if tag == WAVE_FORMAT_IEEE_FLOAT_TAG && bits == 32 {
        return Ok((rate, channels, LoopbackSampleFormat::Float32));
    }
    if tag == WAVE_FORMAT_PCM_TAG && bits == 16 {
        return Ok((rate, channels, LoopbackSampleFormat::Pcm16));
    }
    if tag == WAVE_FORMAT_EXTENSIBLE_TAG
        && (wf.cbSize as usize) + size_of::<WAVEFORMATEX>() >= size_of::<WAVEFORMATEXTENSIBLE>()
    {
        let ext = std::ptr::read_unaligned(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
        let sub = ext.SubFormat;
        if sub == GUID_SUBTYPE_IEEE_FLOAT && bits == 32 {
            return Ok((rate, channels, LoopbackSampleFormat::Float32));
        }
        if sub == GUID_SUBTYPE_PCM && bits == 16 {
            return Ok((rate, channels, LoopbackSampleFormat::Pcm16));
        }
    }
    anyhow::bail!("Unsupported WASAPI format: tag=0x{tag:04x} bits={bits} ch={channels} rate={rate}")
}

unsafe fn decode_to_stereo_f32(
    data_ptr: *const u8,
    frames: usize,
    channels: usize,
    fmt: LoopbackSampleFormat,
) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    match fmt {
        LoopbackSampleFormat::Float32 => {
            let samples = std::slice::from_raw_parts(data_ptr as *const f32, frames * channels);
            for frame in samples.chunks_exact(channels) {
                let (l, r) = downmix_frame_to_stereo(frame);
                out.push(l);
                out.push(r);
            }
        }
        LoopbackSampleFormat::Pcm16 => {
            let samples = std::slice::from_raw_parts(data_ptr as *const i16, frames * channels);
            for frame in samples.chunks_exact(channels) {
                let f = [
                    frame[0] as f32 / 32768.0,
                    frame.get(1).copied().unwrap_or(frame[0]) as f32 / 32768.0,
                ];
                out.push(f[0]);
                out.push(f[1]);
            }
        }
    }
    out
}

fn downmix_frame_to_stereo(frame: &[f32]) -> (f32, f32) {
    match frame.len() {
        0 => (0.0, 0.0),
        1 => (frame[0].clamp(-1.0, 1.0), frame[0].clamp(-1.0, 1.0)),
        2 => (frame[0].clamp(-1.0, 1.0), frame[1].clamp(-1.0, 1.0)),
        _ => {
            // 5.1/7.1 layout: FL, FR, C, LFE, SL, SR... mix center slightly into L/R.
            let c = frame[2] * 0.707;
            let l = (frame[0] + c).clamp(-1.0, 1.0);
            let r = (frame[1] + c).clamp(-1.0, 1.0);
            (l, r)
        }
    }
}

struct LinearStereoResampler {
    in_rate: u32,
    out_rate: u32,
    phase: f64,
    prev_l: f32,
    prev_r: f32,
    has_prev: bool,
}

impl LinearStereoResampler {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(8000),
            out_rate: out_rate.max(8000),
            phase: 0.0,
            prev_l: 0.0,
            prev_r: 0.0,
            has_prev: false,
        }
    }

    fn push_silence(&mut self, in_frames: usize, out: &mut Vec<f32>) {
        if self.in_rate == self.out_rate {
            out.resize(out.len() + in_frames * 2, 0.0);
            self.prev_l = 0.0;
            self.prev_r = 0.0;
            self.has_prev = true;
            return;
        }
        let silent = vec![0.0f32; in_frames * 2];
        self.push_interleaved(&silent, out);
    }

    fn push_interleaved(&mut self, stereo_in: &[f32], out: &mut Vec<f32>) {
        if self.in_rate == self.out_rate {
            out.extend_from_slice(stereo_in);
            if stereo_in.len() >= 2 {
                self.prev_l = stereo_in[stereo_in.len() - 2];
                self.prev_r = stereo_in[stereo_in.len() - 1];
                self.has_prev = true;
            }
            return;
        }
        let step = (self.in_rate as f64) / (self.out_rate as f64);
        let in_frames = stereo_in.len() / 2;
        if in_frames == 0 {
            return;
        }
        for frame in stereo_in.chunks_exact(2) {
            let cur_l = frame[0];
            let cur_r = frame[1];
            if !self.has_prev {
                self.prev_l = cur_l;
                self.prev_r = cur_r;
                self.has_prev = true;
            }
            while self.phase < 1.0 {
                let t = self.phase as f32;
                out.push(self.prev_l + (cur_l - self.prev_l) * t);
                out.push(self.prev_r + (cur_r - self.prev_r) * t);
                self.phase += step;
            }
            self.phase -= 1.0;
            self.prev_l = cur_l;
            self.prev_r = cur_r;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_rs::OpusDecoder;

    #[test]
    fn resampler_and_pure_rust_opus_encode_roundtrip() {
        let mut resampler = LinearStereoResampler::new(44_100, 48_000);
        let mut stereo_in = Vec::with_capacity(4410 * 2);
        for i in 0..4410 {
            let t = i as f32 / 44_100.0;
            let v = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.4;
            stereo_in.push(v);
            stereo_in.push(v);
        }
        let mut out_48k = Vec::new();
        resampler.push_interleaved(&stereo_in, &mut out_48k);
        let out_frames = out_48k.len() / 2;
        assert!((out_frames as i32 - 4800).abs() <= 4, "got {out_frames} frames");

        let mut enc = OpusEncoder::new(48_000, 2, Application::RestrictedLowDelay).unwrap();
        enc.bitrate_bps = 128_000;
        let mut pkt = [0u8; 1276];
        let n = enc.encode(&out_48k[..OPUS_FRAME_FLOATS], OPUS_FRAME_SAMPLES_PER_CH, &mut pkt).unwrap();
        assert!(n > 2);

        let mut dec = OpusDecoder::new(48_000, 2).unwrap();
        let mut pcm = [0f32; OPUS_FRAME_FLOATS];
        let dec_samples = dec.decode(&pkt[..n], OPUS_FRAME_SAMPLES_PER_CH, &mut pcm).unwrap();
        assert_eq!(dec_samples, OPUS_FRAME_SAMPLES_PER_CH);
    }
}
