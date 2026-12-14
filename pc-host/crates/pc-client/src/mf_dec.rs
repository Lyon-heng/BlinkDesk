//! Windows Media Foundation + D3D11VA 硬件 H.264 解码器。
//!
//! 相比 `openh264` 软解：
//! 1. 解码卸载到 GPU（NVDEC / AMD VCN / Intel QSV），1080p/2K 几乎零 CPU 占用；
//! 2. 开启 `CODECAPI_AVLowLatencyMode` / `MF_LOW_LATENCY`，关闭内部重排缓冲，来一帧吐一帧；
//! 3. D3D11VA 输出的 GPU NV12 纹理直接经 `ID3D11VideoProcessor` 在 GPU 上做 BT.709 Studio → BGRA Full
//!    色彩转换并裁切掉 16 字节对齐余边（如 1920×1088 → 1920×1080），最后经 staging 纹理回读。
//! 4. 若当前机器无硬解能力（如虚拟机/精简版系统），自动退回 MF 软解缓冲或由上层回退 `openh264`。

use std::ptr::null_mut;

use anyhow::{bail, Context, Result};
use windows::core::{s, GUID, Interface, PCSTR};
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11PixelShader, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader, ID3D11VideoContext, ID3D11VideoContext1,
    ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BUFFER_DESC,
    D3D11_COMPARISON_NEVER, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_DECODER_PROFILE_H264_VLD_FGT,
    D3D11_DECODER_PROFILE_H264_VLD_NOFGT, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0, D3D11_SUBRESOURCE_DATA,
    D3D11_TEX2D_SRV, D3D11_TEX2D_VPIV, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE, D3D11_USAGE_STAGING,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_QUALITY, D3D11_VIEWPORT,
    D3D11_VPIV_DIMENSION, D3D11_VPIV_DIMENSION_TEXTURE2D, D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12,
    DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType, IMFSample,
    IMFTransform, MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFMediaType_Video, MFShutdown, MFStartup, MFVideoArea, MFVideoFormat_H264,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, CODECAPI_AVLowLatencyMode,
    MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE,
    MF_SA_D3D11_AWARE, MF_VERSION, MFSTARTUP_NOSOCKET,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

/// Microsoft H.264 Video Decoder MFT (`msmpeg2vdec.dll`)，Windows 10/11 原生内置，支持 D3D11VA 硬解。
const CLSID_MSH264_DECODER_MFT: GUID = GUID::from_u128(0x62ce7e72_4c71_4d20_b15d_452831a87d9d);

fn clean_adapter_name(desc: &windows::Win32::Graphics::Dxgi::DXGI_ADAPTER_DESC1) -> String {
    let len = desc
        .Description
        .iter()
        .position(|&ch| ch == 0)
        .unwrap_or(desc.Description.len());
    let raw = String::from_utf16_lossy(&desc.Description[..len]);
    raw.replace("(TM)", "")
        .replace("(R)", "")
        .replace("  ", " ")
        .trim()
        .to_string()
}

fn adapter_luid_u64(luid: windows::Win32::Foundation::LUID) -> u64 {
    ((luid.HighPart as u32 as u64) << 32) | (luid.LowPart as u64)
}

fn device_supports_h264_decode(dev: &ID3D11Device) -> (bool, bool) {
    let Ok(video_dev) = dev.cast::<ID3D11VideoDevice>() else {
        return (false, false);
    };
    let count = unsafe { video_dev.GetVideoDecoderProfileCount() };
    let mut has_h264 = false;
    for i in 0..count {
        if let Ok(profile) = unsafe { video_dev.GetVideoDecoderProfile(i) } {
            if profile == D3D11_DECODER_PROFILE_H264_VLD_NOFGT
                || profile == D3D11_DECODER_PROFILE_H264_VLD_FGT
            {
                has_h264 = true;
                break;
            }
        }
    }
    if !has_h264 {
        tracing::info!(profile_count = count, "D3D11VideoDevice 未列出 H.264 VLD 硬解档位");
        return (false, false);
    }
    let probe_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
        InputWidth: 1920,
        InputHeight: 1080,
        OutputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
        OutputWidth: 1920,
        OutputHeight: 1080,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
    };
    let has_vp = unsafe { video_dev.CreateVideoProcessorEnumerator(&probe_desc) }.is_ok();
    (true, has_vp)
}

#[derive(Clone, Debug)]
pub struct DecodeGpuOption {
    pub key: String,
    pub dxgi_index: u32,
    pub name: String,
    pub vram_mb: usize,
    pub h264_hw: bool,
}

struct RankedAdapter {
    dxgi_idx: u32,
    adapter: IDXGIAdapter1,
    name: String,
    vram_bytes: usize,
    has_output: bool,
}

fn collect_ranked_adapters(preferred_idx: Option<u32>) -> Vec<RankedAdapter> {
    let mut candidates: Vec<(RankedAdapter, u32)> = Vec::new();
    let mut hp_ranks: std::collections::HashMap<u64, u32> = std::collections::HashMap::new();

    if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
            let mut hp_idx = 0u32;
            while let Ok(adapter) = unsafe {
                factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    hp_idx,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            } {
                if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                    hp_ranks.entry(adapter_luid_u64(desc.AdapterLuid)).or_insert(hp_idx);
                }
                hp_idx += 1;
            }
        }

        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
            let cur_idx = idx;
            idx += 1;
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let is_sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || desc.VendorId == 0x1414;
            if is_sw {
                continue;
            }
            let has_output = unsafe { adapter.EnumOutputs(0) }.is_ok();
            let name = clean_adapter_name(&desc);
            let luid = adapter_luid_u64(desc.AdapterLuid);
            let hp_rank = *hp_ranks.get(&luid).unwrap_or(&(1000 + cur_idx));
            let vram_bytes = desc.DedicatedVideoMemory;
            tracing::info!(
                dxgi_index = cur_idx,
                vram_mb = vram_bytes / (1024 * 1024),
                has_output,
                hp_rank,
                adapter = %name,
                "发现硬件显卡候选"
            );
            candidates.push((
                RankedAdapter {
                    dxgi_idx: cur_idx,
                    adapter,
                    name,
                    vram_bytes,
                    has_output,
                },
                hp_rank,
            ));
        }
    }

    // 默认优先大显存高性能独立显卡（例如 16GB Tesla V100 优先于 1~2GB 亮机卡），同档再按 HIGH_PERFORMANCE 序。
    candidates.sort_by(|(a, a_hp), (b, b_hp)| {
        b.vram_bytes
            .cmp(&a.vram_bytes)
            .then_with(|| a_hp.cmp(b_hp))
            .then_with(|| a.dxgi_idx.cmp(&b.dxgi_idx))
    });

    let mut ranked: Vec<RankedAdapter> = candidates.into_iter().map(|(c, _)| c).collect();
    if let Some(pref_idx) = preferred_idx.or_else(|| {
        std::env::var("PC_CLIENT_GPU_INDEX")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
    }) {
        if let Some(pos) = ranked.iter().position(|c| c.dxgi_idx == pref_idx) {
            let item = ranked.remove(pos);
            ranked.insert(0, item);
        }
    }
    ranked
}

fn create_d3d11_video_device(
    adapter: &IDXGIAdapter1,
) -> std::result::Result<(ID3D11Device, ID3D11DeviceContext), windows::core::Error> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut dev = None;
    let mut ctx = None;
    let primary_flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let res = unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            primary_flags,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev),
            None,
            Some(&mut ctx),
        )
    };
    if res.is_ok() {
        if let (Some(d), Some(c)) = (dev, ctx) {
            return Ok((d, c));
        }
    }
    let mut dev2 = None;
    let mut ctx2 = None;
    unsafe {
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut dev2),
            None,
            Some(&mut ctx2),
        )?;
    }
    Ok((dev2.unwrap(), ctx2.unwrap()))
}

/// 列出本机（控制端）可用于视频解码的硬件显卡列表（按大显存/高性能排序）。
pub fn list_decode_gpu_options() -> Vec<DecodeGpuOption> {
    let ranked = collect_ranked_adapters(None);
    let mut out = Vec::with_capacity(ranked.len());
    for c in ranked {
        let h264_hw = create_d3d11_video_device(&c.adapter)
            .map(|(d, _)| device_supports_h264_decode(&d).0)
            .unwrap_or(false);
        out.push(DecodeGpuOption {
            key: format!("dxgi:{}", c.dxgi_idx),
            dxgi_index: c.dxgi_idx,
            name: c.name,
            vram_mb: c.vram_bytes / (1024 * 1024),
            h264_hw,
        });
    }
    out
}

/// 枚举并排序具备 D3D11VA H.264 硬解能力的硬件显卡。
///
/// 注意：Windows DXGI `EnumAdapters1(0)` 会强制把「接了主显示器的显卡」（如 R7 200 亮机卡）排在 0 号位，
/// 与任务管理器的 GPU0/GPU1 编号并不一致。因此这里结合 `IDXGIFactory6(HIGH_PERFORMANCE)` 与
/// 显存大小（`DedicatedVideoMemory` 降序），把 Tesla V100 / 独立高性能显卡排到最前面，
/// 不因缺少直连显示器输出而跳过计算卡/无头独显。
fn enumerate_decode_d3d11_devices(
    preferred_idx: Option<u32>,
) -> (Vec<(u32, ID3D11Device, ID3D11DeviceContext, String)>, Option<String>) {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let flags = D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT;
    let candidates = collect_ranked_adapters(preferred_idx);

    let mut result = Vec::new();
    let mut preferred_reject_reason: Option<String> = None;
    for c in candidates {
        let is_preferred = preferred_idx == Some(c.dxgi_idx);
        let (d, cx) = match create_d3d11_video_device(&c.adapter) {
            Ok(pair) => pair,
            Err(err) => {
                tracing::warn!(dxgi_index = c.dxgi_idx, adapter = %c.name, error = %err, "D3D11CreateDevice 失败，跳过此显卡");
                if is_preferred {
                    preferred_reject_reason = Some(format!("{} 创建 D3D11 设备失败", c.name));
                }
                continue;
            }
        };
        let (has_h264, has_vp) = device_supports_h264_decode(&d);
        if !has_h264 {
            tracing::warn!(
                dxgi_index = c.dxgi_idx,
                adapter = %c.name,
                has_output = c.has_output,
                "此显卡不支持 D3D11VA H.264 硬解，顺延下一张"
            );
            if is_preferred {
                preferred_reject_reason = Some(format!("{} 未开放 D3D11VA 硬解", c.name));
            }
            continue;
        }
        tracing::info!(
            dxgi_index = c.dxgi_idx,
            vram_mb = c.vram_bytes / (1024 * 1024),
            has_output = c.has_output,
            has_vp,
            adapter = %c.name,
            "将尝试绑定 D3D11VA H.264 硬解显卡"
        );
        result.push((c.dxgi_idx, d, cx, c.name));
    }

    if result.is_empty() {
        let mut dev = None;
        let mut ctx = None;
        if unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
        }
        .is_ok()
        {
            if let (Some(d), Some(c)) = (dev, ctx) {
                if device_supports_h264_decode(&d).0 {
                    result.push((0, d, c, "D3D11 GPU".to_string()));
                }
            }
        }
    }

    (result, preferred_reject_reason)
}

fn readback_bgra_staging(
    context: &ID3D11DeviceContext,
    bgra_gpu: &ID3D11Texture2D,
    bgra_staging: &ID3D11Texture2D,
    out_w: u32,
    out_h: u32,
) -> Result<Vec<u8>> {
    unsafe {
        context.CopyResource(bgra_staging, bgra_gpu);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context.Map(bgra_staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
        let row_bytes = (out_w as usize) * 4;
        let mut bgra = vec![0u8; row_bytes * (out_h as usize)];
        let src_pitch = mapped.RowPitch as usize;
        let src_base = mapped.pData as *const u8;
        if src_pitch == row_bytes {
            std::ptr::copy_nonoverlapping(src_base, bgra.as_mut_ptr(), bgra.len());
        } else {
            for y in 0..(out_h as usize) {
                std::ptr::copy_nonoverlapping(
                    src_base.add(y * src_pitch),
                    bgra.as_mut_ptr().add(y * row_bytes),
                    row_bytes,
                );
            }
        }
        context.Unmap(bgra_staging, 0);
        Ok(bgra)
    }
}

/// GPU 侧 NV12 -> BGRA 色彩空间转换与高质量缩放器（含 staging 回读纹理缓存）。
struct GpuNv12ToBgra {
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    bgra_gpu: ID3D11Texture2D,
    bgra_view: ID3D11VideoProcessorOutputView,
    bgra_staging: ID3D11Texture2D,
    tex_w: u32,
    tex_h: u32,
    crop_x: i32,
    crop_y: i32,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    full_range: bool,
}

impl GpuNv12ToBgra {
    #[allow(clippy::too_many_arguments)]
    fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        tex_w: u32,
        tex_h: u32,
        crop_x: i32,
        crop_y: i32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        full_range: bool,
    ) -> Result<Self> {
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;

        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            InputWidth: tex_w,
            InputHeight: tex_h,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 60,
                Denominator: 1,
            },
            OutputWidth: out_w,
            OutputHeight: out_h,
            // 桌面文字对缩放清晰度极度敏感，用 OPTIMAL_QUALITY 启用 GPU 高质量多抽头缩放，耗时仍 <0.5ms。
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_QUALITY,
        };
        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc)? };
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0)? };
        tracing::info!(
            tex_w,
            tex_h,
            crop_x,
            crop_y,
            src_w,
            src_h,
            out_w,
            out_h,
            full_range,
            "重建 D3D11 视频处理器"
        );

        let src_rect = RECT {
            left: crop_x,
            top: crop_y,
            right: crop_x + src_w as i32,
            bottom: crop_y + src_h as i32,
        };
        let dst_rect = RECT {
            left: 0,
            top: 0,
            right: out_w as i32,
            bottom: out_h as i32,
        };
        unsafe {
            // 务必关闭驱动自动视频增强（AutoProcessingMode）：
            // 默认开启时 AMD/Intel/NVIDIA 驱动会套用动态对比度与肤色增强，
            // 把桌面浅灰背景（#EFEFF2）直接拉爆成纯白、且让暖色/橙色严重偏色。
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src_rect));
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst_rect));
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst_rect));

            // 同步设置基础 D3D11_VIDEO_PROCESSOR_COLOR_SPACE 与 DXGI ColorSpace1：
            // 依据首帧实测 Y 平面范围自动区分 Full (0-255) 与 Studio (16-235)，
            // 彻底避免 Full-Range 码流被按 Studio 二次拉伸导致浅灰背景被裁成纯白。
            // bit0=Usage(0:playback), bit1=RGB_Range(0:0-255), bit2=YCbCr_Matrix(1:BT.709),
            // bit3=YCbCr_xvYCC(0), bits4..5=Nominal_Range(1:16-235, 2:0-255)
            let stream_nom = if full_range { 2u32 } else { 1u32 };
            let stream_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (stream_nom << 4),
            };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (2 << 4),
            };
            video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &stream_cs);
            video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);

            if let Ok(vc1) = video_context.cast::<ID3D11VideoContext1>() {
                let in_dxgi_cs = if full_range {
                    DXGI_COLOR_SPACE_YCBCR_FULL_G22_LEFT_P709
                } else {
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
                };
                vc1.VideoProcessorSetStreamColorSpace1(&processor, 0, in_dxgi_cs);
                vc1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
            }
        }

        let gpu_desc = D3D11_TEXTURE2D_DESC {
            Width: out_w,
            Height: out_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut bgra_gpu_opt = None;
        unsafe {
            device.CreateTexture2D(&gpu_desc, None, Some(&mut bgra_gpu_opt))?;
        }
        let bgra_gpu = bgra_gpu_opt.context("CreateTexture2D BGRA GPU returned None")?;

        let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut bgra_view_opt = None;
        unsafe {
            video_device.CreateVideoProcessorOutputView(
                &bgra_gpu,
                &enumerator,
                &out_view_desc,
                Some(&mut bgra_view_opt),
            )?;
        }
        let bgra_view = bgra_view_opt.context("CreateVideoProcessorOutputView returned None")?;

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: out_w,
            Height: out_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging_opt = None;
        unsafe {
            device.CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))?;
        }
        let bgra_staging = staging_opt.context("CreateTexture2D BGRA staging returned None")?;

        Ok(Self {
            _device: device,
            context,
            video_device,
            video_context,
            enumerator,
            processor,
            bgra_gpu,
            bgra_view,
            bgra_staging,
            tex_w,
            tex_h,
            crop_x,
            crop_y,
            src_w,
            src_h,
            out_w,
            out_h,
            full_range,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn matches(
        &self,
        tex_w: u32,
        tex_h: u32,
        crop_x: i32,
        crop_y: i32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        full_range: bool,
    ) -> bool {
        self.tex_w == tex_w
            && self.tex_h == tex_h
            && self.crop_x == crop_x
            && self.crop_y == crop_y
            && self.src_w == src_w
            && self.src_h == src_h
            && self.out_w == out_w
            && self.out_h == out_h
            && self.full_range == full_range
    }

    fn convert_and_readback(
        &self,
        src_tex: &ID3D11Texture2D,
        subresource: u32,
        array_size: u32,
    ) -> Result<Vec<u8>> {
        // 硬解输出的 NV12 纹理通常是「DPB 纹理数组」（ArraySize = 解码器内部参考帧槽位数），
        // 真正解码完成的当前帧只在 GetSubresourceIndex() 返回的那个 ArraySlice 里。
        // 必须以 TEXTURE2DARRAY + ArraySlice 建输入视图；若按 TEXTURE2D（或 ArraySlice 失效）
        // 读取，取到的是数组里未初始化的槽位 —— 表现为整屏纯绿 + 竖向点阵花屏。
        let is_array = array_size > 1;
        let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: if is_array {
                D3D11_VPIV_DIMENSION(2) // D3D11_VPIV_DIMENSION_TEXTURE2DARRAY
            } else {
                D3D11_VPIV_DIMENSION_TEXTURE2D
            },
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: if is_array { subresource } else { 0 },
                },
            },
        };
        let mut in_view_opt: Option<ID3D11VideoProcessorInputView> = None;
        unsafe {
            self.video_device.CreateVideoProcessorInputView(
                src_tex,
                &self.enumerator,
                &in_view_desc,
                Some(&mut in_view_opt),
            )?;
        }
        let in_view = in_view_opt.context("CreateVideoProcessorInputView returned None")?;

        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            OutputIndex: 0,
            InputFrameOrField: 0,
            PastFrames: 0,
            FutureFrames: 0,
            ppPastSurfaces: null_mut(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(in_view)),
            ppFutureSurfaces: null_mut(),
            ppPastSurfacesRight: null_mut(),
            pInputSurfaceRight: std::mem::ManuallyDrop::new(None),
            ppFutureSurfacesRight: null_mut(),
        }];
        let blt_res = unsafe {
            self.video_context
                .VideoProcessorBlt(&self.processor, &self.bgra_view, 0, &streams)
        };
        // 必须显式 drop ManuallyDrop 内的 COM 输入视图，否则每帧泄漏一个 GPU surface 引用。
        unsafe {
            std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
        }
        blt_res?;

        readback_bgra_staging(&self.context, &self.bgra_gpu, &self.bgra_staging, self.out_w, self.out_h)
    }
}

const NV12_SHADER_HLSL: &str = r#"
cbuffer Params : register(b0) {
    float4 uv_rect; // x=min_x, y=min_y, z=span_x, w=span_y
    float full_range;
    float3 _pad;
};
Texture2D<float> yTex : register(t0);
Texture2D<float2> uvTex : register(t1);
SamplerState samp : register(s0);

struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    VSOut o;
    float2 t = float2((id << 1) & 2, id & 2);
    o.pos = float4(t * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv = float2(uv_rect.x + t.x * uv_rect.z, uv_rect.y + t.y * uv_rect.w);
    return o;
}

float4 PSMain(VSOut i) : SV_Target {
    float y_raw = yTex.Sample(samp, i.uv);
    float2 uv_raw = uvTex.Sample(samp, i.uv);
    float y;
    float2 cbcr;
    if (full_range > 0.5) {
        y = y_raw;
        cbcr = uv_raw - (128.0 / 255.0);
    } else {
        y = (y_raw - (16.0 / 255.0)) * (255.0 / 219.0);
        cbcr = (uv_raw - (128.0 / 255.0)) * (255.0 / 224.0);
    }
    float r = saturate(y + 1.5748 * cbcr.y);
    float g = saturate(y - 0.1873 * cbcr.x - 0.4681 * cbcr.y);
    float b = saturate(y + 1.8556 * cbcr.x);
    return float4(r, g, b, 1.0);
}
"#;

#[repr(C)]
struct Nv12ShaderParams {
    uv_rect: [f32; 4],
    full_range: f32,
    _pad: [f32; 3],
}

fn compile_hlsl_blob(source: &str, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            source.as_ptr() as *const _,
            source.len(),
            None,
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut err),
        )
    };
    if let Err(e) = hr {
        let msg = err
            .map(|b| unsafe {
                let s = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
                String::from_utf8_lossy(s).to_string()
            })
            .unwrap_or_default();
        bail!("D3DCompile failed ({e}): {msg}");
    }
    code.context("D3DCompile returned null blob")
}

/// 无 `ID3D11VideoProcessor` 显卡（如部分无头计算卡 Tesla V100）的纯 GPU Pixel Shader 色彩转换与缩放器。
struct GpuShaderNv12ToBgra {
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    cbuf: ID3D11Buffer,
    nv12_srv_tex: ID3D11Texture2D,
    y_srv: ID3D11ShaderResourceView,
    uv_srv: ID3D11ShaderResourceView,
    bgra_gpu: ID3D11Texture2D,
    bgra_rtv: ID3D11RenderTargetView,
    bgra_staging: ID3D11Texture2D,
    tex_w: u32,
    tex_h: u32,
    crop_x: i32,
    crop_y: i32,
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    full_range: bool,
}

impl GpuShaderNv12ToBgra {
    #[allow(clippy::too_many_arguments)]
    fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        tex_w: u32,
        tex_h: u32,
        crop_x: i32,
        crop_y: i32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        full_range: bool,
    ) -> Result<Self> {
        unsafe {
            let vs_blob = compile_hlsl_blob(NV12_SHADER_HLSL, s!("VSMain"), s!("vs_4_0"))?;
            let ps_blob = compile_hlsl_blob(NV12_SHADER_HLSL, s!("PSMain"), s!("ps_4_0"))?;

            let mut vs_opt = None;
            device.CreateVertexShader(
                std::slice::from_raw_parts(vs_blob.GetBufferPointer() as *const u8, vs_blob.GetBufferSize()),
                None,
                Some(&mut vs_opt),
            )?;
            let vs = vs_opt.context("CreateVertexShader returned None")?;

            let mut ps_opt = None;
            device.CreatePixelShader(
                std::slice::from_raw_parts(ps_blob.GetBufferPointer() as *const u8, ps_blob.GetBufferSize()),
                None,
                Some(&mut ps_opt),
            )?;
            let ps = ps_opt.context("CreatePixelShader returned None")?;

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut samp_opt = None;
            device.CreateSamplerState(&samp_desc, Some(&mut samp_opt))?;
            let sampler = samp_opt.context("CreateSamplerState returned None")?;

            let tw = tex_w.max(1) as f32;
            let th = tex_h.max(1) as f32;
            let params = Nv12ShaderParams {
                uv_rect: [
                    crop_x as f32 / tw,
                    crop_y as f32 / th,
                    src_w as f32 / tw,
                    src_h as f32 / th,
                ],
                full_range: if full_range { 1.0 } else { 0.0 },
                _pad: [0.0; 3],
            };
            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: std::mem::size_of::<Nv12ShaderParams>() as u32,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let cb_init = D3D11_SUBRESOURCE_DATA {
                pSysMem: &params as *const _ as *const _,
                SysMemPitch: 0,
                SysMemSlicePitch: 0,
            };
            let mut cb_opt = None;
            device.CreateBuffer(&cb_desc, Some(&cb_init), Some(&mut cb_opt))?;
            let cbuf = cb_opt.context("CreateBuffer returned None")?;

            let nv12_desc = D3D11_TEXTURE2D_DESC {
                Width: tex_w,
                Height: tex_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut nv12_opt = None;
            device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12_opt))?;
            let nv12_srv_tex = nv12_opt.context("CreateTexture2D NV12 SRV returned None")?;

            let y_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R8_UNORM,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
                },
            };
            let mut y_srv_opt = None;
            device.CreateShaderResourceView(&nv12_srv_tex, Some(&y_srv_desc), Some(&mut y_srv_opt))?;
            let y_srv = y_srv_opt.context("CreateShaderResourceView Y returned None")?;

            let uv_srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
                Format: DXGI_FORMAT_R8G8_UNORM,
                ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 },
                },
            };
            let mut uv_srv_opt = None;
            device.CreateShaderResourceView(&nv12_srv_tex, Some(&uv_srv_desc), Some(&mut uv_srv_opt))?;
            let uv_srv = uv_srv_opt.context("CreateShaderResourceView UV returned None")?;

            let gpu_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut bgra_gpu_opt = None;
            device.CreateTexture2D(&gpu_desc, None, Some(&mut bgra_gpu_opt))?;
            let bgra_gpu = bgra_gpu_opt.context("CreateTexture2D BGRA RTV returned None")?;

            let mut rtv_opt = None;
            device.CreateRenderTargetView(&bgra_gpu, None, Some(&mut rtv_opt))?;
            let bgra_rtv = rtv_opt.context("CreateRenderTargetView returned None")?;

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: out_w,
                Height: out_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging_opt = None;
            device.CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))?;
            let bgra_staging = staging_opt.context("CreateTexture2D BGRA staging returned None")?;

            tracing::info!(tex_w, tex_h, out_w, out_h, full_range, "已启用 GPU Pixel Shader NV12→BGRA 转换与缩放");
            Ok(Self {
                _device: device,
                context,
                vs,
                ps,
                sampler,
                cbuf,
                nv12_srv_tex,
                y_srv,
                uv_srv,
                bgra_gpu,
                bgra_rtv,
                bgra_staging,
                tex_w,
                tex_h,
                crop_x,
                crop_y,
                src_w,
                src_h,
                out_w,
                out_h,
                full_range,
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn matches(
        &self,
        tex_w: u32,
        tex_h: u32,
        crop_x: i32,
        crop_y: i32,
        src_w: u32,
        src_h: u32,
        out_w: u32,
        out_h: u32,
        full_range: bool,
    ) -> bool {
        self.tex_w == tex_w
            && self.tex_h == tex_h
            && self.crop_x == crop_x
            && self.crop_y == crop_y
            && self.src_w == src_w
            && self.src_h == src_h
            && self.out_w == out_w
            && self.out_h == out_h
            && self.full_range == full_range
    }

    fn convert_and_readback(&self, src_tex: &ID3D11Texture2D, subresource: u32) -> Result<Vec<u8>> {
        unsafe {
            self.context.CopySubresourceRegion(
                &self.nv12_srv_tex,
                0,
                0,
                0,
                0,
                src_tex,
                subresource,
                None,
            );
            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.out_w as f32,
                Height: self.out_h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            self.context.IASetInputLayout(None);
            self.context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            self.context.VSSetShader(&self.vs, None);
            let cbs = [Some(self.cbuf.clone())];
            self.context.VSSetConstantBuffers(0, Some(&cbs));
            self.context.PSSetShader(&self.ps, None);
            self.context.PSSetConstantBuffers(0, Some(&cbs));
            let srvs = [Some(self.y_srv.clone()), Some(self.uv_srv.clone())];
            self.context.PSSetShaderResources(0, Some(&srvs));
            let samps = [Some(self.sampler.clone())];
            self.context.PSSetSamplers(0, Some(&samps));
            self.context.RSSetState(None);
            self.context.RSSetViewports(Some(&[vp]));
            self.context.OMSetBlendState(None, None, u32::MAX);
            self.context.OMSetDepthStencilState(None, 0);
            let rtvs = [Some(self.bgra_rtv.clone())];
            self.context.OMSetRenderTargets(Some(&rtvs), None);
            self.context.Draw(3, 0);
            let empty_srvs = [None, None];
            self.context.PSSetShaderResources(0, Some(&empty_srvs));
            let empty_rtvs: [Option<ID3D11RenderTargetView>; 1] = [None];
            self.context.OMSetRenderTargets(Some(&empty_rtvs), None);
        }
        readback_bgra_staging(&self.context, &self.bgra_gpu, &self.bgra_staging, self.out_w, self.out_h)
    }
}

struct MfComGuard {
    mf_started: bool,
    com_inited: bool,
}

impl Drop for MfComGuard {
    fn drop(&mut self) {
        unsafe {
            if self.mf_started {
                let _ = MFShutdown();
            }
            if self.com_inited {
                CoUninitialize();
            }
        }
    }
}

pub struct MfHwDecoder {
    mft: IMFTransform,
    gpu_vp: Option<GpuNv12ToBgra>,
    gpu_shader: Option<GpuShaderNv12ToBgra>,
    nv12_staging: Option<(ID3D11Texture2D, u32, u32)>,
    vp_unavailable: bool,
    shader_unavailable: bool,
    _dxgi_mgr: Option<IMFDXGIDeviceManager>,
    context: Option<ID3D11DeviceContext>,
    device: Option<ID3D11Device>,
    adapter_name: String,
    gpu_index: Option<u32>,
    fallback_reason: Option<String>,
    d3d11va_active: bool,
    provides_samples: bool,
    out_buf_size: u32,
    frame_w: u32,
    frame_h: u32,
    crop_x: i32,
    crop_y: i32,
    display_w: u32,
    display_h: u32,
    stride: i32,
    /// 经首帧 NV12 Y 平面实测判定的色彩范围（None = 尚未探测）。
    detected_full_range: Option<bool>,
    sample_ts_100ns: i64,
    // 必须放在所有 COM/MF/D3D11 字段之后，确保先释放 MFT 与 DXGI 资源再调用 MFShutdown / CoUninitialize。
    _mf_com_guard: MfComGuard,
}

impl MfHwDecoder {
    pub fn try_new() -> Result<Self> {
        Self::try_new_with_mode(true, None)
    }

    /// 根据解码选择字符串创建解码器：
    /// - `"cpu"` / `"sw"` -> 纯 CPU 软解
    /// - `"dxgi:<idx>"` 或 `"<idx>"` -> 优先指定 DXGI 索引硬件显卡
    /// - `"auto"` / `""` -> 默认按高性能大显存优先自动选择
    pub fn try_new_for_selection(selection: &str) -> Result<Self> {
        let s = selection.trim();
        if s.eq_ignore_ascii_case("cpu") || s.eq_ignore_ascii_case("sw") {
            return Self::try_new_with_mode(false, None);
        }
        let pref_idx = if let Some(rest) = s.strip_prefix("dxgi:") {
            rest.trim().parse::<u32>().ok()
        } else if !s.is_empty() && !s.eq_ignore_ascii_case("auto") {
            s.parse::<u32>().ok()
        } else {
            None
        };
        Self::try_new_with_mode(true, pref_idx)
    }

    /// 纯 CPU 软件模式的 Windows Media Foundation H.264 解码器：
    /// 不绑定 D3D11VA（彻底规避部分显卡驱动的 GPU 表面复用绿屏问题），
    /// 同时完整支持 H.264 Main / High Profile（profile_idc=100、CABAC、8×8 DCT），
    /// 彻底解决手机硬件编码器无视 Baseline 协商、OpenH264 解码 High Profile 花屏的问题。
    pub fn try_new_sw() -> Result<Self> {
        Self::try_new_with_mode(false, None)
    }

    fn try_new_with_mode(allow_d3d11va: bool, preferred_idx: Option<u32>) -> Result<Self> {
        let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let com_inited = com_hr.is_ok();
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if com_inited {
                unsafe { CoUninitialize() };
            }
            return Err(e).context("MFStartup failed");
        }
        let guard = MfComGuard {
            mf_started: true,
            com_inited,
        };

        let mft: IMFTransform = unsafe {
            CoCreateInstance(&CLSID_MSH264_DECODER_MFT, None, CLSCTX_INPROC_SERVER)
                .context("CoCreateInstance(CLSID_MSH264_DECODER_MFT) failed")?
        };

        // 开启低延迟解码：禁止内部多帧重排队列，确保远程桌面来一帧立刻吐一帧。
        if let Ok(attrs) = unsafe { mft.GetAttributes() } {
            unsafe {
                let _ = attrs.SetUINT32(&CODECAPI_AVLowLatencyMode, 1);
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }
        }

        // 尝试按 GPU0 -> GPU1 -> ... 顺序绑定 D3D11 设备 + IMFDXGIDeviceManager 以启用 D3D11VA GPU 硬解。
        let mut device_opt: Option<ID3D11Device> = None;
        let mut context_opt: Option<ID3D11DeviceContext> = None;
        let mut dxgi_mgr_opt: Option<IMFDXGIDeviceManager> = None;
        let mut adapter_name = "CPU (MF 软解)".to_string();
        let mut gpu_index: Option<u32> = None;
        let mut d3d11va_active = false;
        let mut fallback_reason: Option<String> = None;

        let d3d11_aware = allow_d3d11va
            && unsafe {
                mft.GetAttributes()
                    .and_then(|a| a.GetUINT32(&MF_SA_D3D11_AWARE))
                    .unwrap_or(0)
                    != 0
            };
        if d3d11_aware {
            let (devices, enum_reject) = enumerate_decode_d3d11_devices(preferred_idx);
            fallback_reason = enum_reject;
            for (idx, dev, ctx, gpu_name) in devices {
                if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
                    unsafe {
                        let _ = mt.SetMultithreadProtected(true);
                    }
                }
                let mut reset_token = 0u32;
                let mut mgr_opt: Option<IMFDXGIDeviceManager> = None;
                if unsafe { MFCreateDXGIDeviceManager(&mut reset_token, &mut mgr_opt) }.is_ok() {
                    if let Some(mgr) = mgr_opt {
                        if unsafe { mgr.ResetDevice(&dev, reset_token) }.is_ok() {
                            let raw_ptr = mgr.as_raw() as usize;
                            if let Err(err) = unsafe { mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, raw_ptr) } {
                                tracing::warn!(
                                    dxgi_index = idx,
                                    adapter = %gpu_name,
                                    error = %err,
                                    "MFT_MESSAGE_SET_D3D_MANAGER 被拒绝，继续尝试下一张显卡"
                                );
                                if preferred_idx == Some(idx) && fallback_reason.is_none() {
                                    fallback_reason = Some(format!("{gpu_name} 拒绝 MFT 硬解绑定"));
                                }
                            } else {
                                d3d11va_active = true;
                                gpu_index = Some(idx);
                                adapter_name = gpu_name;
                                device_opt = Some(dev);
                                context_opt = Some(ctx);
                                dxgi_mgr_opt = Some(mgr);
                                if preferred_idx == Some(idx) {
                                    fallback_reason = None;
                                }
                                tracing::info!(
                                    dxgi_index = idx,
                                    adapter = %adapter_name,
                                    "MF 解码器已绑定 D3D11VA 硬件显卡"
                                );
                                break;
                            }
                        }
                    }
                }
            }
        }

        // 配置输入类型：H.264 逐行流
        let in_type = unsafe { MFCreateMediaType()? };
        unsafe {
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            mft.SetInputType(0, &in_type, 0)
                .context("SetInputType(H264) failed")?;
        }

        let mut dec = Self {
            mft,
            gpu_vp: None,
            gpu_shader: None,
            nv12_staging: None,
            vp_unavailable: false,
            shader_unavailable: false,
            _dxgi_mgr: dxgi_mgr_opt,
            context: context_opt,
            device: device_opt,
            adapter_name,
            gpu_index,
            fallback_reason,
            d3d11va_active,
            provides_samples: false,
            out_buf_size: 0,
            frame_w: 0,
            frame_h: 0,
            crop_x: 0,
            crop_y: 0,
            display_w: 0,
            display_h: 0,
            stride: 0,
            detected_full_range: None,
            sample_ts_100ns: 0,
            _mf_com_guard: guard,
        };
        dec.configure_output_nv12()?;
        unsafe {
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            dec.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(dec)
    }

    pub fn is_hw(&self) -> bool {
        self.d3d11va_active
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    pub fn gpu_index(&self) -> Option<u32> {
        self.gpu_index
    }

    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback_reason.as_deref()
    }

    fn configure_output_nv12(&mut self) -> Result<()> {
        let mut chosen: Option<IMFMediaType> = None;
        for idx in 0..32u32 {
            let Ok(mt) = (unsafe { self.mft.GetOutputAvailableType(0, idx) }) else {
                break;
            };
            if let Ok(sub) = unsafe { mt.GetGUID(&MF_MT_SUBTYPE) } {
                if sub == MFVideoFormat_NV12 {
                    chosen = Some(mt);
                    break;
                }
            }
        }
        let out_type = chosen.context("MF H.264 decoder did not offer NV12 output")?;
        unsafe {
            self.mft
                .SetOutputType(0, &out_type, 0)
                .context("SetOutputType(NV12) failed")?;
        }
        self.refresh_output_format()?;
        Ok(())
    }

    fn refresh_output_format(&mut self) -> Result<()> {
        let cur = unsafe { self.mft.GetOutputCurrentType(0)? };
        if let Ok(packed) = unsafe { cur.GetUINT64(&MF_MT_FRAME_SIZE) } {
            self.frame_w = (packed >> 32) as u32;
            self.frame_h = (packed & 0xFFFF_FFFF) as u32;
        }
        self.crop_x = 0;
        self.crop_y = 0;
        self.display_w = self.frame_w;
        self.display_h = self.frame_h;
        // 1080p 在 H.264 宏块对齐下往往是 1920×1088，读取最小显示裁切区还原精确 1920×1080。
        let mut area_bytes = [0u8; std::mem::size_of::<MFVideoArea>()];
        if unsafe { cur.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, &mut area_bytes, None) }.is_ok() {
            let area: MFVideoArea =
                unsafe { std::ptr::read_unaligned(area_bytes.as_ptr() as *const MFVideoArea) };
            if area.Area.cx > 0 && area.Area.cy > 0 {
                self.crop_x = area.OffsetX.value as i32;
                self.crop_y = area.OffsetY.value as i32;
                self.display_w = (area.Area.cx as u32).min(self.frame_w);
                self.display_h = (area.Area.cy as u32).min(self.frame_h);
            }
        }
        self.stride = unsafe { cur.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
            .map(|v| v as i32)
            .unwrap_or(self.frame_w as i32);
        let nominal_range = unsafe {
            cur.GetUINT32(&windows::Win32::Media::MediaFoundation::MF_MT_VIDEO_NOMINAL_RANGE)
        }
        .unwrap_or(0);
        let yuv_matrix = unsafe {
            cur.GetUINT32(&windows::Win32::Media::MediaFoundation::MF_MT_YUV_MATRIX)
        }
        .unwrap_or(0);
        tracing::info!(
            frame_w = self.frame_w,
            frame_h = self.frame_h,
            display_w = self.display_w,
            display_h = self.display_h,
            nominal_range,
            yuv_matrix,
            "MF 解码器输出色彩格式"
        );

        let info = unsafe { self.mft.GetOutputStreamInfo(0)? };
        self.provides_samples =
            (info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32)) != 0;
        self.out_buf_size = info.cbSize;
        self.detected_full_range = None;
        Ok(())
    }

    /// 输入一个完整 Annex-B 访问单元，返回本轮吐出的所有 `(src_w, src_h, out_w, out_h, bgra)` 帧。
    /// `target_w` / `target_h` 为 0 时按原视频分辨率输出；非 0 时由 GPU VideoProcessor 直接做高质量缩放。
    pub fn decode(
        &mut self,
        annexb: &[u8],
        target_w: u32,
        target_h: u32,
    ) -> Result<Vec<(usize, usize, usize, usize, Vec<u8>)>> {
        if annexb.is_empty() {
            return Ok(Vec::new());
        }
        let sample = self.make_input_sample(annexb)?;
        let mut out_frames = Vec::new();

        match unsafe { self.mft.ProcessInput(0, &sample, 0) } {
            Ok(()) => {}
            Err(err) if err.code() == MF_E_NOTACCEPTING => {
                // 先把积压输出排空，再重试送入本帧
                self.drain_outputs(&mut out_frames, target_w, target_h)?;
                unsafe {
                    self.mft
                        .ProcessInput(0, &sample, 0)
                        .context("ProcessInput retry failed")?;
                }
            }
            Err(err) => return Err(err.into()),
        }

        self.drain_outputs(&mut out_frames, target_w, target_h)?;
        Ok(out_frames)
    }

    fn make_input_sample(&mut self, data: &[u8]) -> Result<IMFSample> {
        unsafe {
            let sample = MFCreateSample()?;
            let buf = MFCreateMemoryBuffer(data.len() as u32)?;
            let mut ptr: *mut u8 = null_mut();
            buf.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
            buf.Unlock()?;
            buf.SetCurrentLength(data.len() as u32)?;
            sample.AddBuffer(&buf)?;
            sample.SetSampleTime(self.sample_ts_100ns)?;
            sample.SetSampleDuration(166_667)?; // ~60fps 名义时长
            self.sample_ts_100ns = self.sample_ts_100ns.saturating_add(166_667);
            Ok(sample)
        }
    }

    fn drain_outputs(
        &mut self,
        out_frames: &mut Vec<(usize, usize, usize, usize, Vec<u8>)>,
        target_w: u32,
        target_h: u32,
    ) -> Result<()> {
        for _ in 0..8 {
            let alloc_sample = if self.provides_samples {
                None
            } else {
                let sz = self
                    .out_buf_size
                    .max(self.frame_w.saturating_mul(self.frame_h).saturating_mul(3) / 2)
                    .max(1024);
                let s = unsafe { MFCreateSample()? };
                let b = unsafe { MFCreateMemoryBuffer(sz)? };
                unsafe { s.AddBuffer(&b)? };
                Some(s)
            };

            let mut out_buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(alloc_sample),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let res = unsafe { self.mft.ProcessOutput(0, &mut out_buf, &mut status) };

            let sample_opt = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pSample) };
            let _events_opt = unsafe { std::mem::ManuallyDrop::take(&mut out_buf[0].pEvents) };

            match res {
                Ok(()) => {
                    if let Some(sample) = sample_opt {
                        if let Some(frame) = self.extract_bgra(&sample, target_w, target_h)? {
                            out_frames.push(frame);
                        }
                    }
                }
                Err(err) if err.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    self.configure_output_nv12()?;
                    continue;
                }
                Err(err) if err.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => {
                    break;
                }
                Err(err) => return Err(err.into()),
            }
        }
        Ok(())
    }

    fn extract_bgra(
        &mut self,
        sample: &IMFSample,
        target_w: u32,
        target_h: u32,
    ) -> Result<Option<(usize, usize, usize, usize, Vec<u8>)>> {
        let buf: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer()? };

        // 优先走 GPU D3D11VA 直出路径：NV12 纹理 → D3D11 VideoProcessor（高质量缩放+色彩还原）→ BGRA staging 回读
        if let Ok(dxgi_buf) = buf.cast::<IMFDXGIBuffer>() {
            let tex: ID3D11Texture2D = unsafe {
                let mut raw: *mut core::ffi::c_void = null_mut();
                dxgi_buf.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
                if raw.is_null() {
                    bail!("IMFDXGIBuffer::GetResource returned null");
                }
                ID3D11Texture2D::from_raw(raw)
            };
            let subresource = unsafe { dxgi_buf.GetSubresourceIndex()? };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { tex.GetDesc(&mut desc) };

            let src_w = if self.display_w > 0 {
                self.display_w.min(desc.Width)
            } else {
                desc.Width
            };
            let src_h = if self.display_h > 0 {
                self.display_h.min(desc.Height)
            } else {
                desc.Height
            };
            if src_w == 0 || src_h == 0 {
                return Ok(None);
            }
            let out_w = if target_w >= 64 && target_h >= 64 {
                target_w.min(4096)
            } else {
                src_w
            };
            let out_h = if target_w >= 64 && target_h >= 64 {
                target_h.min(4096)
            } else {
                src_h
            };

            // 首帧做一次轻量 NV12 Y 平面采样探测（仅执行一次，<0.5ms）：
            // 某些编码端 GPU 会输出 0-255 Full-Range YUV 但 H.264 VUI 仍标 Studio(16-235)，
            // 实测 Y 分布即可精准判定，彻底消除高光过曝发白。
            let full_range = match self.detected_full_range {
                Some(v) => v,
                None => {
                    let probed = self.probe_nv12_full_range(&tex, subresource, &desc);
                    self.detected_full_range = Some(probed);
                    tracing::info!(full_range = probed, "首帧 NV12 亮度范围自动探测完成");
                    probed
                }
            };

            if !self.vp_unavailable {
                let need_new = self
                    .gpu_vp
                    .as_ref()
                    .map(|vp| {
                        !vp.matches(
                            desc.Width,
                            desc.Height,
                            self.crop_x,
                            self.crop_y,
                            src_w,
                            src_h,
                            out_w,
                            out_h,
                            full_range,
                        )
                    })
                    .unwrap_or(true);
                if need_new {
                    let (Some(dev), Some(ctx)) = (self.device.clone(), self.context.clone()) else {
                        bail!("DXGI buffer returned without D3D11 device");
                    };
                    match GpuNv12ToBgra::new(
                        dev,
                        ctx,
                        desc.Width,
                        desc.Height,
                        self.crop_x,
                        self.crop_y,
                        src_w,
                        src_h,
                        out_w,
                        out_h,
                        full_range,
                    ) {
                        Ok(vp) => self.gpu_vp = Some(vp),
                        Err(err) => {
                            tracing::warn!(
                                adapter = %self.adapter_name,
                                "D3D11 VideoProcessor 不可用 ({err:#})，改用 NV12 staging 回读转换"
                            );
                            self.gpu_vp = None;
                            self.vp_unavailable = true;
                        }
                    }
                }
                if let Some(vp) = self.gpu_vp.as_ref() {
                    match vp.convert_and_readback(&tex, subresource, desc.ArraySize) {
                        Ok(bgra) => {
                            return Ok(Some((
                                src_w as usize,
                                src_h as usize,
                                out_w as usize,
                                out_h as usize,
                                bgra,
                            )));
                        }
                        Err(err) => {
                            tracing::warn!(
                                adapter = %self.adapter_name,
                                "D3D11 VideoProcessorBlt 运行时失败 ({err:#})，自动切换 GPU Pixel Shader 转换"
                            );
                            self.gpu_vp = None;
                            self.vp_unavailable = true;
                        }
                    }
                }
            }

            // 无 VideoProcessor 的无头/计算显卡（如 Tesla V100）：用同卡 D3D11 Pixel Shader 直接转 BGRA + 缩放，避免 CPU 转换拖慢至 20ms+。
            if !self.shader_unavailable {
                let need_new = self
                    .gpu_shader
                    .as_ref()
                    .map(|sh| {
                        !sh.matches(
                            desc.Width,
                            desc.Height,
                            self.crop_x,
                            self.crop_y,
                            src_w,
                            src_h,
                            out_w,
                            out_h,
                            full_range,
                        )
                    })
                    .unwrap_or(true);
                if need_new {
                    let (Some(dev), Some(ctx)) = (self.device.clone(), self.context.clone()) else {
                        bail!("DXGI buffer returned without D3D11 device");
                    };
                    match GpuShaderNv12ToBgra::new(
                        dev,
                        ctx,
                        desc.Width,
                        desc.Height,
                        self.crop_x,
                        self.crop_y,
                        src_w,
                        src_h,
                        out_w,
                        out_h,
                        full_range,
                    ) {
                        Ok(sh) => self.gpu_shader = Some(sh),
                        Err(err) => {
                            tracing::warn!(
                                adapter = %self.adapter_name,
                                "GPU Pixel Shader NV12→BGRA 不可用 ({err:#})，回退 NV12 staging"
                            );
                            self.gpu_shader = None;
                            self.shader_unavailable = true;
                        }
                    }
                }
                if let Some(sh) = self.gpu_shader.as_ref() {
                    match sh.convert_and_readback(&tex, subresource) {
                        Ok(bgra) => {
                            return Ok(Some((
                                src_w as usize,
                                src_h as usize,
                                out_w as usize,
                                out_h as usize,
                                bgra,
                            )));
                        }
                        Err(err) => {
                            tracing::warn!(
                                adapter = %self.adapter_name,
                                "GPU Pixel Shader 转换失败 ({err:#})，回退 NV12 staging"
                            );
                            self.gpu_shader = None;
                            self.shader_unavailable = true;
                        }
                    }
                }
            }

            // 最终兜底：NV12 staging 回读再转 BGRA，保留 D3D11VA 硬解
            if let Some(bgra) = self.readback_nv12_texture_to_bgra(&tex, subresource, &desc, src_w, src_h, full_range)? {
                return Ok(Some((
                    src_w as usize,
                    src_h as usize,
                    src_w as usize,
                    src_h as usize,
                    bgra,
                )));
            }
            bail!("无法从 DXGI 纹理读取解码帧");
        }

        // 兜底：CPU 内存 NV12（软件 MFT 路径，严格按 display_w/display_h 裁切宏块对齐余边）
        let out_w = if self.display_w > 0 && self.frame_w > 0 {
            self.display_w.min(self.frame_w)
        } else {
            self.display_w.max(self.frame_w)
        } as usize;
        let out_h = if self.display_h > 0 && self.frame_h > 0 {
            self.display_h.min(self.frame_h)
        } else {
            self.display_h.max(self.frame_h)
        } as usize;
        let full_h = self.frame_h.max(self.display_h) as usize;
        if out_w == 0 || out_h == 0 {
            return Ok(None);
        }

        if let Ok(buf2d) = buf.cast::<IMF2DBuffer>() {
            let mut scan0: *mut u8 = null_mut();
            let mut pitch: i32 = 0;
            unsafe { buf2d.Lock2D(&mut scan0, &mut pitch)? };
            let stride = pitch.unsigned_abs() as usize;
            let total_rows = full_h + (full_h + 1) / 2;
            let slice = unsafe { std::slice::from_raw_parts(scan0, stride * total_rows) };
            let full_range = *self
                .detected_full_range
                .get_or_insert_with(|| detect_y_full_range(slice, stride, out_w, out_h));
            let mut bgra = vec![0u8; out_w * out_h * 4];
            nv12_to_bgra_bt709(slice, stride, full_h, out_w, out_h, full_range, &mut bgra);
            unsafe {
                let _ = buf2d.Unlock2D();
            }
            return Ok(Some((out_w, out_h, out_w, out_h, bgra)));
        }

        let mut ptr: *mut u8 = null_mut();
        let mut cur_len = 0u32;
        unsafe { buf.Lock(&mut ptr, None, Some(&mut cur_len))? };
        let stride = self.stride.unsigned_abs().max(self.frame_w) as usize;
        let slice = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
        let mut bgra = vec![0u8; out_w * out_h * 4];
        if slice.len() >= stride * (full_h + (full_h + 1) / 2) {
            let full_range = *self
                .detected_full_range
                .get_or_insert_with(|| detect_y_full_range(slice, stride, out_w, out_h));
            nv12_to_bgra_bt709(slice, stride, full_h, out_w, out_h, full_range, &mut bgra);
            unsafe {
                let _ = buf.Unlock();
            }
            return Ok(Some((out_w, out_h, out_w, out_h, bgra)));
        }
        unsafe {
            let _ = buf.Unlock();
        }
        Ok(None)
    }

    /// 一次性对首帧 GPU NV12 纹理的 Y 平面采样，判定码流实际是 Full (0-255) 还是 Studio (16-235)。
    fn probe_nv12_full_range(
        &self,
        tex: &ID3D11Texture2D,
        subresource: u32,
        desc: &D3D11_TEXTURE2D_DESC,
    ) -> bool {
        let (Some(dev), Some(ctx)) = (self.device.as_ref(), self.context.as_ref()) else {
            return false;
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: desc.Width,
            Height: desc.Height,
            MipLevels: 1,
            ArraySize: 1,
            Format: desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging_opt: Option<ID3D11Texture2D> = None;
        if unsafe { dev.CreateTexture2D(&staging_desc, None, Some(&mut staging_opt)) }.is_err() {
            return false;
        }
        let Some(staging) = staging_opt else {
            return false;
        };
        unsafe {
            ctx.CopySubresourceRegion(&staging, 0, 0, 0, 0, tex, subresource, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if ctx
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .is_err()
            {
                return false;
            }
            let pitch = mapped.RowPitch as usize;
            let w = self.display_w.max(1).min(desc.Width) as usize;
            let h = self.display_h.max(1).min(desc.Height) as usize;
            let y_slice = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h);
            let mut min_y = 255u8;
            let mut max_y = 0u8;
            let mut gt239 = 0usize;
            let mut lt12 = 0usize;
            let mut n = 0usize;
            for r in (0..h).step_by((h / 64).max(1)) {
                let row = &y_slice[r * pitch..r * pitch + w];
                for c in (0..w).step_by((w / 64).max(1)) {
                    let v = row[c];
                    min_y = min_y.min(v);
                    max_y = max_y.max(v);
                    if v > 239 { gt239 += 1; }
                    if v < 12 { lt12 += 1; }
                    n += 1;
                }
            }
            let bg_y = y_slice[(h / 4) * pitch + (w * 3 / 4)];
            let tb_y = y_slice[(h.saturating_sub(15)) * pitch + (w / 2)];
            let full = detect_y_full_range(y_slice, pitch, w, h);
            tracing::info!(min_y, max_y, gt239, lt12, n, bg_y, tb_y, full, "NV12 首帧 Y 分布采样");
            ctx.Unmap(&staging, 0);
            full
        }
    }

    fn readback_nv12_texture_to_bgra(
        &mut self,
        tex: &ID3D11Texture2D,
        subresource: u32,
        desc: &D3D11_TEXTURE2D_DESC,
        src_w: u32,
        src_h: u32,
        full_range: bool,
    ) -> Result<Option<Vec<u8>>> {
        let (Some(dev), Some(ctx)) = (self.device.as_ref(), self.context.as_ref()) else {
            return Ok(None);
        };
        let need_staging = self
            .nv12_staging
            .as_ref()
            .map(|(_, sw, sh)| *sw != desc.Width || *sh != desc.Height)
            .unwrap_or(true);
        if need_staging {
            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: desc.Width,
                Height: desc.Height,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging_opt: Option<ID3D11Texture2D> = None;
            unsafe { dev.CreateTexture2D(&staging_desc, None, Some(&mut staging_opt))? };
            let staging = staging_opt.context("CreateTexture2D NV12 staging returned None")?;
            self.nv12_staging = Some((staging, desc.Width, desc.Height));
        }
        let staging = &self.nv12_staging.as_ref().unwrap().0;
        unsafe {
            ctx.CopySubresourceRegion(staging, 0, 0, 0, 0, tex, subresource, None);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let pitch = mapped.RowPitch as usize;
            let full_h = desc.Height as usize;
            let total_rows = full_h + (full_h + 1) / 2;
            let slice = std::slice::from_raw_parts(mapped.pData as *const u8, pitch * total_rows);
            let mut bgra = vec![0u8; (src_w as usize) * (src_h as usize) * 4];
            nv12_to_bgra_bt709(
                slice,
                pitch,
                full_h,
                src_w as usize,
                src_h as usize,
                full_range,
                &mut bgra,
            );
            ctx.Unmap(staging, 0);
            Ok(Some(bgra))
        }
    }
}

fn detect_y_full_range(y_plane: &[u8], stride: usize, width: usize, height: usize) -> bool {
    let mut total = 0usize;
    let mut outside_studio = 0usize;
    let step_y = (height / 64).max(1);
    let step_x = (width / 64).max(1);
    let mut row = 0;
    while row < height {
        let base = row * stride;
        if base + width > y_plane.len() {
            break;
        }
        let mut col = 0;
        while col < width {
            let v = y_plane[base + col];
            total += 1;
            // 留出 H.264 量化振铃余量（Studio 235 在文字边缘可能偶发过冲到 238~241），
            // 仅当显著超出 10..=242 且占比 >= 2% 时才判为 Full Range。
            if v > 242 || v < 10 {
                outside_studio += 1;
            }
            col += step_x;
        }
        row += step_y;
    }
    total > 0 && outside_studio * 100 >= total * 2
}

impl Drop for MfHwDecoder {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
        // 字段按声明顺序释放（mft -> gpu_vp -> _dxgi_mgr -> context -> device -> _mf_com_guard），
        // 保证所有 COM/MF 对象释放完毕后才调用 MFShutdown() / CoUninitialize()。
    }
}

/// BT.709 NV12 → BGRA（CPU 兜底路径，支持自动切换 Full 0-255 与 Studio 16-235）。
fn nv12_to_bgra_bt709(
    nv12: &[u8],
    stride: usize,
    full_h: usize,
    width: usize,
    height: usize,
    full_range: bool,
    dst: &mut [u8],
) {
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

    let uv_base = stride * full_h;
    let dst_u32 = dst.as_mut_ptr() as *mut u32;
    for row in 0..height {
        let y_row = &nv12[row * stride..row * stride + width];
        let uv_row_off = uv_base + (row / 2) * stride;
        for col in 0..width {
            let yy = y_lut[y_row[col] as usize];
            let uv_idx = uv_row_off + (col & !1);
            let uu = nv12[uv_idx] as usize;
            let vv = nv12[uv_idx + 1] as usize;
            let r = ((yy + rv_lut[vv]) >> 16).clamp(0, 255) as u32;
            let g = ((yy + gu_lut[uu] + gv_lut[vv]) >> 16).clamp(0, 255) as u32;
            let b = ((yy + bu_lut[uu]) >> 16).clamp(0, 255) as u32;
            unsafe {
                *dst_u32.add(row * width + col) = 0xFF00_0000 | (r << 16) | (g << 8) | b;
            }
        }
    }
}

#[cfg(test)]
mod color_tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12;

    #[test]
    fn probe_gpu_nv12_to_bgra_matrix() {
        let Some((_, dev, ctx, name)) = enumerate_decode_d3d11_devices(None).0.into_iter().next() else {
            println!("No D3D11 device");
            return;
        };
        println!("Testing GpuNv12ToBgra on: {name}");
        let (w, h) = (64u32, 64u32);
        for &full_range in &[false, true] {
            let vp = GpuNv12ToBgra::new(
                dev.clone(),
                ctx.clone(),
                w,
                h,
                0,
                0,
                w,
                h,
                w,
                h,
                full_range,
            )
            .expect("GpuNv12ToBgra::new");

            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let samples: &[(u8, u8, u8, &str)] = &[
                (16, 128, 128, "Y16(StudioBlack)"),
                (69, 128, 128, "Y69(FullTaskbar)"),
                (75, 128, 128, "Y75(StudioTaskbar)"),
                (225, 128, 128, "Y225(StudioBG243)"),
                (235, 128, 128, "Y235(StudioWhite)"),
                (243, 128, 128, "Y243(FullBG243)"),
                (255, 128, 128, "Y255(FullWhite)"),
            ];
            for &(yv, uv, vv, label) in samples {
                let mut nv12 = vec![0u8; (w * h * 3 / 2) as usize];
                nv12[..(w * h) as usize].fill(yv);
                let uv_slice = &mut nv12[(w * h) as usize..];
                for px in uv_slice.chunks_exact_mut(2) {
                    px[0] = uv;
                    px[1] = vv;
                }
                let init = windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA {
                    pSysMem: nv12.as_ptr() as *const _,
                    SysMemPitch: w,
                    SysMemSlicePitch: 0,
                };
                let mut tex_opt = None;
                unsafe {
                    dev.CreateTexture2D(&desc, Some(&init), Some(&mut tex_opt)).unwrap();
                }
                let tex = tex_opt.unwrap();
                let bgra = vp.convert_and_readback(&tex, 0, 1).unwrap();
                let off = (32 * w as usize + 32) * 4;
                println!(
                    "  full_range={:<5} {:<20} -> RGB=({:3},{:3},{:3})",
                    full_range,
                    label,
                    bgra[off + 2],
                    bgra[off + 1],
                    bgra[off]
                );
            }
        }
    }

    #[test]
    fn probe_gpu_shader_nv12_to_bgra_matrix() {
        let Some((_, dev, ctx, name)) = enumerate_decode_d3d11_devices(None).0.into_iter().next() else {
            println!("No D3D11 device");
            return;
        };
        println!("Testing GpuShaderNv12ToBgra on: {name}");
        let (w, h) = (64u32, 64u32);
        for &full_range in &[false, true] {
            let sh = GpuShaderNv12ToBgra::new(
                dev.clone(),
                ctx.clone(),
                w,
                h,
                0,
                0,
                w,
                h,
                w,
                h,
                full_range,
            )
            .expect("GpuShaderNv12ToBgra::new");

            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: 0,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let tests: &[(&str, u8, u8, u8, (u8, u8, u8))] = &[
                ("StudioBlack", 16, 128, 128, if full_range { (16, 16, 16) } else { (0, 0, 0) }),
                ("StudioWhite", 235, 128, 128, if full_range { (235, 235, 235) } else { (255, 255, 255) }),
                ("FullWhite", 255, 128, 128, (255, 255, 255)),
            ];
            for &(label, yy, uu, vv, expected) in tests {
                let mut nv12 = vec![yy; (w * h) as usize];
                nv12.resize((w * h * 3 / 2) as usize, 128);
                for px in nv12[(w * h) as usize..].chunks_exact_mut(2) {
                    px[0] = uu;
                    px[1] = vv;
                }
                let init = D3D11_SUBRESOURCE_DATA {
                    pSysMem: nv12.as_ptr() as *const _,
                    SysMemPitch: w,
                    SysMemSlicePitch: 0,
                };
                let mut tex_opt = None;
                unsafe {
                    dev.CreateTexture2D(&desc, Some(&init), Some(&mut tex_opt)).unwrap();
                }
                let tex = tex_opt.unwrap();
                let bgra = sh.convert_and_readback(&tex, 0).unwrap();
                let off = (32 * w as usize + 32) * 4;
                let got = (bgra[off + 2], bgra[off + 1], bgra[off]);
                println!("  shader full_range={:<5} {:<12} -> RGB={:?}", full_range, label, got);
                assert!(
                    got.0.abs_diff(expected.0) <= 2
                        && got.1.abs_diff(expected.1) <= 2
                        && got.2.abs_diff(expected.2) <= 2,
                    "expected ~{expected:?}, got {got:?}"
                );
            }
        }
    }

    #[test]
    fn probe_mf_hw_decoder_prefers_gpu0() {
        let dec = MfHwDecoder::try_new().expect("MfHwDecoder::try_new");
        println!(
            "MF decoder init: is_hw={} gpu_index={:?} adapter={}",
            dec.is_hw(),
            dec.gpu_index(),
            dec.adapter_name()
        );
        let (devs, _) = enumerate_decode_d3d11_devices(None);
        if let Some((expected_idx, _, _, _)) = devs.first() {
            assert!(dec.is_hw(), "expected D3D11VA hardware decode");
            assert_eq!(dec.gpu_index(), Some(*expected_idx), "expected top-ranked GPU to be selected first");
        }
    }
}
