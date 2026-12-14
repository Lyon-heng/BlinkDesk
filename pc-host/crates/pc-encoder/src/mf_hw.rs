use crate::d3d11_vp::D3D11BgraToNv12Processor;
use crate::{EncodedPacket, EncoderBackend, EncoderConfig, VideoCodec, VideoEncoder};
use pc_capture::CapturedGpuFrame;
use std::collections::VecDeque;
use std::ptr::null_mut;
use tracing::info;
use windows::core::{Interface, VARIANT};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{
    eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_Base, eAVEncH264VProfile_High,
    eAVEncH264VProfile_Main, eAVEncH265VProfile_Main_420_8, ICodecAPI, IMFActivate,
    IMFDXGIDeviceManager, IMFMediaBuffer,
    IMFMediaEventGenerator, IMFSample, IMFTransform, MFCreateDXGIDeviceManager,
    MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Video, MFStartup, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_HEVC,
    MFVideoFormat_NV12, MFVideoInterlace_Progressive, CODECAPI_AVEncCommonBufferSize,
    CODECAPI_AVEncCommonLowLatency, CODECAPI_AVEncCommonRealTime,
    CODECAPI_AVEncVideoMaxNumRefFrame, MF_LOW_LATENCY,
    CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVEncVideoMaxQP, CODECAPI_AVEncVideoMinQP,
    CODECAPI_AVLowLatencyMode, MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, METransformHaveOutput,
    METransformNeedInput, MFSampleExtension_CleanPoint, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_SORTANDFILTER,
    MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MF_E_NOTACCEPTING,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT,
    MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
    MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION, MFSTARTUP_FULL,
};
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED,
};

const MF_E_NO_EVENTS_AVAILABLE: i32 = 0xC00D3E80_u32 as i32;

/// 读取 D3D11 设备对应的显卡 VendorId / LUID / 名称，用于多卡环境下只匹配带视频输出的显示显卡。
fn describe_d3d11_adapter(device: &ID3D11Device) -> (u32, u64, String) {
    let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() else {
        return (0, 0, "unknown".to_string());
    };
    let Ok(adapter) = (unsafe { dxgi_dev.GetAdapter() }) else {
        return (0, 0, "unknown".to_string());
    };
    let Ok(desc) = (unsafe { adapter.GetDesc() }) else {
        return (0, 0, "unknown".to_string());
    };
    let len = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..len]);
    let luid = ((desc.AdapterLuid.HighPart as u32 as u64) << 32) | (desc.AdapterLuid.LowPart as u64);
    (desc.VendorId, luid, name)
}

unsafe fn read_mft_friendly_name(act: &IMFActivate) -> String {
    let Ok(len) = act.GetStringLength(&MFT_FRIENDLY_NAME_Attribute) else {
        return "unknown-mft".to_string();
    };
    let mut buf = vec![0u16; (len as usize) + 1];
    if act
        .GetString(&MFT_FRIENDLY_NAME_Attribute, &mut buf, None)
        .is_ok()
    {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..end])
    } else {
        "unknown-mft".to_string()
    }
}

fn vendor_matches_mft(vendor_id: u32, mft_name: &str) -> bool {
    let lower = mft_name.to_ascii_lowercase();
    match vendor_id {
        0x8086 => lower.contains("intel") || lower.contains("qsv") || lower.contains("quick sync"),
        0x1002 => lower.contains("amd") || lower.contains("amf") || lower.contains("radeon"),
        0x10DE => lower.contains("nvidia") || lower.contains("nvenc"),
        _ => false,
    }
}

/// VBV（码控缓冲）字节数：**4 帧**的量，下限 48KB。
///
/// 这个值是延迟与文字清晰度的平衡点，不是随手取的：
/// - 太大（原实现是 `bitrate_kbps * 50` 字节 ≈ 0.4s）：编码器可以攒半秒的比特，
///   窗口滚动/拖动时瞬间吐出大突发，在 Pacer 和家宽上行队列里排成几十到几百毫秒延迟。
/// - 太小（Sunshine 用 1 帧 `bitrate/framerate`）：桌面文字在滚动时会因 QP 顶到上限而发虚。
///   那是给游戏画面做的取舍，不适用于本项目「桌面文字清晰」的目标。
/// - 4 帧（8Mbps/60fps ≈ 66KB）：足以吸收单帧复杂度波动，又不给突发留空间。
fn vbv_bytes_for(cfg: &EncoderConfig) -> u64 {
    let bytes_per_second = cfg.bitrate_kbps as u64 * 1000 / 8;
    let bytes_per_frame = bytes_per_second / cfg.fps.max(1) as u64;
    (bytes_per_frame * 4).max(48_000)
}

/// Probes whether any D3D11 hardware H.265 or H.264 Media Foundation Transform (AMD VCN / Intel QSV / NVENC) exists.
pub fn probe_mf_hardware_encoder(codec: VideoCodec) -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if MFStartup(MF_VERSION, MFSTARTUP_FULL).is_err() {
            return false;
        }
        let out_subtype = match codec {
            VideoCodec::H265 => MFVideoFormat_HEVC,
            VideoCodec::H264 => MFVideoFormat_H264,
        };
        let in_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: MFVideoFormat_NV12,
        };
        let out_info = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: out_subtype,
        };
        let mut ptr: *mut Option<IMFActivate> = null_mut();
        let mut count: u32 = 0;
        let ok = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&in_info),
            Some(&out_info),
            &mut ptr,
            &mut count,
        )
        .is_ok();
        if !ptr.is_null() {
            let slice = std::slice::from_raw_parts_mut(ptr, count as usize);
            for item in slice {
                *item = None;
            }
            CoTaskMemFree(Some(ptr as *const _));
        }
        ok && count > 0
    }
}

/// Universal D3D11 GPU Hardware Video Encoder using Windows Media Foundation `IMFTransform`.
/// Zero-copy GPU path: DXGI BGRA -> D3D11 VideoProcessor NV12 -> Hardware MFT (AMD AMF / Intel QSV / NVENC).
///
/// 这个结构跑在**独立编码线程**里，对外由 `MfHardwareEncoder` 持有。
/// 拆线程的原因：MFT 的 `ProcessInput` 到 `ProcessOutput` 之间是编码器内部流水线延迟
/// （实测 18ms），串行调用时每帧吞吐就等于这个延迟，60fps 的 16.7ms 预算永远差一口气。
/// 把喂帧和取包拆到两端之后，吞吐由编码器的真实处理能力决定，而不是"喂一帧等一帧"。
struct MfCodecCore {
    d3d11_device: ID3D11Device,
    d3d11_context: ID3D11DeviceContext,
    dxgi_manager: IMFDXGIDeviceManager,
    _reset_token: u32,
    vp: Option<D3D11BgraToNv12Processor>,
    transform: IMFTransform,
    event_gen: Option<IMFMediaEventGenerator>,
    is_async: bool,
    pending_need_input: u32,
    mft_provides_output_samples: bool,
    output_sample_bytes: u32,
    codec: VideoCodec,
    cfg: EncoderConfig,
    src_w: u32,
    src_h: u32,
    force_idr: bool,
    frame_index: u64,
    /// 流水模式：喂完一帧不等它吐出码流，返回值可能是前 1~2 帧的包。
    /// 串行等待时每帧吞吐 = 编码器内部流水线延迟（实测 15~20ms），这正是 60fps 被压到 30fps 的原因。
    pipeline: bool,
    /// 流水模式下每个已喂入帧的时间戳，出包时按 FIFO 对上，保证 RTP 时间戳不串帧。
    pending_pts: VecDeque<u64>,
    /// frame_dump 开关快照（创建时读一次环境变量，避免每帧两次 env 查询）。
    frame_dump_on: bool,
}

unsafe impl Send for MfCodecCore {}

impl MfCodecCore {
    /// 只创建 MFT 侧的全部资源。VideoProcessor（BGRA→NV12）由采集侧持有，
    /// 因为采集纹理是 DXGI 双缓冲轮换的，必须由采集线程同步转换进我们自己的 ring，
    /// 不能把 DXGI 纹理异步交给编码线程（会被下一帧覆写）。
    pub fn new_core(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        enc_w: u32,
        enc_h: u32,
        cfg: EncoderConfig,
        codec: VideoCodec,
    ) -> anyhow::Result<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL)
                .map_err(|e| anyhow::anyhow!("MFStartup failed: {e}"))?;

            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
        }

        let (transform, dxgi_manager, reset_token, is_async, mft_provides_output_samples, output_sample_bytes) =
            Self::init_mft(&device, enc_w, enc_h, &cfg, codec)?;

        let event_gen = if is_async {
            transform.cast::<IMFMediaEventGenerator>().ok()
        } else {
            None
        };

        // Trigger initial BeginStreaming / StartOfStream messages
        unsafe {
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| anyhow::anyhow!("MFT BEGIN_STREAMING failed: {e}"))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| anyhow::anyhow!("MFT START_OF_STREAM failed: {e}"))?;
        }

        // 实测结论：在单线程里做"喂完就走"的伪流水不成立。MFT 的 async 输出样本持有
        // NV12 ring 纹理引用，喂得比取得快时 ring 被占满，进而拖垮上游 DXGI 采集
        // （cap_p50 从 3ms 涨到 24ms、采集后端回退 GDI BitBlt），两次复现。
        // 真正的流水化必须把编码器放到独立线程、由 METransformHaveOutput 事件驱动，
        // 这里是单线程模型，强制串行。
        let pipeline = false;
        let _ = std::env::var("AGILECAPSULE_ENCODER_PIPELINE");

        info!(
            ?codec,
            enc_w,
            enc_h,
            fps = cfg.fps,
            bitrate_kbps = cfg.bitrate_kbps,
            is_async,
            pipeline,
            "Initialized Windows Media Foundation D3D11 GPU Hardware Encoder"
        );

        Ok(Self {
            d3d11_device: device,
            d3d11_context: context,
            dxgi_manager,
            _reset_token: reset_token,
            vp: None,
            transform,
            event_gen,
            is_async,
            pending_need_input: 0,
            mft_provides_output_samples,
            output_sample_bytes,
            codec,
            cfg,
            src_w,
            src_h,
            force_idr: true,
            frame_index: 0,
            pipeline,
            pending_pts: VecDeque::with_capacity(8),
            frame_dump_on: pc_capture::frame_dump::is_enabled(),
        })
    }

    fn init_mft(
        device: &ID3D11Device,
        enc_w: u32,
        enc_h: u32,
        cfg: &EncoderConfig,
        codec: VideoCodec,
    ) -> anyhow::Result<(IMFTransform, IMFDXGIDeviceManager, u32, bool, bool, u32)> {
        unsafe {
            let out_subtype = match codec {
                VideoCodec::H265 => MFVideoFormat_HEVC,
                VideoCodec::H264 => MFVideoFormat_H264,
            };
            let in_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: MFVideoFormat_NV12,
            };
            let out_info = MFT_REGISTER_TYPE_INFO {
                guidMajorType: MFMediaType_Video,
                guidSubtype: out_subtype,
            };

            let mut activators_ptr: *mut Option<IMFActivate> = null_mut();
            let mut count: u32 = 0;
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&in_info),
                Some(&out_info),
                &mut activators_ptr,
                &mut count,
            )
            .map_err(|e| anyhow::anyhow!("MFTEnumEx failed: {e}"))?;

            if count == 0 || activators_ptr.is_null() {
                if !activators_ptr.is_null() {
                    CoTaskMemFree(Some(activators_ptr as *const _));
                }
                anyhow::bail!("No Windows hardware MFT encoder available for {codec:?}");
            }

            let slice = std::slice::from_raw_parts_mut(activators_ptr, count as usize);
            let mut raw_activators: Vec<IMFActivate> = Vec::with_capacity(count as usize);
            for item in slice.iter_mut() {
                if let Some(act) = item.take() {
                    raw_activators.push(act);
                }
            }
            CoTaskMemFree(Some(activators_ptr as *const _));

            // 读取当前采集显示卡的 LUID / VendorId（带视频输出的那张卡，排除 Tesla V100 等纯计算卡）。
            let (dev_vendor_id, dev_luid_u64, dev_desc) = describe_d3d11_adapter(device);

            // 按与显示卡匹配度对所有硬件 MFT 排序：
            // 0 = LUID 精确匹配显示卡；1 = VendorId 匹配显示卡（如 Intel QSV / AMD AMF）；2 = 其余硬件 MFT。
            let mut candidates: Vec<(u8, String, IMFActivate)> = raw_activators
                .into_iter()
                .map(|act| {
                    let name = read_mft_friendly_name(&act);
                    let mft_luid = act.GetUINT64(&MFT_ENUM_ADAPTER_LUID).ok();
                    let prio = if dev_luid_u64 != 0 && mft_luid == Some(dev_luid_u64) {
                        0u8
                    } else if vendor_matches_mft(dev_vendor_id, &name) {
                        1u8
                    } else {
                        2u8
                    };
                    (prio, name, act)
                })
                .collect();
            candidates.sort_by_key(|(prio, _, _)| *prio);

            // 逐个尝试完整初始化（激活 + D3D_MANAGER + 输入输出媒体类型）：
            // 多卡/计算卡混插机器上，slice[0] 往往是 V100 注册的 NVIDIA MFT，
            // 绑定显示卡 D3D_MANAGER 会失败，必须继续尝试后续与显示卡匹配的 Intel/AMD MFT。
            let mut last_err = String::new();
            for (prio, mft_name, act) in candidates {
                match Self::try_init_single_mft(
                    &act,
                    device,
                    enc_w,
                    enc_h,
                    cfg,
                    codec,
                    out_subtype,
                ) {
                    Ok(ok) => {
                        info!(
                            mft = %mft_name,
                            adapter = %dev_desc,
                            vendor_id = format_args!("0x{:04X}", dev_vendor_id),
                            match_priority = prio,
                            "已选定匹配显示显卡的 Windows 硬件编码 MFT"
                        );
                        return Ok(ok);
                    }
                    Err(err) => {
                        tracing::warn!(
                            mft = %mft_name,
                            adapter = %dev_desc,
                            error = %err,
                            "硬件编码 MFT 与当前显示显卡不匹配或初始化失败，继续尝试下一个"
                        );
                        last_err = format!("{mft_name}: {err}");
                    }
                }
            }
            anyhow::bail!("All hardware MFT encoders failed for {codec:?} on {dev_desc}: {last_err}")
        }
    }

    unsafe fn try_init_single_mft(
        act: &IMFActivate,
        device: &ID3D11Device,
        enc_w: u32,
        enc_h: u32,
        cfg: &EncoderConfig,
        codec: VideoCodec,
        out_subtype: windows::core::GUID,
    ) -> anyhow::Result<(IMFTransform, IMFDXGIDeviceManager, u32, bool, bool, u32)> {
            let transform: IMFTransform = act
                .ActivateObject()
                .map_err(|e| anyhow::anyhow!("ActivateObject failed: {e}"))?;

            // Unlock Async MFT if required (common on AMD AMF & Intel QSV hardware MFTs)
            let mut is_async = false;
            let mut d3d11_aware = false;
            if let Ok(attrs) = transform.GetAttributes() {
                if attrs.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0 {
                    attrs
                        .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                        .map_err(|e| anyhow::anyhow!("Unlock async MFT failed: {e}"))?;
                    is_async = true;
                }
                d3d11_aware = attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0;
            }
            if !d3d11_aware {
                anyhow::bail!("Hardware MFT is not D3D11 aware");
            }

            // 关键：在 SetOutputType/SetInputType 之前给 MFT 打上 MF_LOW_LATENCY。
            // 这是 MediaFoundation 层唯一的"关掉编码器内部缓冲"开关，AMD AMF 的 H.264 MFT
            // 在非低延迟模式下默认会攒数帧（B 帧/前向参考/异步队列），表现为 ProcessInput 之后
            // 要等 15~20ms 才吐第一包，正好把 60fps（16.7ms 帧预算）压到 30fps。
            // Sunshine 在 MF 后端同样是在设置媒体类型前打这个标记。
            if let Ok(attrs) = transform.GetAttributes() {
                let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            }

            let mut reset_token: u32 = 0;
            let mut dxgi_mgr_opt: Option<IMFDXGIDeviceManager> = None;
            MFCreateDXGIDeviceManager(&mut reset_token, &mut dxgi_mgr_opt)
                .map_err(|e| anyhow::anyhow!("MFCreateDXGIDeviceManager failed: {e}"))?;
            let dxgi_manager = dxgi_mgr_opt.ok_or_else(|| anyhow::anyhow!("null DXGI device manager"))?;
            dxgi_manager
                .ResetDevice(device, reset_token)
                .map_err(|e| anyhow::anyhow!("IMFDXGIDeviceManager::ResetDevice failed: {e}"))?;

            transform
                .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, dxgi_manager.as_raw() as usize)
                .map_err(|e| anyhow::anyhow!("MFT_MESSAGE_SET_D3D_MANAGER failed: {e}"))?;

            // Configure low-latency high-clarity CodecAPI properties before setting stream types
            if let Ok(codec_api) = transform.cast::<ICodecAPI>() {
                let _ = codec_api.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true));
                // AVLowLatencyMode 只管"编码器能不能边收边出"，真正决定"要不要攒帧"的是下面这组：
                // CommonLowLatency（不允许 lookahead/多参考帧排队）、CommonRealTime（实时档）、
                // MaxNumRefFrame=1（单参考帧，去掉 B 帧之外的前向延迟来源）。
                // AMD MFT 对这几个 GUID 的支持是"部分生效"，设过去不保证一定被采纳，
                // 但实测下来它是 MF 路径上唯一能撬动 20ms 流水线延迟的旋钮。
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonLowLatency, &VARIANT::from(true));
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonRealTime, &VARIANT::from(true));
                let _ = codec_api.SetValue(&CODECAPI_AVEncVideoMaxNumRefFrame, &VARIANT::from(1u32));
                // Keep encode latency <8ms for 60fps headroom while using CBR/VBV + QP clamp for crisp text.
                // 试过 0（偏速度）：enc_p50 18.1→17.5，jb 无改善，画质有风险，回滚到 20（偏质量）。
                let _ = codec_api.SetValue(&CODECAPI_AVEncCommonQualityVsSpeed, &VARIANT::from(20u32));
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonRateControlMode,
                    &VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
                );
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMeanBitRate,
                    &VARIANT::from(cfg.bitrate_kbps * 1000),
                );
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMaxBitRate,
                    &VARIANT::from(cfg.bitrate_kbps.saturating_mul(1350)),
                );
                // VBV 从 ~0.4s 收到 4 帧：原来 bitrate_kbps*50 字节允许编码器攒 0.4 秒的比特，
                // 窗口滚动/拖动时会瞬间吐出大突发，在 Pacer 与家宽上行队列里排成几十到几百毫秒延迟。
                // 不照抄 Sunshine 的 1 帧——那是给游戏画面用的，本项目明确要求桌面文字清晰，
                // 1 帧缓冲会让滚动时 QP 直接顶到上限、文字发虚。4 帧是延迟/清晰度的平衡点。
                let vbv_bytes = vbv_bytes_for(&cfg);
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonBufferSize,
                    &VARIANT::from(vbv_bytes as u32),
                );
                // Clamp QP so desktop fonts and motion stay sharp instead of dropping to QP 45+ mush
                let _ = codec_api.SetValue(&CODECAPI_AVEncVideoMinQP, &VARIANT::from(14u32));
                let _ = codec_api.SetValue(&CODECAPI_AVEncVideoMaxQP, &VARIANT::from(34u32));
                let _ = codec_api.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                let gop = (cfg.fps as u32 * 10).max(30);
                let _ = codec_api.SetValue(&CODECAPI_AVEncMPVGOPSize, &VARIANT::from(gop));
            }

            // Output media type MUST be set before input media type on MF video encoders
            let out_type = MFCreateMediaType()?;
            out_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out_type.SetGUID(&MF_MT_SUBTYPE, &out_subtype)?;
            out_type.SetUINT32(&MF_MT_AVG_BITRATE, cfg.bitrate_kbps * 1000)?;
            out_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(enc_w, enc_h))?;
            out_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(cfg.fps.max(1) as u32, 1))?;
            out_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
            out_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // 显式标注 BT.709 Studio (16-235) 色彩空间，让硬件 MFT 写入正确 VUI
            let _ = out_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_VIDEO_PRIMARIES,
                windows::Win32::Media::MediaFoundation::MFVideoPrimaries_BT709.0 as u32,
            );
            let _ = out_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_YUV_MATRIX,
                windows::Win32::Media::MediaFoundation::MFVideoTransferMatrix_BT709.0 as u32,
            );
            let _ = out_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_VIDEO_NOMINAL_RANGE,
                windows::Win32::Media::MediaFoundation::MFNominalRange_16_235.0 as u32,
            );
            match codec {
                VideoCodec::H264 => {
                    // 优先 High Profile（CABAC + 8x8 变换显著消除桌面文字与动态马赛克），不支持时依次回退 Main / Base。
                    // 但**对端只声明 Baseline 时必须跳过 High**：协商是 Baseline、码流是 High，
                    // 手机这类只支持 Baseline 的硬件解码器会直接拒流，画面全黑。
                    let mut set_ok = false;
                    let high = crate::h264_high_allowed();
                    let mut candidates: Vec<u32> = Vec::with_capacity(3);
                    if high {
                        candidates.push(eAVEncH264VProfile_High.0 as u32);
                        candidates.push(eAVEncH264VProfile_Main.0 as u32);
                    } else {
                        // 只有 Baseline 一条路：Main 也用 CABAC，对端一样解不了
                        candidates.push(eAVEncH264VProfile_Base.0 as u32);
                    }
                    candidates.push(eAVEncH264VProfile_Base.0 as u32);
                    for prof in candidates {
                        let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, prof);
                        if transform.SetOutputType(0, &out_type, 0).is_ok() {
                            set_ok = true;
                            break;
                        }
                    }
                    if !set_ok {
                        transform
                            .SetOutputType(0, &out_type, 0)
                            .map_err(|e| anyhow::anyhow!("MFT SetOutputType({codec:?}, {enc_w}x{enc_h}) failed: {e}"))?;
                    }
                }
                VideoCodec::H265 => {
                    let _ = out_type.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH265VProfile_Main_420_8.0 as u32);
                    transform
                        .SetOutputType(0, &out_type, 0)
                        .map_err(|e| anyhow::anyhow!("MFT SetOutputType({codec:?}, {enc_w}x{enc_h}) failed: {e}"))?;
                }
            }

            // Configure D3D11 NV12 input type
            let in_type = MFCreateMediaType()?;
            in_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            in_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            in_type.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(enc_w, enc_h))?;
            in_type.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(cfg.fps.max(1) as u32, 1))?;
            in_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1))?;
            in_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            let _ = in_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_VIDEO_PRIMARIES,
                windows::Win32::Media::MediaFoundation::MFVideoPrimaries_BT709.0 as u32,
            );
            let _ = in_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_YUV_MATRIX,
                windows::Win32::Media::MediaFoundation::MFVideoTransferMatrix_BT709.0 as u32,
            );
            let _ = in_type.SetUINT32(
                &windows::Win32::Media::MediaFoundation::MF_MT_VIDEO_NOMINAL_RANGE,
                windows::Win32::Media::MediaFoundation::MFNominalRange_16_235.0 as u32,
            );
            transform
                .SetInputType(0, &in_type, 0)
                .map_err(|e| anyhow::anyhow!("MFT SetInputType(NV12, {enc_w}x{enc_h}) failed: {e}"))?;

            let out_info_flags = transform.GetOutputStreamInfo(0)?;
            let mft_provides_output_samples =
                (out_info_flags.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
            let output_sample_bytes = out_info_flags.cbSize.max(512 * 1024);

            Ok((
                transform,
                dxgi_manager,
                reset_token,
                is_async,
                mft_provides_output_samples,
                output_sample_bytes,
            ))
    }

    fn drain_nonblocking_events(&mut self) -> anyhow::Result<bool> {
        let Some(gen) = self.event_gen.as_ref() else {
            return Ok(false);
        };
        let mut saw_output = false;
        unsafe {
            loop {
                match gen.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Ok(ev) => {
                        let ev_type = ev.GetType().unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            saw_output = true;
                        }
                    }
                    Err(e) if e.code().0 == MF_E_NO_EVENTS_AVAILABLE => break,
                    Err(e) => return Err(anyhow::anyhow!("MFT GetEvent(NO_WAIT) failed: {e}")),
                }
            }
        }
        Ok(saw_output)
    }

    fn pull_output_packet(&mut self, pts_us: u64) -> anyhow::Result<Option<EncodedPacket>> {
        unsafe {
            let alloc_sample = if !self.mft_provides_output_samples {
                let sample = MFCreateSample()?;
                let buf = MFCreateMemoryBuffer(self.output_sample_bytes)?;
                sample.AddBuffer(&buf)?;
                Some(sample)
            } else {
                None
            };

            let mut out_buf = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: std::mem::ManuallyDrop::new(alloc_sample),
                dwStatus: 0,
                pEvents: std::mem::ManuallyDrop::new(None),
            }];
            let mut status: u32 = 0;

            let res = self.transform.ProcessOutput(0, &mut out_buf, &mut status);
            let out_sample = std::mem::ManuallyDrop::take(&mut out_buf[0].pSample);
            let _out_events = std::mem::ManuallyDrop::take(&mut out_buf[0].pEvents);

            match res {
                Ok(()) => {
                    let Some(sample) = out_sample else {
                        return Ok(None);
                    };
                    let clean_point = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
                    let contig: IMFMediaBuffer = if sample.GetBufferCount().unwrap_or(0) == 1 {
                        sample.GetBufferByIndex(0)?
                    } else {
                        sample.ConvertToContiguousBuffer()?
                    };
                    let mut data_ptr: *mut u8 = null_mut();
                    let mut cur_len: u32 = 0;
                    contig.Lock(&mut data_ptr, None, Some(&mut cur_len))?;
                    let bytes = if !data_ptr.is_null() && cur_len > 0 {
                        std::slice::from_raw_parts(data_ptr, cur_len as usize).to_vec()
                    } else {
                        Vec::new()
                    };
                    let _ = contig.Unlock();
                    if bytes.is_empty() {
                        return Ok(None);
                    }
                    let is_keyframe = clean_point || bitstream_has_idr(&bytes, self.codec);
                    Ok(Some(EncodedPacket {
                        codec: self.codec,
                        backend: self.backend_kind(),
                        is_keyframe,
                        pts_us,
                        data: bytes,
                    }))
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    if let Ok(new_type) = self.transform.GetOutputAvailableType(0, 0) {
                        let _ = self.transform.SetOutputType(0, &new_type, 0);
                    }
                    Ok(None)
                }
                Err(e) => Err(anyhow::anyhow!("MFT ProcessOutput failed: {e}")),
            }
        }
    }
}

/// 编码核心的内部方法（不实现 `VideoEncoder`，只被编码线程调用）。
impl MfCodecCore {

    fn reconfigure(&mut self, cfg: EncoderConfig) -> anyhow::Result<()> {
        self.reconfigure_with_source(self.src_w, self.src_h, cfg)
    }

    fn reconfigure_with_source(
        &mut self,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
    ) -> anyhow::Result<()> {
        let needs_rebuild = src_w != self.src_w
            || src_h != self.src_h
            || cfg.width != self.cfg.width
            || cfg.height != self.cfg.height
            || cfg.fps != self.cfg.fps;
        if needs_rebuild {
            // Drain/stop old MFT and recreate cleanly at the new source/target dimensions & frame-rate
            unsafe {
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            }
            let (enc_w, enc_h) = (cfg.width, cfg.height);
            let rebuilt = Self::new_core(
                self.d3d11_device.clone(),
                self.d3d11_context.clone(),
                src_w,
                src_h,
                enc_w,
                enc_h,
                cfg,
                self.codec,
            )?;
            *self = rebuilt;
            return Ok(());
        }

        if let Ok(codec_api) = self.transform.cast::<ICodecAPI>() {
            unsafe {
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMeanBitRate,
                    &VARIANT::from(cfg.bitrate_kbps * 1000),
                );
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMaxBitRate,
                    &VARIANT::from(cfg.bitrate_kbps.saturating_mul(1350)),
                );
                let vbv_bytes = vbv_bytes_for(&cfg);
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonBufferSize,
                    &VARIANT::from(vbv_bytes as u32),
                );
            }
        }
        self.cfg = cfg;
        self.force_idr = true;
        Ok(())
    }

    /// 仅调整码率时不重建 MFT、不强制关键帧，走 ICodecAPI::SetValue 快路径（<0.1ms）。
    fn update_bitrate(&mut self, cfg: EncoderConfig) {
        if let Ok(codec_api) = self.transform.cast::<ICodecAPI>() {
            unsafe {
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMeanBitRate,
                    &VARIANT::from(cfg.bitrate_kbps * 1000),
                );
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonMaxBitRate,
                    &VARIANT::from(cfg.bitrate_kbps.saturating_mul(1350)),
                );
                let vbv_bytes = vbv_bytes_for(&cfg);
                let _ = codec_api.SetValue(
                    &CODECAPI_AVEncCommonBufferSize,
                    &VARIANT::from(vbv_bytes as u32),
                );
            }
        }
        self.cfg = cfg;
    }

    fn force_next_keyframe(&mut self) {
        self.force_idr = true;
    }

    /// 历史同步路径：仅在 core 自己持有 VideoProcessor 时才可用（当前架构下 core 的 vp 为 None，
    /// BGRA→NV12 已移到采集侧）。保留是为了 `probe_mf_hardware_encoder` 之类的自检能复用。
    fn encode_frame_legacy(&mut self, frame: &CapturedGpuFrame) -> anyhow::Result<Option<EncodedPacket>> {
        let mut vp = self
            .vp
            .take()
            .ok_or_else(|| anyhow::anyhow!("encode_frame_legacy called on core without VideoProcessor"))?;
        let t0 = std::time::Instant::now();
        // frame_dump 开关缓存一次：原实现每帧调两次 std::env::var，在 Windows 上要拿进程环境块锁，
        // 实测会成为每帧数毫秒的热点。这里只在编码器创建时读一次环境变量。
        if self.frame_dump_on {
            let mut dump_buf = Vec::new();
            if let Ok((rw, rh)) = vp.readback_bgra_to_cpu(&frame.texture, &mut dump_buf) {
                pc_capture::frame_dump::dump_bgra(
                    &dump_buf,
                    rw,
                    rh,
                    "gpu",
                    pc_capture::cursor::visible_cursor_pos(),
                );
            }
        }
        vp.convert_bgra_to_nv12(&frame.texture)?;
        let t_vp = t0.elapsed();

        // 诊断：VP 转换后的 NV12 编码输入帧（I420 读回），核对编码输入是否已含双指针。
        if self.frame_dump_on {
            let mut i420 = Vec::new();
            if let Ok((nw, nh)) =
                vp.readback_scaled_nv12_to_i420(&frame.texture, &mut i420)
            {
                pc_capture::frame_dump::dump_i420(
                    &i420,
                    nw,
                    nh,
                    "nv12",
                    pc_capture::cursor::visible_cursor_pos(),
                );
            }
        }

        let t_wrap0 = std::time::Instant::now();
        let nv12_tex = vp.nv12_texture().clone();

        unsafe {
            let sample: IMFSample = MFCreateSample()?;
            let mf_buf: IMFMediaBuffer =
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &nv12_tex, 0, false)?;
            sample.AddBuffer(&mf_buf)?;
            let t_wrap = t_wrap0.elapsed();

            let dur_100ns = (10_000_000i64 / self.cfg.fps.max(1) as i64).max(1);
            let pts_100ns = (self.frame_index as i64) * dur_100ns;
            self.frame_index += 1;
            let t_set0 = std::time::Instant::now();
            let _ = sample.SetSampleTime(pts_100ns);
            let _ = sample.SetSampleDuration(dur_100ns);
            let t_set = t_set0.elapsed();

            let t_idr0 = std::time::Instant::now();
            if self.force_idr {
                if let Ok(codec_api) = self.transform.cast::<ICodecAPI>() {
                    let _ = codec_api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
                self.force_idr = false;
            }
            let t_idr = t_idr0.elapsed();

            if self.is_async {
                let t_need_in0 = std::time::Instant::now();
                let mut buffered_out = self.drain_nonblocking_events()?;
                while self.pending_need_input == 0 {
                    let Some(gen) = self.event_gen.as_ref() else {
                        break;
                    };
                    let ev = gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))?;
                    let ev_type = ev.GetType().unwrap_or(0);
                    if ev_type == METransformNeedInput.0 as u32 {
                        self.pending_need_input = self.pending_need_input.saturating_add(1);
                    } else if ev_type == METransformHaveOutput.0 as u32 {
                        buffered_out = true;
                    }
                }
                let t_need_in = t_need_in0.elapsed();

                let t_proc_in0 = std::time::Instant::now();
                self.pending_need_input = self.pending_need_input.saturating_sub(1);
                self.transform.ProcessInput(0, &sample, 0)?;
                let t_proc_in = t_proc_in0.elapsed();

                if self.pipeline {
                    // 流水模式：喂完就返回，把已有输出带出去（通常是前 1~2 帧），
                    // 不再为当前帧空等编码器流水线，吞吐由"编码器真实吞吐"决定而不是"流水线延迟"。
                    self.pending_pts.push_back(frame.timestamp_us);
                    // 在途帧上限 3：再多就说明编码器已经跟不上，丢弃本帧时间戳避免延迟无限增长。
                    while self.pending_pts.len() > 3 {
                        self.pending_pts.pop_front();
                    }
                    let mut out = None;
                    if buffered_out {
                        if let Some(front) = self.pending_pts.front().copied() {
                            if let Some(pkt) = self.pull_output_packet(front)? {
                                self.pending_pts.pop_front();
                                out = Some(pkt);
                            }
                        }
                    }
                    let t_total = t0.elapsed();
                    let (vp_v, vp_b, vp_f) = vp.last_breakdown_ms;
                    if t_total.as_millis() >= 12 && (self.frame_index <= 3 || self.frame_index % 60 == 0) {
                        tracing::info!(
                            frame = self.frame_index,
                            vp_ms = t_vp.as_secs_f64() * 1000.0,
                            wrap_ms = t_wrap.as_secs_f64() * 1000.0,
                            set_ms = t_set.as_secs_f64() * 1000.0,
                            idr_ms = t_idr.as_secs_f64() * 1000.0,
                            vp_view_ms = vp_v,
                            vp_blt_ms = vp_b,
                            vp_flush_ms = vp_f,
                            need_in_ms = t_need_in.as_secs_f64() * 1000.0,
                            proc_in_ms = t_proc_in.as_secs_f64() * 1000.0,
                            total_ms = t_total.as_secs_f64() * 1000.0,
                            inflight = self.pending_pts.len(),
                            "MF pipeline encode frame"
                        );
                    }
                    return Ok(out);
                }

                let t_wait_out0 = std::time::Instant::now();
                if !buffered_out {
                    while let Some(gen) = self.event_gen.as_ref() {
                        let ev = gen.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))?;
                        let ev_type = ev.GetType().unwrap_or(0);
                        if ev_type == METransformNeedInput.0 as u32 {
                            self.pending_need_input = self.pending_need_input.saturating_add(1);
                        } else if ev_type == METransformHaveOutput.0 as u32 {
                            break;
                        }
                    }
                }
                let t_wait_out = t_wait_out0.elapsed();

                let t_pull0 = std::time::Instant::now();
                let out = self.pull_output_packet(frame.timestamp_us);
                let t_pull = t_pull0.elapsed();
                let t_total = t0.elapsed();
                let (vp_v, vp_b, vp_f) = vp.last_breakdown_ms;
                if t_total.as_millis() >= 15 && (self.frame_index <= 3 || self.frame_index % 60 == 0) {
                    tracing::info!(
                        frame = self.frame_index,
                        vp_ms = t_vp.as_secs_f64() * 1000.0,
                        wrap_ms = t_wrap.as_secs_f64() * 1000.0,
                        set_ms = t_set.as_secs_f64() * 1000.0,
                        idr_ms = t_idr.as_secs_f64() * 1000.0,
                        vp_view_ms = vp_v,
                        vp_blt_ms = vp_b,
                        vp_flush_ms = vp_f,
                        need_in_ms = t_need_in.as_secs_f64() * 1000.0,
                        proc_in_ms = t_proc_in.as_secs_f64() * 1000.0,
                        wait_out_ms = t_wait_out.as_secs_f64() * 1000.0,
                        pull_ms = t_pull.as_secs_f64() * 1000.0,
                        total_ms = t_total.as_secs_f64() * 1000.0,
                        buffered_out,
                        pending_in = self.pending_need_input,
                        "Slow MF async encode frame breakdown"
                    );
                }

                return out;
            } else {
                match self.transform.ProcessInput(0, &sample, 0) {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        let _ = self.pull_output_packet(frame.timestamp_us)?;
                        self.transform.ProcessInput(0, &sample, 0)?;
                    }
                    Err(e) => return Err(anyhow::anyhow!("Sync MFT ProcessInput failed: {e}")),
                }
                return self.pull_output_packet(frame.timestamp_us);
            }
        }
    }

    /// 非阻塞喂帧：VP 转换 + 打包 + ProcessInput，不等输出。
    /// 返回 `Ok(false)` 表示编码器当前不接帧（没有 NeedInput 配额），调用方应丢帧保实时。
    /// 非阻塞喂帧：把采集侧已经转换好的 NV12 纹理打包喂给 MFT，不等输出。
    /// 返回 `Ok(false)` 表示编码器当前不接帧（没有 NeedInput 配额），调用方应丢帧保实时。
    fn submit_nv12(&mut self, nv12_tex: &ID3D11Texture2D, timestamp_us: u64) -> anyhow::Result<bool> {
        if self.pending_need_input == 0 {
            let _ = self.drain_nonblocking_events()?;
        }
        if self.pending_need_input == 0 && self.is_async {
            return Ok(false);
        }

        unsafe {
            let sample: IMFSample = MFCreateSample()?;
            let mf_buf: IMFMediaBuffer =
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, nv12_tex, 0, false)?;
            sample.AddBuffer(&mf_buf)?;

            let dur_100ns = (10_000_000i64 / self.cfg.fps.max(1) as i64).max(1);
            let pts_100ns = (self.frame_index as i64) * dur_100ns;
            self.frame_index += 1;
            let _ = sample.SetSampleTime(pts_100ns);
            let _ = sample.SetSampleDuration(dur_100ns);

            if self.force_idr {
                if let Ok(codec_api) = self.transform.cast::<ICodecAPI>() {
                    let _ = codec_api
                        .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
                }
                self.force_idr = false;
            }

            if self.is_async {
                self.pending_need_input = self.pending_need_input.saturating_sub(1);
                self.transform.ProcessInput(0, &sample, 0)?;
            } else {
                match self.transform.ProcessInput(0, &sample, 0) {
                    Ok(()) => {}
                    Err(e) if e.code() == MF_E_NOTACCEPTING => {
                        let _ = self.pull_output_packet(0)?;
                        self.transform.ProcessInput(0, &sample, 0)?;
                    }
                    Err(e) => return Err(anyhow::anyhow!("Sync MFT ProcessInput failed: {e}")),
                }
            }
        }

        self.pending_pts.push_back(timestamp_us);
        while self.pending_pts.len() > 6 {
            self.pending_pts.pop_front();
        }
        Ok(true)
    }

    /// 非阻塞收包：把当前已就绪的输出全部取出来，时间戳按 FIFO 对上。
    fn collect_packets(&mut self, max: usize) -> Vec<EncodedPacket> {
        let mut out = Vec::new();
        for _ in 0..max {
            let pts = self.pending_pts.front().copied().unwrap_or(0);
            match self.pull_output_packet(pts) {
                Ok(Some(p)) => {
                    self.pending_pts.pop_front();
                    out.push(p);
                }
                Ok(None) => break,
                Err(_) => break,
            }
        }
        out
    }

    fn device(&self) -> &ID3D11Device {
        &self.d3d11_device
    }

    fn context(&self) -> &ID3D11DeviceContext {
        &self.d3d11_context
    }

    fn codec_kind(&self) -> VideoCodec {
        self.codec
    }

    fn backend_kind(&self) -> EncoderBackend {
        match self.codec {
            VideoCodec::H265 => EncoderBackend::HardwareMfH265,
            VideoCodec::H264 => EncoderBackend::HardwareMfH264,
        }
    }
}

impl Drop for MfCodecCore {
    fn drop(&mut self) {
        unsafe {
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
        let _ = &self.dxgi_manager;
    }
}

const fn pack_u32_pair(hi: u32, lo: u32) -> u64 {
    ((hi as u64) << 32) | (lo as u64)
}

// ============================================================================
// 双线程外壳：采集侧（BGRA→NV12 转换 + 提交）与编码侧（MFT 喂帧 + 收包）解耦
// ============================================================================

/// 采集线程与编码线程之间的帧提交队列深度。1 帧已足够让编码线程保持忙碌，
/// 再深只会增加端到端延迟（每多排一帧就多 16ms）。
const ENC_QUEUE_DEPTH: usize = 2;

/// `ID3D11Texture2D` 是 COM 接口指针，本身不自动实现 Send。
/// 这里跨线程传递的只是同一个 D3D11 设备上的纹理引用（AddRef 后的克隆），
/// 且设备已开 `SetMultithreadProtected`，因此手工标记 Send 是安全的。
struct SendTex(ID3D11Texture2D);
unsafe impl Send for SendTex {}

enum CoreMsg {
    Frame { tex: SendTex, ts_us: u64 },
    Keyframe,
    SetBitrate(EncoderConfig),
    Reconfigure {
        src_w: u32,
        src_h: u32,
        enc_w: u32,
        enc_h: u32,
        cfg: EncoderConfig,
        ack: std::sync::mpsc::SyncSender<anyhow::Result<()>>,
    },
    Shutdown,
}

fn core_thread(
    mut core: MfCodecCore,
    rx: std::sync::mpsc::Receiver<CoreMsg>,
    tx_pkt: std::sync::mpsc::SyncSender<EncodedPacket>,
) {
    use std::sync::mpsc::RecvTimeoutError;
    // 空闲轮询间隔：编码器出包事件是异步的，这里靠短轮询把已就绪的输出及时取走。
    let tick = std::time::Duration::from_micros(400);
    loop {
        // 每轮先把已就绪的输出取干净，避免 MFT 输出样本长期占着 NV12 ring 纹理。
        for p in core.collect_packets(4) {
            if tx_pkt.send(p).is_err() {
                return;
            }
        }
        match rx.recv_timeout(tick) {
            Ok(CoreMsg::Frame { tex, ts_us }) => {
                if let Err(err) = core.submit_nv12(&tex.0, ts_us) {
                    tracing::warn!(error = %err, "MF encoder thread submit failed");
                }
            }
            Ok(CoreMsg::Keyframe) => core.force_next_keyframe(),
            Ok(CoreMsg::SetBitrate(cfg)) => core.update_bitrate(cfg),
            Ok(CoreMsg::Reconfigure {
                src_w,
                src_h,
                enc_w,
                enc_h,
                cfg,
                ack,
            }) => {
                let res = MfCodecCore::new_core(
                    core.device().clone(),
                    core.context().clone(),
                    src_w,
                    src_h,
                    enc_w,
                    enc_h,
                    cfg,
                    core.codec_kind(),
                );
                match res {
                    Ok(new_core) => {
                        core = new_core;
                        let _ = ack.send(Ok(()));
                    }
                    Err(err) => {
                        let _ = ack.send(Err(err));
                    }
                }
            }
            Ok(CoreMsg::Shutdown) => break,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for p in core.collect_packets(8) {
        let _ = tx_pkt.send(p);
    }
}

/// GPU 硬件编码器的对外句柄（实现 `VideoEncoder`）。
///
/// 结构：采集侧负责 BGRA→NV12 转换（必须同步，DXGI 采集纹理是双缓冲轮换的，
/// 异步交给别的线程会被下一帧覆写），编码侧独立线程负责 MFT 喂帧与取包。
pub struct MfHardwareEncoder {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vp: D3D11BgraToNv12Processor,
    tx: Option<std::sync::mpsc::SyncSender<CoreMsg>>,
    rx_pkt: std::sync::mpsc::Receiver<EncodedPacket>,
    join: Option<std::thread::JoinHandle<()>>,
    backend: EncoderBackend,
    cfg: EncoderConfig,
    src_w: u32,
    src_h: u32,
    pending_keyframe: bool,
    submitted: u64,
    dropped: u64,
    last_drop_log: std::time::Instant,
}

unsafe impl Send for MfHardwareEncoder {}

impl MfHardwareEncoder {
    pub fn try_new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
        codec: VideoCodec,
    ) -> anyhow::Result<Self> {
        let vp = D3D11BgraToNv12Processor::new(
            device.clone(),
            context.clone(),
            src_w,
            src_h,
            cfg.width,
            cfg.height,
        )?;
        let (enc_w, enc_h) = vp.output_size();

        let core = MfCodecCore::new_core(
            device.clone(),
            context.clone(),
            src_w,
            src_h,
            enc_w,
            enc_h,
            cfg.clone(),
            codec,
        )?;
        let backend = match codec {
            VideoCodec::H265 => EncoderBackend::HardwareMfH265,
            VideoCodec::H264 => EncoderBackend::HardwareMfH264,
        };

        let (tx, rx) = std::sync::mpsc::sync_channel::<CoreMsg>(ENC_QUEUE_DEPTH);
        let (tx_pkt, rx_pkt) = std::sync::mpsc::sync_channel::<EncodedPacket>(8);
        let join = std::thread::Builder::new()
            .name("mf-hw-encoder".into())
            .spawn(move || core_thread(core, rx, tx_pkt))
            .map_err(|e| anyhow::anyhow!("spawn mf encoder thread failed: {e}"))?;

        info!(
            backend = backend.as_str(),
            enc_w,
            enc_h,
            fps = cfg.fps,
            "MF hardware encoder thread started"
        );

        Ok(Self {
            device,
            context,
            vp,
            tx: Some(tx),
            rx_pkt,
            join: Some(join),
            backend,
            cfg,
            src_w,
            src_h,
            pending_keyframe: false,
            submitted: 0,
            dropped: 0,
            last_drop_log: std::time::Instant::now(),
        })
    }

    fn send_keyframe_if_pending(&mut self) {
        if !self.pending_keyframe {
            return;
        }
        if let Some(tx) = self.tx.as_ref() {
            if tx.try_send(CoreMsg::Keyframe).is_ok() {
                self.pending_keyframe = false;
            }
        }
    }
}

impl VideoEncoder for MfHardwareEncoder {
    fn backend(&self) -> EncoderBackend {
        self.backend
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
        let needs_rebuild = src_w != self.src_w
            || src_h != self.src_h
            || cfg.width != self.cfg.width
            || cfg.height != self.cfg.height
            || cfg.fps != self.cfg.fps;
        if !needs_rebuild {
            self.cfg = cfg.clone();
            let Some(tx) = self.tx.as_ref() else {
                anyhow::bail!("encoder thread already stopped");
            };
            tx.send(CoreMsg::SetBitrate(cfg))
                .map_err(|_| anyhow::anyhow!("encoder thread disconnected"))?;
            return Ok(());
        }

        let vp = D3D11BgraToNv12Processor::new(
            self.device.clone(),
            self.context.clone(),
            src_w,
            src_h,
            cfg.width,
            cfg.height,
        )?;
        let (enc_w, enc_h) = vp.output_size();
        self.vp = vp;
        self.src_w = src_w;
        self.src_h = src_h;
        self.cfg = cfg.clone();

        let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel::<anyhow::Result<()>>(1);
        let msg = CoreMsg::Reconfigure {
            src_w,
            src_h,
            enc_w,
            enc_h,
            cfg,
            ack: ack_tx,
        };
        let Some(tx) = self.tx.as_ref() else {
            anyhow::bail!("encoder thread already stopped");
        };
        // 阻塞投递：队列里最多 2 帧，等编码线程取走即可，不会长时间卡住采集。
        tx.send(msg)
            .map_err(|_| anyhow::anyhow!("encoder thread disconnected"))?;
        match ack_rx.recv_timeout(std::time::Duration::from_secs(3)) {
            Ok(Ok(())) => {
                self.pending_keyframe = true;
                Ok(())
            }
            Ok(Err(err)) => Err(err),
            Err(_) => anyhow::bail!("encoder thread reconfigure timed out"),
        }
    }

    fn force_next_keyframe(&mut self) {
        self.pending_keyframe = true;
        self.send_keyframe_if_pending();
    }

    fn encode_gpu_frame(
        &mut self,
        frame: &CapturedGpuFrame,
    ) -> anyhow::Result<Option<EncodedPacket>> {
        // 1. 先把编码线程已经产出的包取回来（它可能领先采集 1~2 帧）
        let mut got = self.rx_pkt.try_recv().ok();

        // 2. 采集侧同步转换：DXGI 纹理下一帧就会被覆写，必须立刻落到我们自己的 NV12 ring
        self.vp.convert_bgra_to_nv12(&frame.texture)?;
        let nv12 = SendTex(self.vp.nv12_texture().clone());

        // 3. 提交给编码线程；队列满说明编码跟不上，丢新帧保实时（绝不堆积）
        self.send_keyframe_if_pending();
        let Some(tx) = self.tx.as_ref() else {
            anyhow::bail!("encoder thread already stopped");
        };
        match tx.try_send(CoreMsg::Frame {
            tex: nv12,
            ts_us: frame.timestamp_us,
        }) {
            Ok(()) => self.submitted += 1,
            Err(std::sync::mpsc::TrySendError::Full(_)) => {
                self.dropped += 1;
                if self.last_drop_log.elapsed() >= std::time::Duration::from_secs(5) {
                    self.last_drop_log = std::time::Instant::now();
                    tracing::info!(
                        submitted = self.submitted,
                        dropped = self.dropped,
                        "MF encoder queue full, dropping frames to keep latency"
                    );
                }
            }
            Err(std::sync::mpsc::TrySendError::Disconnected(_)) => {
                anyhow::bail!("encoder thread disconnected")
            }
        }

        if got.is_none() {
            got = self.rx_pkt.try_recv().ok();
        }
        Ok(got)
    }
}

impl Drop for MfHardwareEncoder {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(CoreMsg::Shutdown);
            drop(tx);
        }
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

fn bitstream_has_idr(annex_b: &[u8], codec: VideoCodec) -> bool {
    let mut i = 0usize;
    while i + 4 <= annex_b.len() {
        let sc = if annex_b[i..].starts_with(&[0, 0, 0, 1]) {
            4
        } else if annex_b[i..].starts_with(&[0, 0, 1]) {
            3
        } else {
            i += 1;
            continue;
        };
        let hdr = match annex_b.get(i + sc) {
            Some(&b) => b,
            None => break,
        };
        match codec {
            VideoCodec::H264 => {
                if (hdr & 0x1F) == 5 {
                    return true;
                }
            }
            VideoCodec::H265 => {
                let nal_type = (hdr >> 1) & 0x3F;
                if matches!(nal_type, 19 | 20 | 21) {
                    return true;
                }
            }
        }
        i += sc + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    #[test]
    fn mf_hardware_gpu_encoder_roundtrip_if_available() {
        let has_h264 = probe_mf_hardware_encoder(VideoCodec::H264);
        let has_h265 = probe_mf_hardware_encoder(VideoCodec::H265);
        println!("MF hardware probe: H264={has_h264} H265={has_h265}");
        if !has_h264 && !has_h265 {
            return;
        }

        let mut dev = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .expect("D3D11CreateDevice");
        }
        let dev = dev.unwrap();
        let ctx = ctx.unwrap();

        let desc = D3D11_TEXTURE2D_DESC {
            Width: 2560,
            Height: 1440,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex_opt = None;
        unsafe { dev.CreateTexture2D(&desc, None, Some(&mut tex_opt)).unwrap() };
        let tex = tex_opt.unwrap();

        for codec in [VideoCodec::H265, VideoCodec::H264] {
            if !probe_mf_hardware_encoder(codec) {
                continue;
            }
            let mut enc = MfHardwareEncoder::try_new(
                dev.clone(),
                ctx.clone(),
                2560,
                1440,
                EncoderConfig {
                    width: 1920,
                    height: 1080,
                    fps: 120,
                    bitrate_kbps: 25_000,
                },
                codec,
            )
            .expect("MfHardwareEncoder::try_new");

            let t0 = std::time::Instant::now();
            for i in 0..10u64 {
                let gpu_frame = CapturedGpuFrame {
                    texture: tex.clone(),
                    width: 2560,
                    height: 1440,
                    timestamp_us: i * 8_333,
                    monitor_index: 0,
                    dirty_rects_count: 1,
                };
                let pkt = enc
                    .encode_gpu_frame(&gpu_frame)
                    .expect("encode_gpu_frame")
                    .expect("packet");
                assert!(!pkt.data.is_empty());
                if i == 0 {
                    assert!(pkt.is_keyframe, "first frame must be keyframe for {codec:?}");
                }
            }
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            println!("Encoded 10x 2560x1440->1080p frames on {codec:?} HW MFT in {elapsed_ms:.2} ms ({:.2} ms/frame)", elapsed_ms / 10.0);

            enc.reconfigure(EncoderConfig {
                width: 1920,
                height: 1080,
                fps: 120,
                bitrate_kbps: 25_000,
            })
            .expect("reconfigure");

            let mut rtv_opt = None;
            unsafe { dev.CreateRenderTargetView(&tex, None, Some(&mut rtv_opt)).unwrap() };
            let rtv = rtv_opt.unwrap();
            let mut times_ms = Vec::with_capacity(30);
            for j in 0..30u64 {
                let color = [((j * 13) % 255) as f32 / 255.0, ((j * 7) % 255) as f32 / 255.0, ((j * 29) % 255) as f32 / 255.0, 1.0];
                unsafe { ctx.ClearRenderTargetView(&rtv, &color); }
                let t_f = std::time::Instant::now();
                let pkt = enc
                    .encode_gpu_frame(&CapturedGpuFrame {
                        texture: tex.clone(),
                        width: 2560,
                        height: 1440,
                        timestamp_us: (10 + j) * 8_333,
                        monitor_index: 0,
                        dirty_rects_count: 1,
                    })
                    .expect("post-reconfigure encode")
                    .expect("post-reconfigure packet");
                if j == 0 {
                    assert!(pkt.is_keyframe, "first frame after reconfigure must be keyframe");
                }
                times_ms.push(t_f.elapsed().as_secs_f64() * 1000.0);
            }
            let mut sorted = times_ms.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let p50 = sorted[sorted.len() / 2];
            println!("{codec:?} 30x changing 2560x1440->1080p@120fps: p50={p50:.2}ms");
        }
    }
}
