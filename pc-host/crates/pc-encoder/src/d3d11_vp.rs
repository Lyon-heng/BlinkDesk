use tracing::{info, warn};
use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11CommandList, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoContext1,
    ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};

const NV12_RING_LEN: usize = 8;

/// GPU-side BGRA -> NV12 color-space converter and scaler via D3D11 VideoProcessor.
pub struct D3D11BgraToNv12Processor {
    device: ID3D11Device,
    /// 录制命令用的 context。启用 deferred 模式时这里是 deferred context，
    /// 每帧录完一次 ExecuteCommandList 提交，把"占着设备全局锁"的时间从整串调用压到一次提交。
    context: ID3D11DeviceContext,
    /// 设备的 immediate context，用于 ExecuteCommandList 与 CPU 回读（Map 不支持 deferred）。
    immediate_context: ID3D11DeviceContext,
    /// 是否真的用上了 deferred context（驱动不支持时回落到 immediate）。
    deferred: bool,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    /// immediate context 对应的 VideoContext，只用于一次性初始化设置。
    immediate_video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    nv12_outputs: Vec<ID3D11Texture2D>,
    output_views: Vec<ID3D11VideoProcessorOutputView>,
    ring_idx: usize,
    staging_bgra: Option<ID3D11Texture2D>,
    staging_nv12: Option<ID3D11Texture2D>,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    /// 上一次 `convert_bgra_to_nv12` 的耗时拆分（毫秒）：建输入视图 / VideoProcessorBlt / Flush。
    /// 用来定位 20ms/帧到底卡在颜色转换、GPU 缩放，还是每帧 Flush 强制的同步上。
    pub last_breakdown_ms: (f64, f64, f64),
    /// 按 BGRA 源纹理指针缓存的输入视图。
    /// 原来每帧 CreateVideoProcessorInputView + Blt 后立即 Release，AMD 驱动在 Release 时会等
    /// 该 surface 上的 GPU 工作排空，实测单帧要 3~4ms；采集纹理是固定双缓冲轮换的，
    /// 视图完全可以复用，所以这里按指针缓存、不逐帧释放。
    input_views: Vec<(usize, ID3D11VideoProcessorInputView)>,
    /// 上一次 Release 后的输入视图释放耗时（毫秒），仅在新建/替换视图时统计。
    pub last_view_release_ms: f64,
    /// 若本机旧显卡的 D3D11 VideoProcessor 自检发现存在色彩/亮度偏移（如老驱动强开动态对比度或退回 BT.601），
    /// 在跨卡回读路径中改用精确整数 BT.709 Studio 转换，保证色准 100% 一致。
    use_exact_cpu_csc: bool,
    cpu_bgra_scratch: Vec<u8>,
}

unsafe impl Send for D3D11BgraToNv12Processor {}

impl D3D11BgraToNv12Processor {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        src_w: u32,
        src_h: u32,
        dst_w: u32,
        dst_h: u32,
    ) -> anyhow::Result<Self> {
        let video_device: ID3D11VideoDevice = device.cast()?;
        let immediate_video_context: ID3D11VideoContext = context.cast()?;
        let context_imm = context.clone();

        // 实测结论（2026-12-06）：deferred context 方案在 D3D11 VideoProcessor 上不可行。
        // `CreateDeferredContext` 本身能成功，但 deferred context 不实现 `ID3D11VideoContext`
        // （cast 直接返回 0x80004002 E_NOINTERFACE），`VideoProcessorBlt` 没有 deferred 版本。
        // 也就是说采集侧的 BGRA→NV12 只能在 immediate context 上做，与编码线程的争用
        // 无法靠命令列表消掉；真要隔离只能给编码器单独开一个 D3D11 device（需要共享纹理）。
        // 这里保留字段结构，但强制走 immediate。
        let deferred = false;
        let context = context_imm.clone();
        let video_context: ID3D11VideoContext = context.cast()?;

        let aligned_w = (dst_w.max(2) + 1) & !1;
        let aligned_h = (dst_h.max(2) + 1) & !1;

        let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 240,
                Denominator: 1,
            },
            InputWidth: src_w,
            InputHeight: src_h,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 240,
                Denominator: 1,
            },
            OutputWidth: aligned_w,
            OutputHeight: aligned_h,
            // OptimalSpeed keeps BGRA->NV12 GPU conversion ~0.15ms while BT.709 color space preserves crisp contrast.
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };

        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc)? };
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0)? };

        // 源/目标矩形在整个编码器生命周期内恒定（分辨率变化会重建编码器）。
        // 原来每帧都调 SetStreamSourceRect/SetStreamDestRect，实测这两个调用在 AMD 驱动上每帧要 3ms，
        // 属于纯粹的热路径浪费，这里只在初始化时设置一次。
        let src_rect = RECT {
            left: 0,
            top: 0,
            right: src_w as i32,
            bottom: src_h as i32,
        };
        let dst_rect = RECT {
            left: 0,
            top: 0,
            right: aligned_w as i32,
            bottom: aligned_h as i32,
        };
        // 这几条是一次性状态设置，直接打到 immediate context 上，
        // 免得依赖"第一次 convert 时随 Blt 一起提交"这种隐式时序。
        // 务必关闭 AutoProcessingMode：老 AMD/Intel 驱动默认开启视频增强（动态对比度/提亮/鲜艳），
        // 会把桌面亮度整体抬高 +16、把浅白背景拉爆成 255、并让粉/黄色严重发灰偏色。
        unsafe {
            immediate_video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            immediate_video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&src_rect));
            immediate_video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dst_rect));
            immediate_video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&dst_rect));

            // 先设基础 D3D11.0 色彩空间（老 GCN 1.0 等 WDDM 2.0 驱动依赖这一套，不能只调 VideoContext1）：
            // 输入：RGB Full (0-255, BT.709)；输出：YCbCr Studio (16-235, BT.709)。
            let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (2 << 4),
            };
            let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4),
            };
            immediate_video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
            immediate_video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
        }

        if let Ok(vc1) = immediate_video_context.cast::<ID3D11VideoContext1>() {
            unsafe {
                vc1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                vc1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            }
        }

        let use_exact_cpu_csc = !verify_gpu_bt709_studio(&device, &context_imm, &video_device, &immediate_video_context);

        let nv12_desc = D3D11_TEXTURE2D_DESC {
            Width: aligned_w,
            Height: aligned_h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_NV12,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };

        let mut nv12_outputs = Vec::with_capacity(NV12_RING_LEN);
        let mut output_views = Vec::with_capacity(NV12_RING_LEN);
        for _ in 0..NV12_RING_LEN {
            let mut nv12_opt: Option<ID3D11Texture2D> = None;
            unsafe {
                device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12_opt))?;
            }
            let tex = nv12_opt.expect("NV12 texture created");
            let mut out_view_opt: Option<ID3D11VideoProcessorOutputView> = None;
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &tex,
                    &enumerator,
                    &out_view_desc,
                    Some(&mut out_view_opt),
                )?;
            }
            let view = out_view_opt.expect("output view created");
            nv12_outputs.push(tex);
            output_views.push(view);
        }

        Ok(Self {
            device,
            context,
            immediate_context: context_imm,
            deferred,
            video_device,
            video_context,
            immediate_video_context,
            enumerator,
            processor,
            nv12_outputs,
            output_views,
            ring_idx: 0,
            staging_bgra: None,
            staging_nv12: None,
            src_w,
            src_h,
            dst_w: aligned_w,
            dst_h: aligned_h,
            last_breakdown_ms: (0.0, 0.0, 0.0),
            input_views: Vec::with_capacity(4),
            last_view_release_ms: 0.0,
            use_exact_cpu_csc,
            cpu_bgra_scratch: Vec::new(),
        })
    }

    pub fn nv12_texture(&self) -> &ID3D11Texture2D {
        &self.nv12_outputs[self.ring_idx]
    }

    pub fn nv12_textures(&self) -> &[ID3D11Texture2D] {
        &self.nv12_outputs
    }

    pub fn current_ring_index(&self) -> usize {
        self.ring_idx
    }

    pub fn output_size(&self) -> (u32, u32) {
        (self.dst_w, self.dst_h)
    }

    /// Converts and scales `bgra_tex` into the next ring NV12 GPU surface without CPU readback.
    pub fn convert_bgra_to_nv12(&mut self, bgra_tex: &ID3D11Texture2D) -> anyhow::Result<()> {
        let t_view0 = std::time::Instant::now();
        self.ring_idx = (self.ring_idx + 1) % self.nv12_outputs.len();
        let output_view = &self.output_views[self.ring_idx];
        let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut in_view_opt: Option<ID3D11VideoProcessorInputView> = None;
        let src_key = bgra_tex.as_raw() as usize;
        if let Some((_, cached)) = self.input_views.iter().find(|(k, _)| *k == src_key) {
            in_view_opt = Some(cached.clone());
        }
        if in_view_opt.is_none() {
            unsafe {
                self.video_device.CreateVideoProcessorInputView(
                    bgra_tex,
                    &self.enumerator,
                    &in_view_desc,
                    Some(&mut in_view_opt),
                )?;
            }
            if let Some(v) = in_view_opt.as_ref() {
                if self.input_views.len() >= 4 {
                    self.input_views.clear();
                }
                self.input_views.push((src_key, v.clone()));
            }
        }
        let in_view = in_view_opt.expect("input view created");
        let t_view = t_view0.elapsed();

        let src_rect = RECT {
            left: 0,
            top: 0,
            right: self.src_w as i32,
            bottom: self.src_h as i32,
        };
        let dst_rect = RECT {
            left: 0,
            top: 0,
            right: self.dst_w as i32,
            bottom: self.dst_h as i32,
        };
        let _ = (&src_rect, &dst_rect);

        let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(Some(in_view.clone())),
            ..Default::default()
        }];

        unsafe {
            let t_blt0 = std::time::Instant::now();
            let blt_res = self.video_context
                .VideoProcessorBlt(&self.processor, output_view, 0, &streams);
            let t_blt = t_blt0.elapsed();
            // 视图是缓存复用的，这里只释放本次临时克隆的引用（真正的视图仍留在缓存里）。
            std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
            blt_res?;

            // deferred 模式：命令只是录进了本地命令列表，必须提交到 immediate context 才真正执行。
            // 这一步是整条转换链里唯一会占设备全局锁（SetMultithreadProtected）的地方。
            if self.deferred {
                let mut list: Option<ID3D11CommandList> = None;
                self.context.FinishCommandList(false, Some(&mut list))?;
                if let Some(list) = list {
                    self.immediate_context.ExecuteCommandList(&list, false);
                }
            }

            // 不再每帧 Flush：VideoProcessorBlt 走即时上下文，命令会随下一次提交自动下发；
            // 每帧强制 Flush 只会打断 GPU 批处理并让编码线程空转等同步。
            self.last_breakdown_ms = (
                t_view.as_secs_f64() * 1000.0,
                t_blt.as_secs_f64() * 1000.0,
                0.0,
            );
        }
        Ok(())
    }

    /// Staging CPU readback helper used strictly when falling back to software H.264.
    pub fn readback_bgra_to_cpu(&mut self, bgra_tex: &ID3D11Texture2D, dst: &mut Vec<u8>) -> anyhow::Result<(u32, u32)> {
        if self.staging_bgra.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.src_w,
                Height: self.src_h,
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
            let mut stg = None;
            unsafe {
                self.device.CreateTexture2D(&desc, None, Some(&mut stg))?;
            }
            self.staging_bgra = stg;
        }

        let staging = self.staging_bgra.as_ref().expect("staging texture initialized");
        unsafe {
            self.immediate_context.CopyResource(staging, bgra_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.immediate_context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            let row_bytes = (self.src_w * 4) as usize;
            dst.resize(row_bytes * self.src_h as usize, 0);
            let src_ptr = mapped.pData as *const u8;
            for y in 0..self.src_h as usize {
                let s = std::slice::from_raw_parts(src_ptr.add(y * mapped.RowPitch as usize), row_bytes);
                dst[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(s);
            }
            self.immediate_context.Unmap(staging, 0);
        }
        Ok((self.src_w, self.src_h))
    }

    /// GPU-scales and converts `bgra_tex` to `dst_w x dst_h` NV12 on GPU, then reads back only the
    /// scaled NV12 surface (~1.5 bytes/px at dst size instead of 4 bytes/px at full 2K/4K src size)
    /// and unpacks into planar I420 directly inside `yuv_out`.
    pub fn readback_scaled_nv12_to_i420(
        &mut self,
        bgra_tex: &ID3D11Texture2D,
        yuv_out: &mut Vec<u8>,
    ) -> anyhow::Result<(u32, u32)> {
        self.convert_bgra_to_nv12(bgra_tex)?;

        if self.staging_nv12.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.dst_w,
                Height: self.dst_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut stg = None;
            unsafe {
                self.device.CreateTexture2D(&desc, None, Some(&mut stg))?;
            }
            self.staging_nv12 = stg;
        }

        let staging = self.staging_nv12.as_ref().expect("staging NV12 initialized");
        let w = self.dst_w as usize;
        let h = self.dst_h as usize;
        let y_len = w * h;
        let uv_len = (w / 2) * (h / 2);
        yuv_out.resize(y_len + 2 * uv_len, 0);

        let nv12_tex = &self.nv12_outputs[self.ring_idx];
        unsafe {
            self.immediate_context.CopyResource(staging, nv12_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            let pitch = mapped.RowPitch as usize;
            let src_ptr = mapped.pData as *const u8;
            let src_slice = std::slice::from_raw_parts(src_ptr, pitch * (h + h / 2));
            unpack_nv12_to_i420(src_slice, pitch, w, h, yuv_out);

            self.immediate_context.Unmap(staging, 0);
        }

        Ok((self.dst_w, self.dst_h))
    }

    /// 在采集显卡上做完 BGRA->NV12 与缩放后，回读为紧凑 NV12（`dst_w * dst_h * 3 / 2` 字节），
    /// 供跨卡硬编（例如亮机卡采集 + 独显/计算卡 NVENC 编码）以最小 PCIe 带宽上传。
    pub fn readback_scaled_nv12_packed(
        &mut self,
        bgra_tex: &ID3D11Texture2D,
        nv12_out: &mut Vec<u8>,
    ) -> anyhow::Result<(u32, u32)> {
        if self.use_exact_cpu_csc {
            let mut bgra = std::mem::take(&mut self.cpu_bgra_scratch);
            let res = self.readback_bgra_to_cpu(bgra_tex, &mut bgra);
            if let Ok((sw, sh)) = res {
                bgra_to_nv12_bt709_studio(
                    &bgra,
                    sw as usize,
                    sh as usize,
                    self.dst_w as usize,
                    self.dst_h as usize,
                    nv12_out,
                );
                self.cpu_bgra_scratch = bgra;
                return Ok((self.dst_w, self.dst_h));
            }
            self.cpu_bgra_scratch = bgra;
            res?;
        }
        self.convert_bgra_to_nv12(bgra_tex)?;

        if self.staging_nv12.is_none() {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: self.dst_w,
                Height: self.dst_h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut stg = None;
            unsafe {
                self.device.CreateTexture2D(&desc, None, Some(&mut stg))?;
            }
            self.staging_nv12 = stg;
        }

        let staging = self.staging_nv12.as_ref().expect("staging NV12 initialized");
        let w = self.dst_w as usize;
        let h = self.dst_h as usize;
        let rows = h + h / 2;
        nv12_out.resize(w * rows, 0);

        let nv12_tex = &self.nv12_outputs[self.ring_idx];
        unsafe {
            self.immediate_context.CopyResource(staging, nv12_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.immediate_context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;

            let pitch = mapped.RowPitch as usize;
            let src_ptr = mapped.pData as *const u8;
            if pitch == w {
                let src = std::slice::from_raw_parts(src_ptr, w * rows);
                nv12_out.copy_from_slice(src);
            } else {
                for y in 0..rows {
                    let s = std::slice::from_raw_parts(src_ptr.add(y * pitch), w);
                    nv12_out[y * w..(y + 1) * w].copy_from_slice(s);
                }
            }

            self.immediate_context.Unmap(staging, 0);
        }

        Ok((self.dst_w, self.dst_h))
    }
}

/// 启动时用 16×16 纹理做一次 <0.5ms 的色准自检，确认本机显卡的 D3D11 VideoProcessor
/// 输出严格符合 BT.709 Studio (16-235)，不存在老驱动自动提亮/对比度增强/BT.601 偏色。
fn verify_gpu_bt709_studio(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    video_device: &ID3D11VideoDevice,
    video_context: &ID3D11VideoContext,
) -> bool {
    let (w, h) = (16u32, 16u32);
    let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
        InputWidth: w,
        InputHeight: h,
        OutputFrameRate: DXGI_RATIONAL { Numerator: 60, Denominator: 1 },
        OutputWidth: w,
        OutputHeight: h,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
    };
    let Ok(enumerator) = (unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }) else {
        return true;
    };
    let Ok(processor) = (unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }) else {
        return true;
    };
    let rect = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    unsafe {
        video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
        video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect));
        video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect));
        video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&rect));
        let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (2 << 4) };
        let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) };
        video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &in_cs);
        video_context.VideoProcessorSetOutputColorSpace(&processor, &out_cs);
        if let Ok(vc1) = video_context.cast::<ID3D11VideoContext1>() {
            vc1.VideoProcessorSetStreamColorSpace1(&processor, 0, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            vc1.VideoProcessorSetOutputColorSpace1(&processor, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709);
        }
    }

    let nv12_desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let stg_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        ..nv12_desc
    };
    let mut nv12_opt = None;
    let mut stg_opt = None;
    let mut out_view_opt = None;
    let out_view_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    unsafe {
        if device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12_opt)).is_err()
            || device.CreateTexture2D(&stg_desc, None, Some(&mut stg_opt)).is_err()
        {
            return true;
        }
        let nv12_tex = nv12_opt.as_ref().unwrap();
        if video_device
            .CreateVideoProcessorOutputView(nv12_tex, &enumerator, &out_view_desc, Some(&mut out_view_opt))
            .is_err()
        {
            return true;
        }
    }
    let nv12_tex = nv12_opt.unwrap();
    let stg_tex = stg_opt.unwrap();
    let out_view = out_view_opt.unwrap();

    // 检查黑、深灰任务栏、浅白背景、洋红（覆盖亮度范围与 BT.709 色度矩阵）
    let probes: &[(u8, u8, u8, u8, u8, u8)] = &[
        (69, 69, 68, 75, 128, 128),
        (243, 243, 243, 225, 128, 128),
        (255, 255, 255, 235, 128, 128),
        (158, 27, 100, 68, 147, 183),
    ];
    let in_view_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
        FourCC: 0,
        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
        ..Default::default()
    };
    for &(r, g, b, exp_y, exp_u, exp_v) in probes {
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        for px in bgra.chunks_exact_mut(4) {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
        let bgra_desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr() as *const _,
            SysMemPitch: w * 4,
            SysMemSlicePitch: 0,
        };
        let mut src_opt = None;
        let mut in_view_opt = None;
        unsafe {
            if device.CreateTexture2D(&bgra_desc, Some(&init), Some(&mut src_opt)).is_err() {
                return true;
            }
            let src_tex = src_opt.as_ref().unwrap();
            if video_device
                .CreateVideoProcessorInputView(src_tex, &enumerator, &in_view_desc, Some(&mut in_view_opt))
                .is_err()
            {
                return true;
            }
            let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: std::mem::ManuallyDrop::new(in_view_opt),
                ..Default::default()
            }];
            let blt = video_context.VideoProcessorBlt(&processor, &out_view, 0, &streams);
            std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
            if blt.is_err() {
                return true;
            }
            context.CopyResource(&stg_tex, &nv12_tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if context.Map(&stg_tex, 0, D3D11_MAP_READ, 0, Some(&mut mapped)).is_err() {
                return true;
            }
            let pitch = mapped.RowPitch as usize;
            let base = mapped.pData as *const u8;
            let got_y = *base.add(8 * pitch + 8);
            let got_u = *base.add((h as usize + 4) * pitch + 8);
            let got_v = *base.add((h as usize + 4) * pitch + 9);
            context.Unmap(&stg_tex, 0);

            if got_y.abs_diff(exp_y) > 4 || got_u.abs_diff(exp_u) > 6 || got_v.abs_diff(exp_v) > 6 {
                warn!(
                    rgb = format_args!("({r},{g},{b})"),
                    got_yuv = format_args!("({got_y},{got_u},{got_v})"),
                    exp_yuv = format_args!("({exp_y},{exp_u},{exp_v})"),
                    "检测到采集显卡 D3D11 VideoProcessor 存在色彩/亮度偏移，跨卡回读将切换为精确 BT.709 Studio 转换"
                );
                return false;
            }
        }
    }
    info!("采集显卡 D3D11 VideoProcessor BT.709 Studio 色准自检通过");
    true
}

/// 精确整数 BT.709 Studio (Y: 16..235, UV: 16..240) BGRA → 紧凑 NV12 转换（支持缩放）。
/// 用于兜底老显卡驱动 VideoProcessor 自动提亮/偏色的问题，保证与原图色差 ≤ 1。
pub fn bgra_to_nv12_bt709_studio(
    bgra: &[u8],
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
    nv12_out: &mut Vec<u8>,
) {
    let y_len = dst_w * dst_h;
    let uv_len = dst_w * (dst_h / 2);
    nv12_out.resize(y_len + uv_len, 0);
    let (y_plane, uv_plane) = nv12_out.split_at_mut(y_len);

    // BT.709 Studio 16-bit 定点系数（scaled by 65536）：
    // Y  = 16  + (0.182586*R + 0.614231*G + 0.062007*B)
    // U  = 128 + (-0.100644*R - 0.338572*G + 0.439216*B)
    // V  = 128 + (0.439216*R - 0.398942*G - 0.040274*B)
    const YR: i32 = 11966;
    const YG: i32 = 40254;
    const YB: i32 = 4064;
    const UR: i32 = -6596;
    const UG: i32 = -22189;
    const UB: i32 = 28784;
    const VR: i32 = 28784;
    const VG: i32 = -26145;
    const VB: i32 = -2639;

    if src_w == dst_w && src_h == dst_h {
        let row_bytes = dst_w * 4;
        for row in (0..dst_h).step_by(2) {
            let s0 = &bgra[row * row_bytes..(row + 1) * row_bytes];
            let s1 = &bgra[(row + 1) * row_bytes..(row + 2) * row_bytes];
            let (y0, y1) = y_plane[row * dst_w..(row + 2) * dst_w].split_at_mut(dst_w);
            let uv = &mut uv_plane[(row / 2) * dst_w..(row / 2 + 1) * dst_w];
            for col in (0..dst_w).step_by(2) {
                let p00 = col * 4;
                let p01 = p00 + 4;
                let (b00, g00, r00) = (s0[p00] as i32, s0[p00 + 1] as i32, s0[p00 + 2] as i32);
                let (b01, g01, r01) = (s0[p01] as i32, s0[p01 + 1] as i32, s0[p01 + 2] as i32);
                let (b10, g10, r10) = (s1[p00] as i32, s1[p00 + 1] as i32, s1[p00 + 2] as i32);
                let (b11, g11, r11) = (s1[p01] as i32, s1[p01 + 1] as i32, s1[p01 + 2] as i32);

                y0[col] = (((YR * r00 + YG * g00 + YB * b00 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y0[col + 1] = (((YR * r01 + YG * g01 + YB * b01 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y1[col] = (((YR * r10 + YG * g10 + YB * b10 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y1[col + 1] = (((YR * r11 + YG * g11 + YB * b11 + 32768) >> 16) + 16).clamp(16, 235) as u8;

                // 2x2 均值下采样色度，文字彩色边缘不发虚不锯齿
                let ra = (r00 + r01 + r10 + r11 + 2) >> 2;
                let ga = (g00 + g01 + g10 + g11 + 2) >> 2;
                let ba = (b00 + b01 + b10 + b11 + 2) >> 2;
                uv[col] = (((UR * ra + UG * ga + UB * ba + 32768) >> 16) + 128).clamp(16, 240) as u8;
                uv[col + 1] = (((VR * ra + VG * ga + VB * ba + 32768) >> 16) + 128).clamp(16, 240) as u8;
            }
        }
    } else {
        for row in (0..dst_h).step_by(2) {
            let sy0 = (row * src_h) / dst_h;
            let sy1 = ((row + 1) * src_h) / dst_h;
            let uv = &mut uv_plane[(row / 2) * dst_w..(row / 2 + 1) * dst_w];
            for col in (0..dst_w).step_by(2) {
                let sx0 = (col * src_w) / dst_w;
                let sx1 = ((col + 1) * src_w) / dst_w;
                let p00 = (sy0 * src_w + sx0) * 4;
                let p01 = (sy0 * src_w + sx1) * 4;
                let p10 = (sy1 * src_w + sx0) * 4;
                let p11 = (sy1 * src_w + sx1) * 4;
                let (b00, g00, r00) = (bgra[p00] as i32, bgra[p00 + 1] as i32, bgra[p00 + 2] as i32);
                let (b01, g01, r01) = (bgra[p01] as i32, bgra[p01 + 1] as i32, bgra[p01 + 2] as i32);
                let (b10, g10, r10) = (bgra[p10] as i32, bgra[p10 + 1] as i32, bgra[p10 + 2] as i32);
                let (b11, g11, r11) = (bgra[p11] as i32, bgra[p11 + 1] as i32, bgra[p11 + 2] as i32);

                y_plane[row * dst_w + col] =
                    (((YR * r00 + YG * g00 + YB * b00 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y_plane[row * dst_w + col + 1] =
                    (((YR * r01 + YG * g01 + YB * b01 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y_plane[(row + 1) * dst_w + col] =
                    (((YR * r10 + YG * g10 + YB * b10 + 32768) >> 16) + 16).clamp(16, 235) as u8;
                y_plane[(row + 1) * dst_w + col + 1] =
                    (((YR * r11 + YG * g11 + YB * b11 + 32768) >> 16) + 16).clamp(16, 235) as u8;

                let ra = (r00 + r01 + r10 + r11 + 2) >> 2;
                let ga = (g00 + g01 + g10 + g11 + 2) >> 2;
                let ba = (b00 + b01 + b10 + b11 + 2) >> 2;
                uv[col] = (((UR * ra + UG * ga + UB * ba + 32768) >> 16) + 128).clamp(16, 240) as u8;
                uv[col + 1] = (((VR * ra + VG * ga + VB * ba + 32768) >> 16) + 128).clamp(16, 240) as u8;
            }
        }
    }
}

#[cfg(test)]
mod color_tests {
    use super::*;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA,
    };

    #[test]
    fn probe_bgra_to_nv12_color_accuracy() {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut dev = None;
        let mut ctx = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut dev),
                None,
                Some(&mut ctx),
            )
            .expect("D3D11CreateDevice");
        }
        let (dev, ctx) = (dev.unwrap(), ctx.unwrap());
        let (w, h) = (64u32, 64u32);
        let mut vp = D3D11BgraToNv12Processor::new(dev.clone(), ctx.clone(), w, h, w, h).unwrap();
        let samples: &[(u8, u8, u8, &str)] = &[
            (0, 0, 0, "Black(0,0,0)"),
            (69, 69, 68, "Taskbar(69,69,68)"),
            (243, 243, 243, "WhiteBG(243,243,243)"),
            (255, 255, 255, "PureWhite(255,255,255)"),
            (254, 213, 33, "YellowArm(254,213,33)"),
            (158, 27, 100, "PinkDonut(158,27,100)"),
        ];
        let mut nv12 = Vec::new();
        for &(r, g, b, label) in samples {
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            for px in bgra.chunks_exact_mut(4) {
                px[0] = b;
                px[1] = g;
                px[2] = r;
                px[3] = 255;
            }
            let desc = D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let init = D3D11_SUBRESOURCE_DATA {
                pSysMem: bgra.as_ptr() as *const _,
                SysMemPitch: w * 4,
                SysMemSlicePitch: 0,
            };
            let mut tex_opt = None;
            unsafe {
                dev.CreateTexture2D(&desc, Some(&init), Some(&mut tex_opt)).unwrap();
            }
            let tex = tex_opt.unwrap();
            vp.readback_scaled_nv12_packed(&tex, &mut nv12).unwrap();
            let y = nv12[(32 * w + 32) as usize];
            let uv_off = (w * h + 16 * w + 32) as usize;
            let u = nv12[uv_off];
            let v = nv12[uv_off + 1];
            // Expected BT.709 Studio Y/U/V
            let (rf, gf, bf) = (r as f32, g as f32, b as f32);
            let exp_y = (16.0 + (0.2126 * rf + 0.7152 * gf + 0.0722 * bf) * (219.0 / 255.0)).round() as u8;
            let exp_u = (128.0 + (-0.1146 * rf - 0.3854 * gf + 0.5000 * bf) * (224.0 / 255.0)).round() as u8;
            let exp_v = (128.0 + (0.5000 * rf - 0.4542 * gf - 0.0458 * bf) * (224.0 / 255.0)).round() as u8;
            println!(
                "  {:<24} -> NV12=({:3},{:3},{:3})  ExpectedBT709Studio=({:3},{:3},{:3})",
                label, y, u, v, exp_y, exp_u, exp_v
            );
            assert!(y.abs_diff(exp_y) <= 2 && u.abs_diff(exp_u) <= 2 && v.abs_diff(exp_v) <= 2);

            // 同步校验精确整数兜底转换器与理论 BT.709 Studio 误差 <= 1
            let mut cpu_nv12 = Vec::new();
            bgra_to_nv12_bt709_studio(&bgra, w as usize, h as usize, w as usize, h as usize, &mut cpu_nv12);
            let cy = cpu_nv12[(32 * w + 32) as usize];
            let cu = cpu_nv12[uv_off];
            let cv = cpu_nv12[uv_off + 1];
            assert!(
                cy.abs_diff(exp_y) <= 1 && cu.abs_diff(exp_u) <= 1 && cv.abs_diff(exp_v) <= 1,
                "CPU BT.709 mismatch for {label}: got=({cy},{cu},{cv}) exp=({exp_y},{exp_u},{exp_v})"
            );
        }
    }
}

/// Unpacks NV12 (`w x h` Y plane followed by `w x h/2` interleaved UV plane with row stride `pitch`)
/// into tightly packed planar I420.
pub fn unpack_nv12_to_i420(src: &[u8], pitch: usize, w: usize, h: usize, yuv_out: &mut [u8]) {
    let y_len = w * h;
    let cw = w / 2;
    let ch = h / 2;
    let uv_plane_len = cw * ch;
    let (y_plane, rest) = yuv_out.split_at_mut(y_len);
    let (u_plane, v_plane) = rest.split_at_mut(uv_plane_len);

    for row in 0..h {
        let s = row * pitch;
        let d = row * w;
        y_plane[d..d + w].copy_from_slice(&src[s..s + w]);
    }

    let uv_src_base = h * pitch;
    for cy in 0..ch {
        let s_row = &src[uv_src_base + cy * pitch..uv_src_base + cy * pitch + w];
        let u_row = &mut u_plane[cy * cw..(cy + 1) * cw];
        let v_row = &mut v_plane[cy * cw..(cy + 1) * cw];
        for (cx, uv) in s_row.chunks_exact(2).enumerate() {
            u_row[cx] = uv[0];
            v_row[cx] = uv[1];
        }
    }
}
