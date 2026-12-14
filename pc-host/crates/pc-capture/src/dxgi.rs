use crate::cursor::GpuCursorOverlay;
use pc_core::protocol::{DisplayTopologyData, MonitorDescriptorDto, RectI32};
use std::time::{Duration, Instant};
use thiserror::Error;
use windows::core::Interface;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11RenderTargetView, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIFactory1, IDXGIOutput1, IDXGIOutput5,
    IDXGIOutputDuplication, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

#[derive(Debug, Clone)]
pub struct DisplayDescriptor {
    pub index: u8,
    pub device_name: String,
    pub is_primary: bool,
    pub is_virtual: bool,
    pub phys_x: i32,
    pub phys_y: i32,
    pub phys_width: u32,
    pub phys_height: u32,
    pub scale_factor: f32,
}

#[derive(Debug, Clone)]
pub struct VirtualDesktopMetrics {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub displays: Vec<DisplayDescriptor>,
}

impl VirtualDesktopMetrics {
    pub fn to_topology_dto(&self, active_monitor: u8, stream_w: u32, stream_h: u32) -> DisplayTopologyData {
        DisplayTopologyData {
            active_monitor,
            virtual_rect: RectI32 {
                x: self.x,
                y: self.y,
                w: self.width,
                h: self.height,
            },
            monitors: self
                .displays
                .iter()
                .map(|d| MonitorDescriptorDto {
                    index: d.index,
                    name: d.device_name.clone(),
                    is_primary: d.is_primary,
                    is_virtual: d.is_virtual,
                    phys_rect: RectI32 {
                        x: d.phys_x,
                        y: d.phys_y,
                        w: d.phys_width,
                        h: d.phys_height,
                    },
                    scale_factor: d.scale_factor,
                    stream_w,
                    stream_h,
                })
                .collect(),
            vdd_installed: crate::vdd::is_vdd_driver_ready(),
            max_virtual_displays: crate::vdd::MAX_VIRTUAL_DISPLAYS as u8,
        }
    }
}

pub struct CapturedGpuFrame {
    pub monitor_index: u8,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub texture: ID3D11Texture2D,
    pub dirty_rects_count: u32,
}

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("dxgi desktop duplication access lost (lock screen, UAC, or mode change)")]
    AccessLost,
    #[error("desktop locked or GDI DC unavailable")]
    DesktopLocked,
    #[error("frame acquire timed out")]
    Timeout,
    #[error("monitor index {0} out of range")]
    InvalidMonitor(u8),
    #[error("windows error: {0}")]
    Win32(#[from] windows::core::Error),
}

pub trait DesktopCapturer: Send {
    fn device(&self) -> &ID3D11Device;
    fn device_context(&self) -> &ID3D11DeviceContext;
    fn enumerate_displays(&self) -> Result<VirtualDesktopMetrics, CaptureError>;
    fn select_display(&mut self, monitor_index: u8) -> Result<(), CaptureError>;
    fn acquire_frame(&mut self, timeout: Duration) -> Result<CapturedGpuFrame, CaptureError>;
}

pub struct DxgiDesktopCapturer {
    factory: IDXGIFactory1,
    adapter_index: u32,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    adapter: IDXGIAdapter1,
    duplication: Option<IDXGIOutputDuplication>,
    gpu_copy_textures: Vec<ID3D11Texture2D>,
    gpu_copy_rtvs: Vec<ID3D11RenderTargetView>,
    staging_bgra: Option<ID3D11Texture2D>,
    cursor_overlay: Option<GpuCursorOverlay>,
    copy_idx: usize,
    active_monitor: u8,
    current_x: i32,
    current_y: i32,
    current_w: u32,
    current_h: u32,
    has_presented_frame: bool,
    start_instant: Instant,
}

// SAFETY: ID3D11Device / ID3D11DeviceContext / IDXGIOutputDuplication are driven exclusively
// from the dedicated capture thread (DesktopCapturer: Send).
unsafe impl Send for DxgiDesktopCapturer {}

struct EnumeratedOutput {
    adapter_index: u32,
    adapter: IDXGIAdapter1,
    output: windows::Win32::Graphics::Dxgi::IDXGIOutput,
    desc: windows::Win32::Graphics::Dxgi::DXGI_OUTPUT_DESC,
}

fn create_d3d11_for_adapter(
    adapter: &IDXGIAdapter1,
) -> Result<(ID3D11Device, ID3D11DeviceContext), CaptureError> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;

    unsafe {
        // 优先带 VIDEO_SUPPORT 创建设备（Intel QSV / 部分驱动要求显式开启视频管线才能绑定硬编 MFT），
        // 若驱动不支持再回落到纯 BGRA_SUPPORT。
        let res = D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        );
        if res.is_err() {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&feature_levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
    }

    let dev = device.expect("D3D11CreateDevice returned None device");
    unsafe {
        if let Ok(mt) = dev.cast::<ID3D11Multithread>() {
            let _ = mt.SetMultithreadProtected(true);
        }
        // Raise D3D11 GPU command queue priority so capture/encode isn't starved by 3D games.
        if let Ok(dxgi_dev) = dev.cast::<IDXGIDevice>() {
            let _ = dxgi_dev.SetGPUThreadPriority(7);
        }
    }

    Ok((
        dev,
        context.expect("D3D11CreateDevice returned None context"),
    ))
}

fn enumerate_factory_outputs(factory: &IDXGIFactory1) -> Vec<EnumeratedOutput> {
    let mut results = Vec::new();
    let mut adapter_index: u32 = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_index) } {
        let mut output_index: u32 = 0;
        while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
            if let Ok(desc) = unsafe { output.GetDesc() } {
                if desc.AttachedToDesktop.as_bool() {
                    results.push(EnumeratedOutput {
                        adapter_index,
                        adapter: adapter.clone(),
                        output,
                        desc,
                    });
                }
            }
            output_index += 1;
        }
        adapter_index += 1;
    }
    results
}

impl DxgiDesktopCapturer {
    pub fn new(monitor_index: u8) -> Result<Self, CaptureError> {
        let factory: IDXGIFactory1 = unsafe { CreateDXGIFactory1()? };
        let outputs = enumerate_factory_outputs(&factory);
        let target = outputs
            .get(monitor_index as usize)
            .or_else(|| outputs.first());
        let (adapter_index, adapter) = match target {
            Some(entry) => (entry.adapter_index, entry.adapter.clone()),
            None => (0, unsafe { factory.EnumAdapters1(0)? }),
        };

        let (device, context) = create_d3d11_for_adapter(&adapter)?;

        let cursor_overlay = match GpuCursorOverlay::new(&device) {
            Ok(c) => Some(c),
            Err(err) => {
                tracing::warn!("GpuCursorOverlay init failed: {err}");
                None
            }
        };
        let mut capturer = Self {
            factory,
            adapter_index,
            device,
            context,
            adapter,
            duplication: None,
            gpu_copy_textures: Vec::new(),
            gpu_copy_rtvs: Vec::new(),
            staging_bgra: None,
            cursor_overlay,
            copy_idx: 0,
            active_monitor: monitor_index,
            current_x: 0,
            current_y: 0,
            current_w: 0,
            current_h: 0,
            has_presented_frame: false,
            start_instant: Instant::now(),
        };
        capturer.init_duplication(monitor_index)?;
        Ok(capturer)
    }

    fn init_duplication(&mut self, monitor_index: u8) -> Result<(), CaptureError> {
        self.duplication = None;
        self.gpu_copy_textures.clear();
        self.gpu_copy_rtvs.clear();
        self.staging_bgra = None;
        self.copy_idx = 0;
        self.has_presented_frame = false;

        if unsafe { !self.factory.IsCurrent().as_bool() } {
            self.factory = unsafe { CreateDXGIFactory1()? };
        }

        let outputs = enumerate_factory_outputs(&self.factory);
        let entry = outputs
            .get(monitor_index as usize)
            .ok_or(CaptureError::InvalidMonitor(monitor_index))?;

        if entry.adapter_index != self.adapter_index {
            let (device, context) = create_d3d11_for_adapter(&entry.adapter)?;
            self.cursor_overlay = match GpuCursorOverlay::new(&device) {
                Ok(c) => Some(c),
                Err(err) => {
                    tracing::warn!("GpuCursorOverlay re-init failed: {err}");
                    None
                }
            };
            self.device = device;
            self.context = context;
            self.adapter = entry.adapter.clone();
            self.adapter_index = entry.adapter_index;
        }

        let output1: IDXGIOutput1 = entry.output.cast()?;
        let desc = unsafe { output1.GetDesc()? };
        let rect: RECT = desc.DesktopCoordinates;
        let width = (rect.right - rect.left).max(1) as u32;
        let height = (rect.bottom - rect.top).max(1) as u32;

        let supported_formats = [DXGI_FORMAT_B8G8R8A8_UNORM];
        let dupl_res = if let Ok(output5) = entry.output.cast::<IDXGIOutput5>() {
            unsafe { output5.DuplicateOutput1(&self.device, 0, &supported_formats) }
                .or_else(|_| unsafe { output1.DuplicateOutput(&self.device) })
        } else {
            unsafe { output1.DuplicateOutput(&self.device) }
        };
        let dupl = dupl_res.map_err(|e| {
            if e.code() == DXGI_ERROR_ACCESS_LOST {
                CaptureError::AccessLost
            } else {
                CaptureError::Win32(e)
            }
        })?;

        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut copy_textures = Vec::with_capacity(2);
        let mut copy_rtvs = Vec::with_capacity(2);
        for _ in 0..2 {
            let mut copy_tex: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device.CreateTexture2D(&tex_desc, None, Some(&mut copy_tex))?;
            }
            let tex = copy_tex.expect("copy texture created");
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            unsafe {
                self.device.CreateRenderTargetView(&tex, None, Some(&mut rtv))?;
            }
            copy_textures.push(tex);
            copy_rtvs.push(rtv.expect("copy RTV created"));
        }

        self.duplication = Some(dupl);
        self.gpu_copy_textures = copy_textures;
        self.gpu_copy_rtvs = copy_rtvs;
        self.copy_idx = 0;
        self.active_monitor = monitor_index;
        self.current_x = rect.left;
        self.current_y = rect.top;
        self.current_w = width;
        self.current_h = height;
        Ok(())
    }
}

impl DesktopCapturer for DxgiDesktopCapturer {
    fn device(&self) -> &ID3D11Device {
        &self.device
    }

    fn device_context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    fn enumerate_displays(&self) -> Result<VirtualDesktopMetrics, CaptureError> {
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;

        let fresh_factory;
        let factory_ref = if unsafe { !self.factory.IsCurrent().as_bool() } {
            fresh_factory = unsafe { CreateDXGIFactory1()? };
            &fresh_factory
        } else {
            &self.factory
        };

        let outputs = enumerate_factory_outputs(factory_ref);
        let vdd_names = crate::vdd::active_virtual_display_names();
        let mut displays = Vec::with_capacity(outputs.len());

        for (idx, entry) in outputs.iter().enumerate() {
            let desc = &entry.desc;
            let r = desc.DesktopCoordinates;
            let name = String::from_utf16_lossy(
                &desc.DeviceName[..desc.DeviceName.iter().position(|&c| c == 0).unwrap_or(desc.DeviceName.len())],
            );
            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            unsafe {
                let _ = GetDpiForMonitor(desc.Monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            }
            let scale_factor = (dpi_x as f32) / 96.0;
            let is_primary = r.left == 0 && r.top == 0;
            let is_virtual = vdd_names.iter().any(|n| n.eq_ignore_ascii_case(&name));

            displays.push(DisplayDescriptor {
                index: idx as u8,
                device_name: name,
                is_primary,
                is_virtual,
                phys_x: r.left,
                phys_y: r.top,
                phys_width: (r.right - r.left).max(1) as u32,
                phys_height: (r.bottom - r.top).max(1) as u32,
                scale_factor,
            });
        }

        Ok(VirtualDesktopMetrics {
            x: vx,
            y: vy,
            width: vw,
            height: vh,
            displays,
        })
    }

    fn select_display(&mut self, monitor_index: u8) -> Result<(), CaptureError> {
        self.init_duplication(monitor_index)
    }

    fn acquire_frame(&mut self, timeout: Duration) -> Result<CapturedGpuFrame, CaptureError> {
        let dupl = match self.duplication.as_ref() {
            Some(d) => d,
            None => {
                self.init_duplication(self.active_monitor)?;
                self.duplication.as_ref().ok_or(CaptureError::AccessLost)?
            }
        };

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktop_res = None;
        let timeout_ms = timeout.as_millis().min(u32::MAX as u128) as u32;

        if let Err(err) = unsafe { dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut desktop_res) } {
            let code = err.code();
            if code == DXGI_ERROR_WAIT_TIMEOUT {
                return Err(CaptureError::Timeout);
            }
            if code == DXGI_ERROR_ACCESS_LOST {
                self.duplication = None;
                self.has_presented_frame = false;
                return Err(CaptureError::AccessLost);
            }
            return Err(CaptureError::Win32(err));
        }

        // 未启用服务端合入光标（compose_cursor=false）时，纯硬件鼠标移动会触发 AcquireNextFrame 返回
        // 但 AccumulatedFrames == 0 且 LastPresentTime == 0（画面像素未变更）。跳过这类纯指针唤醒，
        // 避免推流端在桌面/低刷新率下按 120~200Hz 鼠标移动频率重复编码相同画面。
        if self.has_presented_frame
            && !crate::compose_cursor_enabled()
            && frame_info.AccumulatedFrames == 0
            && frame_info.LastPresentTime == 0
        {
            unsafe {
                let _ = dupl.ReleaseFrame();
            }
            return Err(CaptureError::Timeout);
        }

        self.copy_idx = (self.copy_idx + 1) % self.gpu_copy_textures.len();
        let copy_tex = self.gpu_copy_textures[self.copy_idx].clone();
        let result = (|| -> Result<(), CaptureError> {
            let resource = desktop_res.ok_or(CaptureError::AccessLost)?;
            let src_tex: ID3D11Texture2D = resource.cast()?;
            unsafe {
                self.context.CopyResource(&copy_tex, &src_tex);
            }
            Ok(())
        })();

        // Always release DXGI desktop resource immediately so GPU pipeline stays decoupled.
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
        result?;
        self.has_presented_frame = true;

        // 诊断：叠加光标前的纯桌面帧（用于判断驱动是否已把硬件光标合成进桌面纹理）。
        if crate::frame_dump::is_enabled() {
            if let Some(buf) = self.readback_bgra(&copy_tex) {
                crate::frame_dump::dump_bgra(
                    &buf,
                    self.current_w,
                    self.current_h,
                    "pre",
                    crate::cursor::visible_cursor_pos(),
                );
            }
        }

        // 默认交给客户端本地绘制光标（见 lib.rs 的 COMPOSE_CURSOR 说明）：
        // 视频帧里不出现指针像素，就不会有"光标移走后残留轮廓"的编码残影。
        // 只有把 compose_cursor 设为 true 时才在这里做 GPU 合成。
        if crate::compose_cursor_enabled() {
            if let (Some(overlay), Some(rtv)) =
                (self.cursor_overlay.as_mut(), self.gpu_copy_rtvs.get(self.copy_idx))
            {
                overlay.draw_if_visible(
                    &self.device,
                    &self.context,
                    rtv,
                    self.current_x,
                    self.current_y,
                    self.current_w,
                    self.current_h,
                );
            }
        }

        Ok(CapturedGpuFrame {
            monitor_index: self.active_monitor,
            timestamp_us: self.start_instant.elapsed().as_micros() as u64,
            width: self.current_w,
            height: self.current_h,
            texture: copy_tex,
            dirty_rects_count: frame_info.TotalMetadataBufferSize,
        })
    }
}

impl DxgiDesktopCapturer {
    /// 诊断用：把一块 BGRA GPU 纹理 staging 读回 CPU（失败静默，不影响主链路）。
    fn readback_bgra(&mut self, tex: &ID3D11Texture2D) -> Option<Vec<u8>> {
        let w = self.current_w.max(1) as usize;
        let h = self.current_h.max(1) as usize;
        if self.staging_bgra.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.current_w,
                Height: self.current_h,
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
            let mut stg: Option<ID3D11Texture2D> = None;
            unsafe {
                self.device
                    .CreateTexture2D(&desc, None, Some(&mut stg))
                    .ok()?;
            }
            self.staging_bgra = stg;
        }
        let staging = self.staging_bgra.as_ref()?;
        let mut buf = vec![0u8; w * h * 4];
        unsafe {
            self.context.CopyResource(staging, tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .ok()?;
            let pitch = mapped.RowPitch as usize;
            let ptr = mapped.pData as *const u8;
            for y in 0..h {
                let s = std::slice::from_raw_parts(ptr.add(y * pitch), w * 4);
                buf[y * w * 4..(y + 1) * w * 4].copy_from_slice(s);
            }
            self.context.Unmap(staging, 0);
        }
        Some(buf)
    }
}
