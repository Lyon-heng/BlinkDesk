use crate::d3d11_vp::D3D11BgraToNv12Processor;
use crate::{EncodedPacket, EncoderBackend, EncoderConfig, VideoCodec, VideoEncoder};
use pc_capture::CapturedGpuFrame;
use std::ffi::c_void;
use std::ptr::null_mut;
use tracing::{info, warn};
use windows::core::{s, w, Interface, GUID};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_CPU_ACCESS_WRITE,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

// NVIDIA Video Codec SDK 12.0 ABI（所有结构体尺寸与偏移已对照 nvEncodeAPI.h 12.0 校验，见底部单元测试）
const NVENCAPI_MAJOR_VERSION: u32 = 12;
const NVENCAPI_MINOR_VERSION: u32 = 0;
const NVENCAPI_VERSION: u32 = NVENCAPI_MAJOR_VERSION | (NVENCAPI_MINOR_VERSION << 24);

const fn nvenc_struct_ver(ver: u32) -> u32 {
    NVENCAPI_VERSION | (ver << 16) | (0x7 << 28)
}

const NV_ENCODE_API_FUNCTION_LIST_VER: u32 = nvenc_struct_ver(2);
const NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER: u32 = nvenc_struct_ver(1);
const NV_ENC_CREATE_BITSTREAM_BUFFER_VER: u32 = nvenc_struct_ver(1);
const NV_ENC_RC_PARAMS_VER: u32 = nvenc_struct_ver(1);
const NV_ENC_CONFIG_VER: u32 = nvenc_struct_ver(8) | (1u32 << 31);
const NV_ENC_INITIALIZE_PARAMS_VER: u32 = nvenc_struct_ver(5) | (1u32 << 31);
const NV_ENC_PRESET_CONFIG_VER: u32 = nvenc_struct_ver(4) | (1u32 << 31);
const NV_ENC_PIC_PARAMS_VER: u32 = nvenc_struct_ver(6) | (1u32 << 31);
const NV_ENC_LOCK_BITSTREAM_VER: u32 = nvenc_struct_ver(2);
const NV_ENC_MAP_INPUT_RESOURCE_VER: u32 = nvenc_struct_ver(4);
const NV_ENC_REGISTER_RESOURCE_VER: u32 = nvenc_struct_ver(4);

const NV_ENC_DEVICE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX: u32 = 0;
const NV_ENC_BUFFER_FORMAT_NV12: u32 = 0x0000_0001;
const NV_ENC_INPUT_IMAGE: u32 = 0;
const NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY: u32 = 3;
const NV_ENC_PARAMS_RC_CBR: u32 = 2;
const NV_ENC_PIC_STRUCT_FRAME: u32 = 1;
const NV_ENC_PIC_FLAG_FORCEIDR: u32 = 0x02;
const NV_ENC_PIC_TYPE_IDR: u32 = 3;

const NV_ENC_CODEC_HEVC_GUID: GUID = GUID::from_u128(0x790cdc88_4522_4d7b_9425_bda9975f7603);
const NV_ENC_CODEC_H264_GUID: GUID = GUID::from_u128(0x6bc82762_4e63_4ca4_aa85_1e50f321f6bf);
const NV_ENC_HEVC_PROFILE_MAIN_GUID: GUID = GUID::from_u128(0xb514c39a_b55b_40fa_878f_f1253b4dfdec);
const NV_ENC_H264_PROFILE_HIGH_GUID: GUID = GUID::from_u128(0xe7cbc309_4f7a_4b89_af2a_d537c92be310);
const NV_ENC_PRESET_P1_GUID: GUID = GUID::from_u128(0xfc0a8d3e_45f8_4cf8_80c7_298871590ebf);

type NvEncStatus = i32;
const NV_ENC_SUCCESS: NvEncStatus = 0;

#[repr(C)]
struct NvEncOpenEncodeSessionExParams {
    version: u32,
    device_type: u32,
    device: *mut c_void,
    reserved: *mut c_void,
    api_version: u32,
    reserved1: [u32; 253],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncCreateBitstreamBuffer {
    version: u32,
    size: u32,
    memory_heap: u32,
    reserved: u32,
    bitstream_buffer: *mut c_void,
    bitstream_buffer_ptr: *mut c_void,
    reserved1: [u32; 58],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncLockBitstream {
    version: u32,
    flags: u32,
    output_bitstream: *mut c_void,
    slice_offsets: *mut u32,
    frame_idx: u32,
    hw_encode_status: u32,
    num_slices: u32,
    bitstream_size_in_bytes: u32,
    output_timestamp: u64,
    output_duration: u64,
    bitstream_buffer_ptr: *mut c_void,
    picture_type: u32,
    picture_struct: u32,
    _rest: [u8; 1472],
}

#[repr(C)]
struct NvEncRegisterResource {
    version: u32,
    resource_type: u32,
    width: u32,
    height: u32,
    pitch: u32,
    sub_resource_index: u32,
    resource_to_register: *mut c_void,
    registered_resource: *mut c_void,
    buffer_format: u32,
    buffer_usage: u32,
    _rest: [u8; 1488],
}

#[repr(C)]
struct NvEncMapInputResource {
    version: u32,
    sub_resource_index: u32,
    input_resource: *mut c_void,
    registered_resource: *mut c_void,
    mapped_resource: *mut c_void,
    mapped_buffer_fmt: u32,
    _rest: [u8; 1508],
}

#[repr(C)]
struct NvEncPicParams {
    version: u32,
    input_width: u32,
    input_height: u32,
    input_pitch: u32,
    encode_pic_flags: u32,
    frame_idx: u32,
    input_timestamp: u64,
    input_duration: u64,
    input_buffer: *mut c_void,
    output_bitstream: *mut c_void,
    completion_event: *mut c_void,
    buffer_fmt: u32,
    picture_struct: u32,
    picture_type: u32,
    _rest: [u8; 3284],
}

#[repr(C)]
struct NvEncRcParams {
    version: u32,
    rate_control_mode: u32,
    const_qp: [u32; 3],
    average_bit_rate: u32,
    max_bit_rate: u32,
    vbv_buffer_size: u32,
    vbv_initial_delay: u32,
    flags: u32,
    min_qp: [u32; 3],
    max_qp: [u32; 3],
    initial_rc_qp: [u32; 3],
    temporal_layer_idx_mask: u32,
    temporal_layer_qp: [u8; 8],
    target_quality: u8,
    target_quality_lsb: u8,
    lookahead_depth: u16,
    low_delay_key_frame_scale: u8,
    y_dc_qp_offset: i8,
    cb_dc_qp_offset: i8,
    cr_dc_qp_offset: i8,
    qp_map_mode: u32,
    multi_pass: u32,
    _rest: [u32; 6],
}

#[repr(C)]
struct NvEncConfig {
    version: u32,
    profile_guid: GUID,
    gop_length: u32,
    frame_interval_p: i32,
    mono_chrome_encoding: u32,
    frame_field_mode: u32,
    mv_precision: u32,
    rc_params: NvEncRcParams,
    encode_codec_config: [u8; 1792],
    reserved: [u32; 278],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncPresetConfig {
    version: u32,
    _pad: u32,
    preset_cfg: NvEncConfig,
    reserved1: [u32; 256],
    reserved2: [*mut c_void; 64],
}

#[repr(C)]
struct NvEncInitializeParams {
    version: u32,
    encode_guid: GUID,
    preset_guid: GUID,
    encode_width: u32,
    encode_height: u32,
    dar_width: u32,
    dar_height: u32,
    frame_rate_num: u32,
    frame_rate_den: u32,
    enable_encode_async: u32,
    enable_ptd_flags: u32,
    priv_data_size: u32,
    reserved_before_priv: u32,
    _pad0: u32,
    priv_data: *mut c_void,
    encode_config: *mut NvEncConfig,
    max_encode_width: u32,
    max_encode_height: u32,
    max_me_hint_counts_per_block: [u32; 2],
    _pad_to_tuning: [u8; 24],
    tuning_info: u32,
    buffer_format: u32,
    _rest: [u8; 1664],
}

#[repr(C)]
struct NvEncodeApiFunctionList {
    version: u32,
    reserved: u32,
    _before_init: [*mut c_void; 11],
    nv_enc_initialize_encoder: Option<
        unsafe extern "system" fn(*mut c_void, *mut NvEncInitializeParams) -> NvEncStatus,
    >,
    _between_init_and_bs: [*mut c_void; 2],
    nv_enc_create_bitstream_buffer: Option<
        unsafe extern "system" fn(*mut c_void, *mut NvEncCreateBitstreamBuffer) -> NvEncStatus,
    >,
    nv_enc_destroy_bitstream_buffer:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvEncStatus>,
    nv_enc_encode_picture:
        Option<unsafe extern "system" fn(*mut c_void, *mut NvEncPicParams) -> NvEncStatus>,
    nv_enc_lock_bitstream:
        Option<unsafe extern "system" fn(*mut c_void, *mut NvEncLockBitstream) -> NvEncStatus>,
    nv_enc_unlock_bitstream:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvEncStatus>,
    _between_unlock_and_map: [*mut c_void; 6],
    nv_enc_map_input_resource: Option<
        unsafe extern "system" fn(*mut c_void, *mut NvEncMapInputResource) -> NvEncStatus,
    >,
    nv_enc_unmap_input_resource:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvEncStatus>,
    nv_enc_destroy_encoder: Option<unsafe extern "system" fn(*mut c_void) -> NvEncStatus>,
    _invalidate_ref_frames: *mut c_void,
    nv_enc_open_encode_session_ex: Option<
        unsafe extern "system" fn(*mut NvEncOpenEncodeSessionExParams, *mut *mut c_void) -> NvEncStatus,
    >,
    nv_enc_register_resource: Option<
        unsafe extern "system" fn(*mut c_void, *mut NvEncRegisterResource) -> NvEncStatus,
    >,
    nv_enc_unregister_resource:
        Option<unsafe extern "system" fn(*mut c_void, *mut c_void) -> NvEncStatus>,
    _between_unreg_and_preset_ex: [*mut c_void; 7],
    nv_enc_get_encode_preset_config_ex: Option<
        unsafe extern "system" fn(
            *mut c_void,
            GUID,
            GUID,
            u32,
            *mut NvEncPresetConfig,
        ) -> NvEncStatus,
    >,
    _tail: [*mut c_void; 278],
}

fn read_adapter_name(dev: &ID3D11Device) -> String {
    let name = dev
        .cast::<IDXGIDevice>()
        .ok()
        .and_then(|d| unsafe { d.GetAdapter().ok() })
        .and_then(|a| unsafe { a.GetDesc().ok() })
        .map(|desc| {
            let len = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            String::from_utf16_lossy(&desc.Description[..len])
        })
        .unwrap_or_else(|| "NVIDIA GPU".to_string());
    name.replace("(TM)", "")
        .replace("(R)", "")
        .replace("  ", " ")
        .trim()
        .to_string()
}

enum NvencInput {
    /// 同卡零拷贝：采集卡即 NVIDIA 硬编卡，NV12 ring 全部注册给 NVENC。
    SameGpu {
        vp: D3D11BgraToNv12Processor,
        registered_ring: Vec<*mut c_void>,
    },
    /// 跨卡卸载：采集卡（如 R7 200 亮机卡/核显）转好紧凑 NV12，经内存上传到独立 NVIDIA 编码卡（如 Tesla V100）。
    CrossGpu {
        cap_device: ID3D11Device,
        cap_context: ID3D11DeviceContext,
        cap_vp: D3D11BgraToNv12Processor,
        enc_nv12: ID3D11Texture2D,
        enc_upload: ID3D11Texture2D,
        registered_nv12: *mut c_void,
        nv12_buf: Vec<u8>,
    },
}

/// NVENC hardware encoder (H.265 / H.264) dynamically loaded from `nvEncodeAPI64.dll`.
/// 支持同卡零拷贝与跨卡卸载（采集在显示卡，编码在计算卡/独显）。
pub struct NvencHardwareEncoder {
    enc_device: ID3D11Device,
    enc_context: ID3D11DeviceContext,
    adapter_name: String,
    dll: HMODULE,
    fns: Box<NvEncodeApiFunctionList>,
    session: *mut c_void,
    bitstream_buf: *mut c_void,
    input: NvencInput,
    enc_w: u32,
    enc_h: u32,
    codec: VideoCodec,
    cfg: EncoderConfig,
    src_w: u32,
    src_h: u32,
    frame_idx: u32,
    force_idr: bool,
}

unsafe impl Send for NvencHardwareEncoder {}

impl NvencHardwareEncoder {
    /// 同卡零拷贝初始化（显示卡本身是支持 NVENC 的 NVIDIA 显卡）。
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
        let (dll, fns, session, bitstream_buf) =
            Self::open_and_init_session(&device, enc_w, enc_h, &cfg, codec)?;

        let mut registered_ring = Vec::with_capacity(vp.nv12_textures().len());
        for tex in vp.nv12_textures() {
            match Self::register_d3d11_nv12(&fns, session, tex, enc_w, enc_h) {
                Ok(h) => registered_ring.push(h),
                Err(err) => {
                    Self::cleanup_partial(&fns, dll, session, bitstream_buf, &registered_ring);
                    return Err(err);
                }
            }
        }

        let adapter_name = read_adapter_name(&device);
        info!(
            ?codec,
            adapter = %adapter_name,
            enc_w,
            enc_h,
            fps = cfg.fps,
            bitrate_kbps = cfg.bitrate_kbps,
            "NVENC 同卡零拷贝硬编器初始化成功"
        );

        Ok(Self {
            enc_device: device,
            enc_context: context,
            adapter_name,
            dll,
            fns,
            session,
            bitstream_buf,
            input: NvencInput::SameGpu {
                vp,
                registered_ring,
            },
            enc_w,
            enc_h,
            codec,
            cfg,
            src_w,
            src_h,
            frame_idx: 0,
            force_idr: true,
        })
    }

    /// 跨卡卸载初始化：采集/缩放/转 NV12 跑在显示卡（`cap_device`），NVENC 编码跑在独立 NVIDIA 卡（`enc_device`，如 Tesla V100）。
    /// 不依赖 `enc_device` 的 `ID3D11VideoDevice`，纯靠 NV12 staging 上传 + NVENC 硬编。
    pub fn try_new_cross_gpu(
        cap_device: ID3D11Device,
        cap_context: ID3D11DeviceContext,
        enc_device: ID3D11Device,
        enc_context: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        cfg: EncoderConfig,
        codec: VideoCodec,
    ) -> anyhow::Result<Self> {
        let cap_vp = D3D11BgraToNv12Processor::new(
            cap_device.clone(),
            cap_context.clone(),
            src_w,
            src_h,
            cfg.width,
            cfg.height,
        )?;
        let (enc_w, enc_h) = cap_vp.output_size();

        let default_desc = D3D11_TEXTURE2D_DESC {
            Width: enc_w,
            Height: enc_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: 0,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut enc_nv12_opt: Option<ID3D11Texture2D> = None;
        unsafe {
            enc_device
                .CreateTexture2D(&default_desc, None, Some(&mut enc_nv12_opt))
                .map_err(|e| anyhow::anyhow!("CreateTexture2D(NV12 default) on encode GPU failed: {e}"))?;
        }
        let enc_nv12 = enc_nv12_opt.expect("NV12 default texture");

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..default_desc
        };
        let mut enc_upload_opt: Option<ID3D11Texture2D> = None;
        unsafe {
            enc_device
                .CreateTexture2D(&staging_desc, None, Some(&mut enc_upload_opt))
                .map_err(|e| anyhow::anyhow!("CreateTexture2D(NV12 staging) on encode GPU failed: {e}"))?;
            // 初始化时实测一次 Map(WRITE)，确保驱动支持 NV12 staging 上传。
            let stg = enc_upload_opt.as_ref().unwrap();
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            enc_context
                .Map(stg, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))
                .map_err(|e| anyhow::anyhow!("Map(NV12 staging write) on encode GPU failed: {e}"))?;
            enc_context.Unmap(stg, 0);
        }
        let enc_upload = enc_upload_opt.expect("NV12 upload staging texture");

        let (dll, fns, session, bitstream_buf) =
            Self::open_and_init_session(&enc_device, enc_w, enc_h, &cfg, codec)?;

        let registered_nv12 = match Self::register_d3d11_nv12(&fns, session, &enc_nv12, enc_w, enc_h) {
            Ok(h) => h,
            Err(err) => {
                Self::cleanup_partial(&fns, dll, session, bitstream_buf, &[]);
                return Err(err);
            }
        };

        let cap_name = read_adapter_name(&cap_device);
        let adapter_name = read_adapter_name(&enc_device);
        info!(
            ?codec,
            capture_adapter = %cap_name,
            encode_adapter = %adapter_name,
            enc_w,
            enc_h,
            fps = cfg.fps,
            bitrate_kbps = cfg.bitrate_kbps,
            "NVENC 跨卡硬编器初始化成功（显示卡采集 + NVIDIA 卡 NVENC 编码）"
        );

        Ok(Self {
            enc_device,
            enc_context,
            adapter_name,
            dll,
            fns,
            session,
            bitstream_buf,
            input: NvencInput::CrossGpu {
                cap_device,
                cap_context,
                cap_vp,
                enc_nv12,
                enc_upload,
                registered_nv12,
                nv12_buf: Vec::new(),
            },
            enc_w,
            enc_h,
            codec,
            cfg,
            src_w,
            src_h,
            frame_idx: 0,
            force_idr: true,
        })
    }

    fn open_and_init_session(
        enc_device: &ID3D11Device,
        enc_w: u32,
        enc_h: u32,
        cfg: &EncoderConfig,
        codec: VideoCodec,
    ) -> anyhow::Result<(HMODULE, Box<NvEncodeApiFunctionList>, *mut c_void, *mut c_void)> {
        let dll = unsafe { LoadLibraryW(w!("nvEncodeAPI64.dll")) }
            .map_err(|e| anyhow::anyhow!("nvEncodeAPI64.dll not available: {e}"))?;

        let proc = unsafe { GetProcAddress(dll, s!("NvEncodeAPICreateInstance")) }.ok_or_else(
            || {
                unsafe {
                    let _ = FreeLibrary(dll);
                }
                anyhow::anyhow!("NvEncodeAPICreateInstance export missing")
            },
        )?;

        type CreateInstanceFn =
            unsafe extern "system" fn(*mut NvEncodeApiFunctionList) -> NvEncStatus;
        let create_instance: CreateInstanceFn = unsafe { std::mem::transmute(proc) };

        let mut fns: Box<NvEncodeApiFunctionList> = unsafe { Box::new(std::mem::zeroed()) };
        fns.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        let status = unsafe { create_instance(&mut *fns) };
        if status != NV_ENC_SUCCESS {
            unsafe {
                let _ = FreeLibrary(dll);
            }
            anyhow::bail!("NvEncodeAPICreateInstance failed with status {status}");
        }

        let open_ex = fns.nv_enc_open_encode_session_ex.ok_or_else(|| {
            unsafe {
                let _ = FreeLibrary(dll);
            }
            anyhow::anyhow!("nvEncOpenEncodeSessionEx missing")
        })?;
        let mut open_params: NvEncOpenEncodeSessionExParams = unsafe { std::mem::zeroed() };
        open_params.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
        open_params.device_type = NV_ENC_DEVICE_TYPE_DIRECTX;
        open_params.device = enc_device.as_raw();
        open_params.api_version = NVENCAPI_VERSION;

        let mut session: *mut c_void = null_mut();
        let st = unsafe { open_ex(&mut open_params, &mut session) };
        if st != NV_ENC_SUCCESS || session.is_null() {
            unsafe {
                let _ = FreeLibrary(dll);
            }
            anyhow::bail!("NvEncOpenEncodeSessionEx failed with status {st}");
        }

        let encode_guid = match codec {
            VideoCodec::H265 => NV_ENC_CODEC_HEVC_GUID,
            VideoCodec::H264 => NV_ENC_CODEC_H264_GUID,
        };
        let profile_guid = match codec {
            VideoCodec::H265 => NV_ENC_HEVC_PROFILE_MAIN_GUID,
            VideoCodec::H264 => NV_ENC_H264_PROFILE_HIGH_GUID,
        };

        let mut preset_cfg: Box<NvEncPresetConfig> = unsafe { Box::new(std::mem::zeroed()) };
        preset_cfg.version = NV_ENC_PRESET_CONFIG_VER;
        preset_cfg.preset_cfg.version = NV_ENC_CONFIG_VER;
        if let Some(get_preset_ex) = fns.nv_enc_get_encode_preset_config_ex {
            let st = unsafe {
                get_preset_ex(
                    session,
                    encode_guid,
                    NV_ENC_PRESET_P1_GUID,
                    NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY,
                    &mut *preset_cfg,
                )
            };
            if st != NV_ENC_SUCCESS {
                warn!("nvEncGetEncodePresetConfigEx returned {st}, using baseline preset config");
            }
        }

        let mut enc_cfg = preset_cfg.preset_cfg;
        enc_cfg.version = NV_ENC_CONFIG_VER;
        enc_cfg.profile_guid = profile_guid;
        enc_cfg.gop_length = (cfg.fps.max(1) as u32) * 10;
        enc_cfg.frame_interval_p = 1; // IPPP... zero B-frames
        enc_cfg.rc_params.version = NV_ENC_RC_PARAMS_VER;
        enc_cfg.rc_params.rate_control_mode = NV_ENC_PARAMS_RC_CBR;
        enc_cfg.rc_params.average_bit_rate = cfg.bitrate_kbps * 1000;
        enc_cfg.rc_params.max_bit_rate = cfg.bitrate_kbps * 1400;
        let vbv_bits = (cfg.bitrate_kbps as u64 * 1000 / cfg.fps.max(1) as u64) * 4;
        enc_cfg.rc_params.vbv_buffer_size = vbv_bits.min(u32::MAX as u64) as u32;
        enc_cfg.rc_params.vbv_initial_delay = enc_cfg.rc_params.vbv_buffer_size;
        enc_cfg.rc_params.min_qp = [12, 12, 12];
        enc_cfg.rc_params.max_qp = [32, 32, 32];
        // enableMinQP (bit 0) | enableMaxQP (bit 1) | zeroReorderDelay (bit 9)
        enc_cfg.rc_params.flags |= 0x0000_0203;
        enc_cfg.rc_params.low_delay_key_frame_scale = 2;

        // 每个 IDR 帧自动内联 SPS/PPS，并显式写入 BT.709 Studio (16-235) VUI 色彩描述，
        // 让所有解码端（Windows MF D3D11VA / Android MediaCodec / WebRTC）严格按 BT.709 还原色彩，
        // 避免缺失 VUI 时被解码器退回 BT.601 导致粉/黄色偏或灰度发白。
        match codec {
            VideoCodec::H264 => {
                let w = u32::from_le_bytes(enc_cfg.encode_codec_config[0..4].try_into().unwrap())
                    | 0x0000_1000;
                enc_cfg.encode_codec_config[0..4].copy_from_slice(&w.to_le_bytes());
                // idrPeriod @ offset 8
                enc_cfg.encode_codec_config[8..12]
                    .copy_from_slice(&enc_cfg.gop_length.to_le_bytes());
                // h264VUIParameters @ offset 72 (已对照 nvEncodeAPI.h 12.0 校验偏移)
                let vui = 72usize;
                enc_cfg.encode_codec_config[vui + 8..vui + 12].copy_from_slice(&1u32.to_le_bytes()); // videoSignalTypePresentFlag
                enc_cfg.encode_codec_config[vui + 12..vui + 16].copy_from_slice(&5u32.to_le_bytes()); // videoFormat = Unspecified
                enc_cfg.encode_codec_config[vui + 16..vui + 20].copy_from_slice(&0u32.to_le_bytes()); // videoFullRangeFlag = 0 (Studio 16-235)
                enc_cfg.encode_codec_config[vui + 20..vui + 24].copy_from_slice(&1u32.to_le_bytes()); // colourDescriptionPresentFlag
                enc_cfg.encode_codec_config[vui + 24..vui + 28].copy_from_slice(&1u32.to_le_bytes()); // colourPrimaries = BT.709
                enc_cfg.encode_codec_config[vui + 28..vui + 32].copy_from_slice(&1u32.to_le_bytes()); // transferCharacteristics = BT.709
                enc_cfg.encode_codec_config[vui + 32..vui + 36].copy_from_slice(&1u32.to_le_bytes()); // colourMatrix = BT.709
                enc_cfg.encode_codec_config[vui + 36..vui + 40].copy_from_slice(&1u32.to_le_bytes()); // chromaSampleLocationFlag (Top=0, Bot=0 = Left)
                // chromaFormatIDC @ offset 192 = 1 (4:2:0)
                enc_cfg.encode_codec_config[192..196].copy_from_slice(&1u32.to_le_bytes());
            }
            VideoCodec::H265 => {
                let w = u32::from_le_bytes(enc_cfg.encode_codec_config[16..20].try_into().unwrap())
                    | 0x0000_0080;
                enc_cfg.encode_codec_config[16..20].copy_from_slice(&w.to_le_bytes());
                // hevcVUIParameters @ offset 64
                let vui = 64usize;
                enc_cfg.encode_codec_config[vui + 8..vui + 12].copy_from_slice(&1u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 12..vui + 16].copy_from_slice(&5u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 16..vui + 20].copy_from_slice(&0u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 20..vui + 24].copy_from_slice(&1u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 24..vui + 28].copy_from_slice(&1u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 28..vui + 32].copy_from_slice(&1u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 32..vui + 36].copy_from_slice(&1u32.to_le_bytes());
                enc_cfg.encode_codec_config[vui + 36..vui + 40].copy_from_slice(&1u32.to_le_bytes());
            }
        }

        let mut init_params: Box<NvEncInitializeParams> = unsafe { Box::new(std::mem::zeroed()) };
        init_params.version = NV_ENC_INITIALIZE_PARAMS_VER;
        init_params.encode_guid = encode_guid;
        init_params.preset_guid = NV_ENC_PRESET_P1_GUID;
        init_params.encode_width = enc_w;
        init_params.encode_height = enc_h;
        init_params.dar_width = enc_w;
        init_params.dar_height = enc_h;
        init_params.frame_rate_num = cfg.fps.max(1) as u32;
        init_params.frame_rate_den = 1;
        init_params.enable_ptd_flags = 1; // enablePTD = 1
        init_params.encode_config = &mut enc_cfg;
        init_params.max_encode_width = enc_w;
        init_params.max_encode_height = enc_h;
        init_params.tuning_info = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;

        let init_fn = fns.nv_enc_initialize_encoder.ok_or_else(|| {
            Self::cleanup_partial(&fns, dll, session, null_mut(), &[]);
            anyhow::anyhow!("nvEncInitializeEncoder missing")
        })?;
        let st = unsafe { init_fn(session, &mut *init_params) };
        if st != NV_ENC_SUCCESS {
            Self::cleanup_partial(&fns, dll, session, null_mut(), &[]);
            anyhow::bail!("NvEncInitializeEncoder failed with status {st}");
        }

        let create_bs = fns.nv_enc_create_bitstream_buffer.ok_or_else(|| {
            Self::cleanup_partial(&fns, dll, session, null_mut(), &[]);
            anyhow::anyhow!("nvEncCreateBitstreamBuffer missing")
        })?;
        let mut bs_params: NvEncCreateBitstreamBuffer = unsafe { std::mem::zeroed() };
        bs_params.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
        let st = unsafe { create_bs(session, &mut bs_params) };
        if st != NV_ENC_SUCCESS || bs_params.bitstream_buffer.is_null() {
            Self::cleanup_partial(&fns, dll, session, null_mut(), &[]);
            anyhow::bail!("NvEncCreateBitstreamBuffer failed with status {st}");
        }

        Ok((dll, fns, session, bs_params.bitstream_buffer))
    }

    fn register_d3d11_nv12(
        fns: &NvEncodeApiFunctionList,
        session: *mut c_void,
        nv12_tex: &ID3D11Texture2D,
        enc_w: u32,
        enc_h: u32,
    ) -> anyhow::Result<*mut c_void> {
        let reg_fn = fns
            .nv_enc_register_resource
            .ok_or_else(|| anyhow::anyhow!("nvEncRegisterResource missing"))?;
        let mut reg_params: NvEncRegisterResource = unsafe { std::mem::zeroed() };
        reg_params.version = NV_ENC_REGISTER_RESOURCE_VER;
        reg_params.resource_type = NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX;
        reg_params.width = enc_w;
        reg_params.height = enc_h;
        reg_params.pitch = 0; // DirectX 资源必须填 0
        reg_params.resource_to_register = nv12_tex.as_raw();
        reg_params.buffer_format = NV_ENC_BUFFER_FORMAT_NV12;
        reg_params.buffer_usage = NV_ENC_INPUT_IMAGE;
        let st = unsafe { reg_fn(session, &mut reg_params) };
        if st != NV_ENC_SUCCESS || reg_params.registered_resource.is_null() {
            anyhow::bail!("NvEncRegisterResource failed with status {st}");
        }
        Ok(reg_params.registered_resource)
    }

    fn cleanup_partial(
        fns: &NvEncodeApiFunctionList,
        dll: HMODULE,
        session: *mut c_void,
        bitstream_buf: *mut c_void,
        registered: &[*mut c_void],
    ) {
        unsafe {
            if let Some(unreg) = fns.nv_enc_unregister_resource {
                for &r in registered {
                    if !r.is_null() {
                        let _ = unreg(session, r);
                    }
                }
            }
            if let Some(destroy_bs) = fns.nv_enc_destroy_bitstream_buffer {
                if !bitstream_buf.is_null() {
                    let _ = destroy_bs(session, bitstream_buf);
                }
            }
            if let Some(destroy) = fns.nv_enc_destroy_encoder {
                if !session.is_null() {
                    let _ = destroy(session);
                }
            }
            let _ = FreeLibrary(dll);
        }
    }
}

impl VideoEncoder for NvencHardwareEncoder {
    fn backend(&self) -> EncoderBackend {
        match self.codec {
            VideoCodec::H265 => EncoderBackend::NvencH265,
            VideoCodec::H264 => EncoderBackend::NvencH264,
        }
    }

    fn adapter_name(&self) -> Option<String> {
        Some(self.adapter_name.clone())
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
            || cfg.fps != self.cfg.fps
            || cfg.bitrate_kbps != self.cfg.bitrate_kbps;
        if needs_rebuild {
            let rebuilt = match &self.input {
                NvencInput::SameGpu { .. } => Self::try_new(
                    self.enc_device.clone(),
                    self.enc_context.clone(),
                    src_w,
                    src_h,
                    cfg,
                    self.codec,
                )?,
                NvencInput::CrossGpu {
                    cap_device,
                    cap_context,
                    ..
                } => Self::try_new_cross_gpu(
                    cap_device.clone(),
                    cap_context.clone(),
                    self.enc_device.clone(),
                    self.enc_context.clone(),
                    src_w,
                    src_h,
                    cfg,
                    self.codec,
                )?,
            };
            *self = rebuilt;
            return Ok(());
        }
        self.force_idr = true;
        Ok(())
    }

    fn force_next_keyframe(&mut self) {
        self.force_idr = true;
    }

    fn encode_gpu_frame(&mut self, frame: &CapturedGpuFrame) -> anyhow::Result<Option<EncodedPacket>> {
        let registered_handle = match &mut self.input {
            NvencInput::SameGpu {
                vp,
                registered_ring,
            } => {
                vp.convert_bgra_to_nv12(&frame.texture)?;
                registered_ring[vp.current_ring_index()]
            }
            NvencInput::CrossGpu {
                cap_vp,
                enc_nv12,
                enc_upload,
                registered_nv12,
                nv12_buf,
                ..
            } => {
                let (w, h) = cap_vp.readback_scaled_nv12_packed(&frame.texture, nv12_buf)?;
                let w = w as usize;
                let rows = (h as usize) + (h as usize) / 2;
                unsafe {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    self.enc_context
                        .Map(&*enc_upload, 0, D3D11_MAP_WRITE, 0, Some(&mut mapped))?;
                    let pitch = mapped.RowPitch as usize;
                    let dst_ptr = mapped.pData as *mut u8;
                    if pitch == w {
                        std::ptr::copy_nonoverlapping(nv12_buf.as_ptr(), dst_ptr, w * rows);
                    } else {
                        for y in 0..rows {
                            std::ptr::copy_nonoverlapping(
                                nv12_buf.as_ptr().add(y * w),
                                dst_ptr.add(y * pitch),
                                w,
                            );
                        }
                    }
                    self.enc_context.Unmap(&*enc_upload, 0);
                    self.enc_context.CopyResource(&*enc_nv12, &*enc_upload);
                }
                *registered_nv12
            }
        };

        let map_fn = self.fns.nv_enc_map_input_resource.unwrap();
        let unmap_fn = self.fns.nv_enc_unmap_input_resource.unwrap();
        let enc_fn = self.fns.nv_enc_encode_picture.unwrap();
        let lock_fn = self.fns.nv_enc_lock_bitstream.unwrap();
        let unlock_fn = self.fns.nv_enc_unlock_bitstream.unwrap();

        let mut map_params: NvEncMapInputResource = unsafe { std::mem::zeroed() };
        map_params.version = NV_ENC_MAP_INPUT_RESOURCE_VER;
        map_params.registered_resource = registered_handle;
        let st = unsafe { map_fn(self.session, &mut map_params) };
        if st != NV_ENC_SUCCESS {
            anyhow::bail!("NvEncMapInputResource failed: {st}");
        }

        let mut pic_params: Box<NvEncPicParams> = unsafe { Box::new(std::mem::zeroed()) };
        pic_params.version = NV_ENC_PIC_PARAMS_VER;
        pic_params.input_width = self.enc_w;
        pic_params.input_height = self.enc_h;
        pic_params.input_pitch = 0;
        pic_params.input_buffer = map_params.mapped_resource;
        pic_params.output_bitstream = self.bitstream_buf;
        pic_params.buffer_fmt = NV_ENC_BUFFER_FORMAT_NV12;
        pic_params.picture_struct = NV_ENC_PIC_STRUCT_FRAME;
        pic_params.frame_idx = self.frame_idx;
        pic_params.input_timestamp = frame.timestamp_us;
        if self.force_idr {
            pic_params.encode_pic_flags = NV_ENC_PIC_FLAG_FORCEIDR;
            self.force_idr = false;
        }
        self.frame_idx = self.frame_idx.wrapping_add(1);

        let st_enc = unsafe { enc_fn(self.session, &mut *pic_params) };
        unsafe {
            let _ = unmap_fn(self.session, map_params.mapped_resource);
        }
        if st_enc != NV_ENC_SUCCESS {
            anyhow::bail!("NvEncEncodePicture failed: {st_enc}");
        }

        let mut lock_params: NvEncLockBitstream = unsafe { std::mem::zeroed() };
        lock_params.version = NV_ENC_LOCK_BITSTREAM_VER;
        lock_params.output_bitstream = self.bitstream_buf;
        let st_lock = unsafe { lock_fn(self.session, &mut lock_params) };
        if st_lock != NV_ENC_SUCCESS {
            anyhow::bail!("NvEncLockBitstream failed: {st_lock}");
        }

        let len = lock_params.bitstream_size_in_bytes as usize;
        let data = if !lock_params.bitstream_buffer_ptr.is_null() && len > 0 {
            unsafe {
                std::slice::from_raw_parts(lock_params.bitstream_buffer_ptr as *const u8, len)
                    .to_vec()
            }
        } else {
            Vec::new()
        };
        let is_keyframe = lock_params.picture_type == NV_ENC_PIC_TYPE_IDR;

        unsafe {
            let _ = unlock_fn(self.session, self.bitstream_buf);
        }

        if data.is_empty() {
            return Ok(None);
        }

        Ok(Some(EncodedPacket {
            codec: self.codec,
            backend: self.backend(),
            is_keyframe,
            pts_us: frame.timestamp_us,
            data,
        }))
    }
}

impl Drop for NvencHardwareEncoder {
    fn drop(&mut self) {
        let handles: Vec<*mut c_void> = match &self.input {
            NvencInput::SameGpu {
                registered_ring, ..
            } => registered_ring.clone(),
            NvencInput::CrossGpu {
                registered_nv12, ..
            } => vec![*registered_nv12],
        };
        Self::cleanup_partial(&self.fns, self.dll, self.session, self.bitstream_buf, &handles);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn nvenc_12_0_abi_layout() {
        assert_eq!(size_of::<NvEncOpenEncodeSessionExParams>(), 1552);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, device_type), 4);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, device), 8);
        assert_eq!(offset_of!(NvEncOpenEncodeSessionExParams, api_version), 24);

        assert_eq!(size_of::<NvEncCreateBitstreamBuffer>(), 776);
        assert_eq!(offset_of!(NvEncCreateBitstreamBuffer, bitstream_buffer), 16);

        assert_eq!(size_of::<NvEncLockBitstream>(), 1544);
        assert_eq!(offset_of!(NvEncLockBitstream, output_bitstream), 8);
        assert_eq!(offset_of!(NvEncLockBitstream, bitstream_size_in_bytes), 36);
        assert_eq!(offset_of!(NvEncLockBitstream, bitstream_buffer_ptr), 56);
        assert_eq!(offset_of!(NvEncLockBitstream, picture_type), 64);

        assert_eq!(size_of::<NvEncRegisterResource>(), 1536);
        assert_eq!(offset_of!(NvEncRegisterResource, resource_to_register), 24);
        assert_eq!(offset_of!(NvEncRegisterResource, registered_resource), 32);
        assert_eq!(offset_of!(NvEncRegisterResource, buffer_format), 40);
        assert_eq!(offset_of!(NvEncRegisterResource, buffer_usage), 44);

        assert_eq!(size_of::<NvEncMapInputResource>(), 1544);
        assert_eq!(offset_of!(NvEncMapInputResource, registered_resource), 16);
        assert_eq!(offset_of!(NvEncMapInputResource, mapped_resource), 24);
        assert_eq!(offset_of!(NvEncMapInputResource, mapped_buffer_fmt), 32);

        assert_eq!(size_of::<NvEncPicParams>(), 3360);
        assert_eq!(offset_of!(NvEncPicParams, input_timestamp), 24);
        assert_eq!(offset_of!(NvEncPicParams, input_buffer), 40);
        assert_eq!(offset_of!(NvEncPicParams, output_bitstream), 48);
        assert_eq!(offset_of!(NvEncPicParams, buffer_fmt), 64);
        assert_eq!(offset_of!(NvEncPicParams, picture_struct), 68);
        assert_eq!(offset_of!(NvEncPicParams, picture_type), 72);

        assert_eq!(size_of::<NvEncRcParams>(), 128);
        assert_eq!(offset_of!(NvEncRcParams, average_bit_rate), 20);
        assert_eq!(offset_of!(NvEncRcParams, flags), 36);
        assert_eq!(offset_of!(NvEncRcParams, min_qp), 40);
        assert_eq!(offset_of!(NvEncRcParams, max_qp), 52);
        assert_eq!(offset_of!(NvEncRcParams, low_delay_key_frame_scale), 92);
        assert_eq!(offset_of!(NvEncRcParams, multi_pass), 100);

        assert_eq!(size_of::<NvEncConfig>(), 3584);
        assert_eq!(offset_of!(NvEncConfig, rc_params), 40);
        assert_eq!(offset_of!(NvEncConfig, encode_codec_config), 168);

        assert_eq!(size_of::<NvEncPresetConfig>(), 5128);
        assert_eq!(offset_of!(NvEncPresetConfig, preset_cfg), 8);

        assert_eq!(size_of::<NvEncInitializeParams>(), 1808);
        assert_eq!(offset_of!(NvEncInitializeParams, enable_ptd_flags), 64);
        assert_eq!(offset_of!(NvEncInitializeParams, encode_config), 88);
        assert_eq!(offset_of!(NvEncInitializeParams, max_encode_width), 96);
        assert_eq!(offset_of!(NvEncInitializeParams, tuning_info), 136);
        assert_eq!(offset_of!(NvEncInitializeParams, buffer_format), 140);

        assert_eq!(size_of::<NvEncodeApiFunctionList>(), 2552);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_initialize_encoder), 96);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_create_bitstream_buffer), 120);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_encode_picture), 136);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_lock_bitstream), 144);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_unlock_bitstream), 152);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_map_input_resource), 208);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_unmap_input_resource), 216);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_destroy_encoder), 224);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_open_encode_session_ex), 240);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_register_resource), 248);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_unregister_resource), 256);
        assert_eq!(offset_of!(NvEncodeApiFunctionList, nv_enc_get_encode_preset_config_ex), 320);
    }
}
