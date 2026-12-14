use crate::d3d11_vp::D3D11BgraToNv12Processor;
use crate::mf_hw::{probe_mf_hardware_encoder, MfHardwareEncoder};
use crate::nvenc::NvencHardwareEncoder;
use crate::{EncodedPacket, EncoderBackend, EncoderConfig, VideoCodec, VideoEncoder};
use openh264::encoder::{
    Encoder as OpenH264Enc, EncoderConfig as OpenH264Cfg, RateControlMode, UsageType,
};
use openh264::formats::YUVSlices;
use pc_capture::{CapturedFramePayload, CapturedGpuFrame, HybridCapturedFrame};
use tracing::{info, warn};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};

fn clean_gpu_name(raw: &str) -> String {
    raw.replace("(TM)", "")
        .replace("(R)", "")
        .replace("  ", " ")
        .trim()
        .to_string()
}

fn d3d11_adapter_name(dev: &ID3D11Device) -> Option<String> {
    let dxgi_dev = dev.cast::<IDXGIDevice>().ok()?;
    let adapter = unsafe { dxgi_dev.GetAdapter().ok()? };
    let desc = unsafe { adapter.GetDesc().ok()? };
    let len = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    Some(clean_gpu_name(&String::from_utf16_lossy(&desc.Description[..len])))
}

fn d3d11_adapter_luid(dev: &ID3D11Device) -> Option<u64> {
    let dxgi_dev = dev.cast::<IDXGIDevice>().ok()?;
    let adapter = unsafe { dxgi_dev.GetAdapter().ok()? };
    let desc = unsafe { adapter.GetDesc().ok()? };
    Some(((desc.AdapterLuid.HighPart as u32 as u64) << 32) | (desc.AdapterLuid.LowPart as u64))
}

fn create_d3d11_for_secondary_adapter(
    adapter: &IDXGIAdapter1,
) -> anyhow::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let flag_tries = [
        D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_CREATE_DEVICE_FLAG(0),
    ];
    let mut last_err = String::new();
    for flags in flag_tries {
        let mut dev: Option<ID3D11Device> = None;
        let mut ctx: Option<ID3D11DeviceContext> = None;
        let res = unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        };
        match (res, dev, ctx) {
            (Ok(()), Some(dev), Some(ctx)) => {
                unsafe {
                    if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                }
                return Ok((dev, ctx));
            }
            (Err(e), _, _) => {
                last_err = e.to_string();
            }
            _ => {}
        }
    }
    anyhow::bail!("D3D11CreateDevice on secondary GPU failed: {last_err}")
}

/// 当带视频输出的显示显卡本身没有硬件编码器（例如 R7 200 / GT 1030 / 亮机卡）时，
/// 枚举本机其余 NVIDIA 独立显卡/计算卡（例如带 3 路 NVENC 的 Tesla V100），
/// 通过「显示卡转 NV12 → 跨卡上传 → NVIDIA NVENC 硬编」卸载编码负载，避免跌落到 15fps CPU 软编。
fn try_cross_gpu_nvenc(
    cap_dev: &ID3D11Device,
    cap_ctx: &ID3D11DeviceContext,
    src_w: u32,
    src_h: u32,
    cfg: &EncoderConfig,
    codec: VideoCodec,
) -> Option<Box<dyn VideoEncoder>> {
    if !probe_nvenc_available() {
        return None;
    }
    let cap_luid = d3d11_adapter_luid(cap_dev).unwrap_or(0);
    let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1().ok()? };
    let mut idx = 0u32;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || desc.VendorId == 0x1414 {
            continue;
        }
        let luid = ((desc.AdapterLuid.HighPart as u32 as u64) << 32) | (desc.AdapterLuid.LowPart as u64);
        if luid == cap_luid || desc.VendorId != 0x10DE {
            continue;
        }
        let len = desc
            .Description
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(desc.Description.len());
        let name = clean_gpu_name(&String::from_utf16_lossy(&desc.Description[..len]));
        info!(
            adapter = %name,
            ?codec,
            "显示显卡无可用硬编，尝试跨卡卸载到副 NVIDIA 显卡 NVENC 硬编"
        );
        let (enc_dev, enc_ctx) = match create_d3d11_for_secondary_adapter(&adapter) {
            Ok(pair) => pair,
            Err(e) => {
                warn!(adapter = %name, error = %e, "副显卡创建 D3D11 设备失败，跳过");
                continue;
            }
        };
        match NvencHardwareEncoder::try_new_cross_gpu(
            cap_dev.clone(),
            cap_ctx.clone(),
            enc_dev,
            enc_ctx,
            src_w,
            src_h,
            cfg.clone(),
            codec,
        ) {
            Ok(enc) => return Some(Box::new(enc)),
            Err(e) => {
                warn!(adapter = %name, ?codec, error = %e, "副显卡跨卡 NVENC 初始化失败，继续尝试下一张");
            }
        }
    }
    None
}

/// 检查采集用的 D3D11 显示设备是否为「具备视频输出的 NVIDIA 显卡」。
/// Tesla V100 / A100 / P40 等计算卡装了 NVIDIA 驱动后磁盘上同样有 nvEncodeAPI64.dll，
/// 但既没有视频输出（EnumOutputs 失败）也没有 NVENC 硬编；而显示接在 Intel/AMD 核显或亮机卡上时，
/// 更不应该盲目调用 NVENC，应跳过直接交给与显示卡匹配的 MF 硬件编码器。
fn is_nvidia_display_adapter(dev: &ID3D11Device) -> bool {
    let Ok(dxgi_dev) = dev.cast::<IDXGIDevice>() else {
        return false;
    };
    let Ok(adapter) = (unsafe { dxgi_dev.GetAdapter() }) else {
        return false;
    };
    let Ok(desc) = (unsafe { adapter.GetDesc() }) else {
        return false;
    };
    let has_video_output = unsafe { adapter.EnumOutputs(0) }.is_ok();
    let name_len = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..name_len]);
    let is_nv = desc.VendorId == 0x10DE;
    info!(
        adapter = %name,
        vendor_id = format_args!("0x{:04X}", desc.VendorId),
        has_video_output,
        "检测到当前显示输出显卡"
    );
    is_nv && has_video_output
}

/// Returns true if the NVIDIA NVENC runtime DLL (`nvEncodeAPI64.dll`) is loadable on this host.
pub fn probe_nvenc_available() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::LoadLibraryW;

    unsafe {
        match LoadLibraryW(w!("nvEncodeAPI64.dll")) {
            Ok(hmod) if !hmod.is_invalid() => {
                let _ = FreeLibrary(hmod);
                true
            }
            _ => false,
        }
    }
}

/// Returns true if any D3D11 GPU hardware H.265/H.264 encoder (NVENC or AMD/Intel/NVIDIA Media Foundation MFT) is available.
pub fn probe_hardware_encoder_available() -> bool {
    probe_nvenc_available()
        || probe_mf_hardware_encoder(VideoCodec::H265)
        || probe_mf_hardware_encoder(VideoCodec::H264)
}

/// Returns true if a GPU H.265 hardware encoder (NVENC H.265 or Media Foundation HEVC MFT) is available.
pub fn probe_h265_hw_available() -> bool {
    probe_nvenc_available() || probe_mf_hardware_encoder(VideoCodec::H265)
}

/// Software H.264 fallback encoder using OpenH264.
/// Supports both D3D11 GPU texture readback and pure-CPU GDI BitBlt frames.
pub struct SoftwareH264Encoder {
    d3d11: Option<(ID3D11Device, ID3D11DeviceContext)>,
    src_w: u32,
    src_h: u32,
    vp: Option<D3D11BgraToNv12Processor>,
    enc: OpenH264Enc,
    bgra_buf: Vec<u8>,
    scaled_bgra: Vec<u8>,
    yuv_buf: Vec<u8>,
    cfg: EncoderConfig,
    force_idr: bool,
}

fn build_openh264_encoder(cfg: &EncoderConfig) -> anyhow::Result<OpenH264Enc> {
    let threads = std::thread::available_parallelism()
        .map(|n| n.get().clamp(4, 8) as u16)
        .unwrap_or(4);
    let oh_cfg = OpenH264Cfg::new()
        .usage_type(UsageType::CameraVideoRealTime)
        .rate_control_mode(RateControlMode::Bitrate)
        .max_frame_rate(cfg.fps as f32)
        .set_bitrate_bps(cfg.bitrate_kbps * 1000)
        .enable_skip_frame(false)
        .set_multiple_thread_idc(threads);
    Ok(OpenH264Enc::with_api_config(
        openh264::OpenH264API::from_source(),
        oh_cfg,
    )?)
}

impl SoftwareH264Encoder {
    pub fn new(
        d3d11: Option<(ID3D11Device, ID3D11DeviceContext)>,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> anyhow::Result<Self> {
        let vp = match d3d11.as_ref() {
            Some((dev, ctx)) => Some(D3D11BgraToNv12Processor::new(
                dev.clone(),
                ctx.clone(),
                src_w,
                src_h,
                cfg.width,
                cfg.height,
            )?),
            None => None,
        };
        let enc = build_openh264_encoder(&cfg)?;
        info!(
            src_w,
            src_h,
            dst_w = cfg.width,
            dst_h = cfg.height,
            fps = cfg.fps,
            bitrate_kbps = cfg.bitrate_kbps,
            "Software OpenH264 encoder initialized (ScreenContentRealTime)"
        );
        Ok(Self {
            d3d11,
            src_w,
            src_h,
            vp,
            enc,
            bgra_buf: Vec::new(),
            scaled_bgra: Vec::new(),
            yuv_buf: Vec::new(),
            cfg,
            force_idr: true,
        })
    }

    fn encode_i420_zero_copy(&mut self, w: usize, h: usize, pts_us: u64) -> anyhow::Result<Option<EncodedPacket>> {
        let y_len = w * h;
        let uv_len = (w / 2) * (h / 2);
        let y = &self.yuv_buf[..y_len];
        let u = &self.yuv_buf[y_len..y_len + uv_len];
        let v = &self.yuv_buf[y_len + uv_len..y_len + 2 * uv_len];

        if self.force_idr {
            self.enc.force_intra_frame();
            self.force_idr = false;
        }
        let yuv = YUVSlices::new((y, u, v), (w, h), (w, w / 2, w / 2));
        let bs = self.enc.encode(&yuv)?;
        let data = bs.to_vec();
        if data.is_empty() {
            return Ok(None);
        }
        let is_keyframe = matches!(
            bs.frame_type(),
            openh264::encoder::FrameType::IDR | openh264::encoder::FrameType::I
        );
        Ok(Some(EncodedPacket {
            codec: VideoCodec::H264,
            backend: EncoderBackend::SoftwareH264,
            is_keyframe,
            pts_us,
            data,
        }))
    }

    pub fn encode_cpu_bgra(
        &mut self,
        bgra: &[u8],
        src_w: u32,
        src_h: u32,
        pts_us: u64,
    ) -> anyhow::Result<Option<EncodedPacket>> {
        let dst_w = (self.cfg.width.max(2) + 1) & !1;
        let dst_h = (self.cfg.height.max(2) + 1) & !1;

        let input_slice: &[u8] = if src_w == dst_w && src_h == dst_h {
            bgra
        } else {
            scale_bgra_nearest(bgra, src_w as usize, src_h as usize, dst_w as usize, dst_h as usize, &mut self.scaled_bgra);
            &self.scaled_bgra
        };

        let (uw, uh) = (dst_w as usize, dst_h as usize);
        let y_len = uw * uh;
        let uv_len = (uw / 2) * (uh / 2);
        self.yuv_buf.resize(y_len + 2 * uv_len, 0);

        bgra_to_i420(input_slice, uw, uh, &mut self.yuv_buf);
        self.encode_i420_zero_copy(uw, uh, pts_us)
    }
}

impl VideoEncoder for SoftwareH264Encoder {
    fn backend(&self) -> EncoderBackend {
        EncoderBackend::SoftwareH264
    }

    fn reconfigure(&mut self, cfg: EncoderConfig) -> anyhow::Result<()> {
        self.reconfigure_with_source(self.src_w, self.src_h, cfg)
    }

    fn reconfigure_with_source(
        &mut self,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> anyhow::Result<()> {
        let size_changed = src_w != self.src_w
            || src_h != self.src_h
            || cfg.width != self.cfg.width
            || cfg.height != self.cfg.height;
        self.src_w = src_w;
        self.src_h = src_h;
        if size_changed {
            if let Some((dev, ctx)) = self.d3d11.as_ref() {
                self.vp = D3D11BgraToNv12Processor::new(
                    dev.clone(),
                    ctx.clone(),
                    src_w,
                    src_h,
                    cfg.width,
                    cfg.height,
                )
                .ok();
            }
        }
        self.enc = build_openh264_encoder(&cfg)?;
        self.cfg = cfg;
        self.force_idr = true;
        Ok(())
    }

    fn force_next_keyframe(&mut self) {
        self.force_idr = true;
    }

    fn encode_gpu_frame(&mut self, frame: &CapturedGpuFrame) -> anyhow::Result<Option<EncodedPacket>> {
        if let Some(vp) = self.vp.as_mut() {
            if let Ok((w, h)) = vp.readback_scaled_nv12_to_i420(&frame.texture, &mut self.yuv_buf) {
                return self.encode_i420_zero_copy(w as usize, h as usize, frame.timestamp_us);
            }
            let (w, h) = vp.readback_bgra_to_cpu(&frame.texture, &mut self.bgra_buf)?;
            let mut owned = std::mem::take(&mut self.bgra_buf);
            let res = self.encode_cpu_bgra(&owned, w, h, frame.timestamp_us);
            owned.clear();
            self.bgra_buf = owned;
            return res;
        }
        anyhow::bail!("D3D11 VideoProcessor not available for GPU readback")
    }
}

fn scale_bgra_nearest(
    src: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    out: &mut Vec<u8>,
) {
    out.resize(dst_w * dst_h * 4, 0);
    for dy in 0..dst_h {
        let sy = (dy * src_h) / dst_h;
        for dx in 0..dst_w {
            let sx = (dx * src_w) / dst_w;
            let sp = (sy * src_w + sx) * 4;
            let dp = (dy * dst_w + dx) * 4;
            out[dp..dp + 4].copy_from_slice(&src[sp..sp + 4]);
        }
    }
}

/// Converts packed BGRA8888 to planar I420 (BT.601 integer approximation).
pub fn bgra_to_i420(bgra: &[u8], w: usize, h: usize, out: &mut [u8]) {
    let y_plane_end = w * h;
    let u_plane_end = y_plane_end + (w / 2) * (h / 2);
    let (y_plane, rest) = out.split_at_mut(y_plane_end);
    let (u_plane, v_plane) = rest.split_at_mut(u_plane_end - y_plane_end);

    for row in 0..h {
        for col in 0..w {
            let p = (row * w + col) * 4;
            let b = bgra[p] as i32;
            let g = bgra[p + 1] as i32;
            let r = bgra[p + 2] as i32;
            let y = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[row * w + col] = y.clamp(0, 255) as u8;

            if (row & 1) == 0 && (col & 1) == 0 {
                let u = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
                let v = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
                let uv_idx = (row / 2) * (w / 2) + (col / 2);
                u_plane[uv_idx] = u.clamp(0, 255) as u8;
                v_plane[uv_idx] = v.clamp(0, 255) as u8;
            }
        }
    }
}

/// 混合编码管理器：
/// - GPU 帧优先走 NVENC H.265 -> NVENC H.264 -> OpenH264 软编（3 帧连续失败自动降级）
/// - GDI BitBlt CPU 降级帧直接走内置 OpenH264 软编，确保锁屏/UAC 画面不断流
pub struct AdaptiveEncoderManager {
    d3d11: Option<(ID3D11Device, ID3D11DeviceContext)>,
    src_w: u32,
    src_h: u32,
    cfg: EncoderConfig,
    active_hw: Option<Box<dyn VideoEncoder>>,
    cpu_fallback: SoftwareH264Encoder,
    consecutive_errors: u32,
}

impl AdaptiveEncoderManager {
    pub fn new_with_preference(
        d3d11: Option<(ID3D11Device, ID3D11DeviceContext)>,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
        prefer_h265: bool,
    ) -> anyhow::Result<Self> {
        let cpu_fallback = SoftwareH264Encoder::new(d3d11.clone(), src_w, src_h, cfg.clone())?;

        let active_hw: Option<Box<dyn VideoEncoder>> = match d3d11.clone() {
            Some((dev, ctx)) if prefer_h265 => {
                Self::try_hw_h265(dev.clone(), ctx.clone(), src_w, src_h, cfg.clone())
                    .or_else(|| Self::try_hw_h264(dev, ctx, src_w, src_h, cfg.clone()))
            }
            Some((dev, ctx)) => Self::try_hw_h264(dev, ctx, src_w, src_h, cfg.clone()),
            None => None,
        };

        Ok(Self {
            d3d11,
            src_w,
            src_h,
            cfg,
            active_hw,
            cpu_fallback,
            consecutive_errors: 0,
        })
    }

    fn try_hw_h265(
        dev: ID3D11Device,
        ctx: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> Option<Box<dyn VideoEncoder>> {
        if probe_nvenc_available() && is_nvidia_display_adapter(&dev) {
            match NvencHardwareEncoder::try_new(dev.clone(), ctx.clone(), src_w, src_h, cfg.clone(), VideoCodec::H265) {
                Ok(enc) => return Some(Box::new(enc)),
                Err(e) => warn!("NVENC H.265 init failed ({e}); trying Windows MF Hardware H.265"),
            }
        }
        match MfHardwareEncoder::try_new(dev.clone(), ctx.clone(), src_w, src_h, cfg.clone(), VideoCodec::H265) {
            Ok(enc) => Some(Box::new(enc)),
            Err(e) => {
                warn!("Windows MF Hardware H.265 init failed ({e}); trying cross-GPU NVENC H.265");
                try_cross_gpu_nvenc(&dev, &ctx, src_w, src_h, &cfg, VideoCodec::H265)
            }
        }
    }

    fn try_hw_h264(
        dev: ID3D11Device,
        ctx: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> Option<Box<dyn VideoEncoder>> {
        if probe_nvenc_available() && is_nvidia_display_adapter(&dev) {
            match NvencHardwareEncoder::try_new(dev.clone(), ctx.clone(), src_w, src_h, cfg.clone(), VideoCodec::H264) {
                Ok(enc) => return Some(Box::new(enc)),
                Err(e) => warn!("NVENC H.264 init failed ({e}); trying Windows MF Hardware H.264"),
            }
        }
        match MfHardwareEncoder::try_new(dev.clone(), ctx.clone(), src_w, src_h, cfg.clone(), VideoCodec::H264) {
            Ok(enc) => Some(Box::new(enc)),
            Err(e) => {
                warn!("Windows MF Hardware H.264 init failed ({e}); trying cross-GPU NVENC H.264");
                try_cross_gpu_nvenc(&dev, &ctx, src_w, src_h, &cfg, VideoCodec::H264)
            }
        }
    }

    pub fn backend(&self) -> EncoderBackend {
        self.active_hw
            .as_ref()
            .map(|e| e.backend())
            .unwrap_or(EncoderBackend::SoftwareH264)
    }

    /// 返回当前运行编码的显卡名称（软编时返回 "CPU"；跨卡硬编时返回实际编码显卡名）。
    pub fn adapter_name(&self) -> String {
        let Some(hw) = self.active_hw.as_ref() else {
            return "CPU".to_string();
        };
        if let Some(name) = hw.adapter_name() {
            return name;
        }
        self.d3d11
            .as_ref()
            .and_then(|(dev, _)| d3d11_adapter_name(dev))
            .unwrap_or_else(|| "GPU".to_string())
    }

    pub fn force_keyframe(&mut self) {
        if let Some(hw) = self.active_hw.as_mut() {
            hw.force_next_keyframe();
        }
        self.cpu_fallback.force_next_keyframe();
    }

    pub fn force_software_h264(&mut self) {
        if let Some(hw) = self.active_hw.as_ref() {
            if hw.backend().codec() == VideoCodec::H264 {
                hw.backend();
                self.force_keyframe();
                return;
            }
        }
        // Remote SDP requires H.264: try GPU Hardware H.264 (NVENC/AMD/Intel MFT) first before SW H.264
        self.active_hw = self.d3d11.clone().and_then(|(dev, ctx)| {
            Self::try_hw_h264(dev, ctx, self.src_w, self.src_h, self.cfg.clone())
        });
        info!(backend = self.backend().as_str(), "Switched active encoder to H.264");
        self.force_keyframe();
    }

    pub fn reconfigure(&mut self, cfg: EncoderConfig) -> anyhow::Result<()> {
        self.reconfigure_with_source(self.src_w, self.src_h, cfg)
    }

    pub fn reconfigure_with_source(
        &mut self,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> anyhow::Result<()> {
        self.src_w = src_w;
        self.src_h = src_h;
        self.cfg = cfg.clone();
        self.cpu_fallback
            .reconfigure_with_source(src_w, src_h, cfg.clone())?;
        if let Some(hw) = self.active_hw.as_mut() {
            if let Err(err) = hw.reconfigure_with_source(src_w, src_h, cfg.clone()) {
                warn!("HW encoder reconfigure failed ({err}); falling back for {}x{}@{}fps", cfg.width, cfg.height, cfg.fps);
                self.degrade_hw_step();
            }
        }
        Ok(())
    }

    pub fn encode_hybrid(&mut self, frame: &HybridCapturedFrame) -> anyhow::Result<Option<EncodedPacket>> {
        match &frame.payload {
            CapturedFramePayload::Cpu(cpu) => {
                self.cpu_fallback
                    .encode_cpu_bgra(&cpu.bgra, cpu.width, cpu.height, cpu.timestamp_us)
            }
            CapturedFramePayload::Gpu(gpu) => {
                if gpu.width != self.src_w || gpu.height != self.src_h {
                    let _ = self.reconfigure_with_source(gpu.width, gpu.height, self.cfg.clone());
                }
                if let Some(hw) = self.active_hw.as_mut() {
                    match hw.encode_gpu_frame(gpu) {
                        Ok(pkt) => {
                            self.consecutive_errors = 0;
                            return Ok(pkt);
                        }
                        Err(err) => {
                            self.consecutive_errors += 1;
                            if self.consecutive_errors >= 3 {
                                self.degrade_hw_step();
                                self.consecutive_errors = 0;
                            } else {
                                return Err(err);
                            }
                        }
                    }
                }
                self.cpu_fallback.encode_gpu_frame(gpu)
            }
        }
    }

    fn degrade_hw_step(&mut self) {
        let Some(current) = self.active_hw.as_ref().map(|e| e.backend()) else {
            return;
        };
        match current {
            EncoderBackend::NvencH265 | EncoderBackend::HardwareMfH265 => {
                warn!("Degrading encoder: HW H265 -> HW H264/SoftwareH264");
                self.active_hw = self.d3d11.clone().and_then(|(dev, ctx)| {
                    Self::try_hw_h264(dev, ctx, self.src_w, self.src_h, self.cfg.clone())
                });
            }
            EncoderBackend::NvencH264 | EncoderBackend::HardwareMfH264 => {
                warn!("Degrading encoder: HW H264 -> SoftwareH264");
                self.active_hw = None;
            }
            EncoderBackend::SoftwareH264 => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_h264_encodes_cpu_bgra_frame() {
        let cfg = EncoderConfig {
            width: 320,
            height: 240,
            fps: 30,
            bitrate_kbps: 800,
        };
        let mut enc = SoftwareH264Encoder::new(None, 320, 240, cfg).unwrap();
        let fake_bgra = vec![128u8; 320 * 240 * 4];
        let pkt = enc
            .encode_cpu_bgra(&fake_bgra, 320, 240, 0)
            .unwrap()
            .expect("keyframe packet expected");
        assert_eq!(pkt.codec, VideoCodec::H264);
        assert!(pkt.is_keyframe);
        assert!(!pkt.data.is_empty());

        enc.reconfigure(EncoderConfig {
            width: 640,
            height: 360,
            fps: 30,
            bitrate_kbps: 1200,
        })
        .unwrap();
        let pkt2 = enc
            .encode_cpu_bgra(&fake_bgra, 320, 240, 33_333)
            .unwrap()
            .expect("reconfigured keyframe expected");
        assert!(pkt2.is_keyframe);

        // Verify NV12 -> I420 unpack layout (4x2 with pitch=8)
        let mut nv12 = vec![0u8; 8 * 3];
        nv12[0..4].copy_from_slice(&[10, 11, 12, 13]);
        nv12[8..12].copy_from_slice(&[20, 21, 22, 23]);
        nv12[16..20].copy_from_slice(&[100, 200, 101, 201]);
        let mut i420 = vec![0u8; 12];
        crate::d3d11_vp::unpack_nv12_to_i420(&nv12, 8, 4, 2, &mut i420);
        assert_eq!(&i420[..8], &[10, 11, 12, 13, 20, 21, 22, 23]);
        assert_eq!(&i420[8..10], &[100, 101]);
        assert_eq!(&i420[10..12], &[200, 201]);
    }
}
