pub mod d3d11_vp;
pub mod fallback;
pub mod mf_hw;
pub mod nvenc;
pub mod quality;

use pc_capture::CapturedGpuFrame;
use std::sync::atomic::{AtomicBool, Ordering};

/// 对端是否声明支持 H.264 High Profile。由会话层在 SDP 协商完成后写入。
/// 为 false 时硬件编码器必须退到 Base/Main：手机这类只协商了 Baseline 的解码器
/// 收到 CABAC/8x8 的 High Profile 码流会直接拒流（表现为连上即黑屏）。
static H264_HIGH_ALLOWED: AtomicBool = AtomicBool::new(true);

pub fn set_h264_high_allowed(allow: bool) {
    H264_HIGH_ALLOWED.store(allow, Ordering::Relaxed);
}

pub fn h264_high_allowed() -> bool {
    H264_HIGH_ALLOWED.load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodec {
    H265,
    H264,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderBackend {
    NvencH265,
    HardwareMfH265,
    NvencH264,
    HardwareMfH264,
    SoftwareH264,
}

impl EncoderBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NvencH265 => "NVENC_H265",
            Self::HardwareMfH265 => "MF_HW_H265",
            Self::NvencH264 => "NVENC_H264",
            Self::HardwareMfH264 => "MF_HW_H264",
            Self::SoftwareH264 => "SW_H264",
        }
    }

    pub fn codec(&self) -> VideoCodec {
        match self {
            Self::NvencH265 | Self::HardwareMfH265 => VideoCodec::H265,
            Self::NvencH264 | Self::HardwareMfH264 | Self::SoftwareH264 => VideoCodec::H264,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub width: u32,
    pub height: u32,
    pub fps: u8,
    pub bitrate_kbps: u32,
}

#[derive(Debug, Clone)]
pub struct EncodedPacket {    pub codec: VideoCodec,
    pub backend: EncoderBackend,
    pub is_keyframe: bool,
    pub pts_us: u64,
    /// Annex-B bitstream; IDR frames carry inline VPS/SPS/PPS (H.265) or SPS/PPS (H.264).
    pub data: Vec<u8>,
}

pub trait VideoEncoder: Send {
    fn backend(&self) -> EncoderBackend;
    fn adapter_name(&self) -> Option<String> {
        None
    }
    fn reconfigure(&mut self, cfg: EncoderConfig) -> anyhow::Result<()>;
    fn reconfigure_with_source(
        &mut self,
        _src_w: u32,
        _src_h: u32,
        cfg: EncoderConfig,
    ) -> anyhow::Result<()> {
        self.reconfigure(cfg)
    }
    fn force_next_keyframe(&mut self);
    fn encode_gpu_frame(&mut self, frame: &CapturedGpuFrame) -> anyhow::Result<Option<EncodedPacket>>;
}
