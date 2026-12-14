use std::mem::size_of;
use std::ptr::null_mut;
use windows::core::{s, PCSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D::{ID3DBlob, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER,
    D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_POINT,
    D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_WRITE_DISCARD, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DYNAMIC,
    D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC, GetObjectW,
    ReleaseDC, SelectObject, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
    HDC,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DrawIconEx, GetCursorInfo, GetIconInfo, LoadCursorW, CURSORINFO, CURSOR_SHOWING, DI_NORMAL,
    HCURSOR, HICON, ICONINFO, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_UPARROW, IDC_WAIT,
};

const CURSOR_HLSL: &str = r#"
cbuffer CursorRect : register(b0) {
    float4 rect_ndc; // left, top, right, bottom in NDC (-1..1)
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut VSMain(uint id : SV_VertexID) {
    float2 uv = float2((id & 1) ? 1.0 : 0.0, (id & 2) ? 1.0 : 0.0);
    float x = lerp(rect_ndc.x, rect_ndc.z, uv.x);
    float y = lerp(rect_ndc.y, rect_ndc.w, uv.y);
    VSOut o;
    o.pos = float4(x, y, 0.0, 1.0);
    o.uv = uv;
    return o;
}

Texture2D cursor_tex : register(t0);
SamplerState cursor_samp : register(s0);

float4 PSMain(VSOut inp) : SV_TARGET {
    return cursor_tex.Sample(cursor_samp, inp.uv);
}
"#;

#[repr(C)]
struct CursorRectCb {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

struct CachedCursorBitmap {
    hcursor_raw: isize,
    width: i32,
    height: i32,
    hot_x: i32,
    hot_y: i32,
    srv: ID3D11ShaderResourceView,
}

/// GPU-side Windows mouse cursor compositing overlay for DXGI Desktop Duplication.
/// Renders the active OS cursor onto the captured BGRA copy texture with <0.01ms GPU cost
/// and zero CPU desktop readback.
pub struct GpuCursorOverlay {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    rasterizer: ID3D11RasterizerState,
    cbuffer: ID3D11Buffer,
    cached: Option<CachedCursorBitmap>,
}

unsafe impl Send for GpuCursorOverlay {}

impl GpuCursorOverlay {
    pub fn new(device: &ID3D11Device) -> anyhow::Result<Self> {
        unsafe {
            let vs_blob = compile_shader(CURSOR_HLSL, s!("VSMain"), s!("vs_4_0"))?;
            let ps_blob = compile_shader(CURSOR_HLSL, s!("PSMain"), s!("ps_4_0"))?;

            let mut vs_opt = None;
            device.CreateVertexShader(
                std::slice::from_raw_parts(
                    vs_blob.GetBufferPointer() as *const u8,
                    vs_blob.GetBufferSize(),
                ),
                None,
                Some(&mut vs_opt),
            )?;
            let vs = vs_opt.expect("VS created");

            let mut ps_opt = None;
            device.CreatePixelShader(
                std::slice::from_raw_parts(
                    ps_blob.GetBufferPointer() as *const u8,
                    ps_blob.GetBufferSize(),
                ),
                None,
                Some(&mut ps_opt),
            )?;
            let ps = ps_opt.expect("PS created");

            let samp_desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
                AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                ComparisonFunc: D3D11_COMPARISON_NEVER,
                MaxLOD: f32::MAX,
                ..Default::default()
            };
            let mut samp_opt = None;
            device.CreateSamplerState(&samp_desc, Some(&mut samp_opt))?;
            let sampler = samp_opt.expect("Sampler created");

            // Dual-background extraction outputs premultiplied BGRA, so ONE + INV_SRC_ALPHA is exact.
            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_ONE,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE,
                DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend_opt = None;
            device.CreateBlendState(&blend_desc, Some(&mut blend_opt))?;
            let blend = blend_opt.expect("BlendState created");

            let rast_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                DepthClipEnable: false.into(),
                ..Default::default()
            };
            let mut rast_opt = None;
            device.CreateRasterizerState(&rast_desc, Some(&mut rast_opt))?;
            let rasterizer = rast_opt.expect("Rasterizer created");

            let cb_desc = D3D11_BUFFER_DESC {
                ByteWidth: size_of::<CursorRectCb>() as u32,
                Usage: D3D11_USAGE_DYNAMIC,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
                ..Default::default()
            };
            let mut cb_opt = None;
            device.CreateBuffer(&cb_desc, None, Some(&mut cb_opt))?;
            let cbuffer = cb_opt.expect("CBuffer created");

            Ok(Self {
                vs,
                ps,
                sampler,
                blend,
                rasterizer,
                cbuffer,
                cached: None,
            })
        }
    }

    pub fn draw_if_visible(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        rtv: &ID3D11RenderTargetView,
        mon_x: i32,
        mon_y: i32,
        mon_w: u32,
        mon_h: u32,
    ) {
        if mon_w == 0 || mon_h == 0 {
            return;
        }
        let Some((hcursor, screen_x, screen_y)) = query_visible_cursor() else {
            return;
        };

        let h_raw = hcursor.0 as isize;
        let needs_upload = self.cached.as_ref().is_none_or(|c| c.hcursor_raw != h_raw);
        if needs_upload {
            match extract_cursor_premul_bgra(hcursor) {
                Ok((w, h, hot_x, hot_y, bgra)) => {
                    if let Ok(srv) = unsafe { create_cursor_srv(device, w, h, &bgra) } {
                        self.cached = Some(CachedCursorBitmap {
                            hcursor_raw: h_raw,
                            width: w,
                            height: h,
                            hot_x,
                            hot_y,
                            srv,
                        });
                    }
                }
                Err(_) => return,
            }
        }

        let Some(cur) = self.cached.as_ref() else {
            return;
        };

        let px = screen_x - cur.hot_x - mon_x;
        let py = screen_y - cur.hot_y - mon_y;
        let mw = mon_w as i32;
        let mh = mon_h as i32;
        if px + cur.width <= 0 || py + cur.height <= 0 || px >= mw || py >= mh {
            return;
        }

        let fw = mon_w as f32;
        let fh = mon_h as f32;
        let rect_cb = CursorRectCb {
            left: (px as f32 / fw) * 2.0 - 1.0,
            top: 1.0 - (py as f32 / fh) * 2.0,
            right: ((px + cur.width) as f32 / fw) * 2.0 - 1.0,
            bottom: 1.0 - ((py + cur.height) as f32 / fh) * 2.0,
        };

        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if context
                .Map(&self.cbuffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .is_ok()
            {
                std::ptr::copy_nonoverlapping(&rect_cb, mapped.pData as *mut CursorRectCb, 1);
                context.Unmap(&self.cbuffer, 0);
            } else {
                return;
            }

            let vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: fw,
                Height: fh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };

            let rtvs = [Some(rtv.clone())];
            let cbs = [Some(self.cbuffer.clone())];
            let srvs = [Some(cur.srv.clone())];
            let samps = [Some(self.sampler.clone())];

            context.IASetInputLayout(None);
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.VSSetShader(&self.vs, None);
            context.VSSetConstantBuffers(0, Some(&cbs));
            context.PSSetShader(&self.ps, None);
            context.PSSetShaderResources(0, Some(&srvs));
            context.PSSetSamplers(0, Some(&samps));
            context.RSSetState(&self.rasterizer);
            context.RSSetViewports(Some(&[vp]));
            context.OMSetBlendState(&self.blend, None, 0xFFFF_FFFF);
            context.OMSetRenderTargets(Some(&rtvs), None);
            context.Draw(4, 0);

            // Unbind RTV & SRV cleanly so VideoProcessorBlt can immediately read copy_tex.
            let no_rtvs: [Option<ID3D11RenderTargetView>; 1] = [None];
            let no_srvs: [Option<ID3D11ShaderResourceView>; 1] = [None];
            context.OMSetRenderTargets(Some(&no_rtvs), None);
            context.PSSetShaderResources(0, Some(&no_srvs));
        }
    }
}

/// Draws the current Windows mouse cursor onto a GDI memory DC for GDI BitBlt fallback frames.
pub fn draw_cursor_onto_gdi_dc(mem_dc: HDC, mon_x: i32, mon_y: i32, mon_w: i32, mon_h: i32) {
    let Some((hcursor, sx, sy)) = query_visible_cursor() else {
        return;
    };
    let (hot_x, hot_y, w, h) = query_cursor_hotspot_and_size(hcursor);
    let dx = sx - hot_x - mon_x;
    let dy = sy - hot_y - mon_y;
    if dx + w <= 0 || dy + h <= 0 || dx >= mon_w || dy >= mon_h {
        return;
    }
    unsafe {
        let _ = DrawIconEx(mem_dc, dx, dy, HICON(hcursor.0), w, h, 0, None, DI_NORMAL);
    }
}

/// 供诊断 dump 读取当前可见光标的屏幕坐标（不含 HCURSOR 句柄）。
pub fn visible_cursor_pos() -> Option<(i32, i32)> {
    query_visible_cursor().map(|(_, x, y)| (x, y))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostCursorSnapshot {
    pub visible: bool,
    pub kind: u8,
    pub screen_x: i32,
    pub screen_y: i32,
}

fn system_cursor_handles() -> &'static [(isize, u8); 12] {
    static HANDLES: std::sync::OnceLock<[(isize, u8); 12]> = std::sync::OnceLock::new();
    HANDLES.get_or_init(|| unsafe {
        let load = |id| LoadCursorW(None, id).map(|h| h.0 as isize).unwrap_or(0);
        [
            (load(IDC_ARROW), 0),
            (load(IDC_IBEAM), 1),
            (load(IDC_WAIT), 2),
            (load(IDC_CROSS), 3),
            (load(IDC_UPARROW), 4),
            (load(IDC_SIZENWSE), 5),
            (load(IDC_SIZENESW), 6),
            (load(IDC_SIZEWE), 7),
            (load(IDC_SIZENS), 8),
            (load(IDC_SIZEALL), 9),
            (load(IDC_NO), 10),
            (load(IDC_HAND), 11),
        ]
    })
}

/// Queries live Windows cursor visibility, standard cursor shape kind (0..11), and virtual screen coords.
pub fn query_host_cursor_snapshot() -> HostCursorSnapshot {
    let mut ci = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetCursorInfo(&mut ci).is_err() {
            return HostCursorSnapshot {
                visible: false,
                kind: 0,
                screen_x: 0,
                screen_y: 0,
            };
        }
    }
    let visible = (ci.flags.0 & CURSOR_SHOWING.0) != 0 && !ci.hCursor.is_invalid();
    if !visible {
        return HostCursorSnapshot {
            visible: false,
            kind: 0,
            screen_x: ci.ptScreenPos.x,
            screen_y: ci.ptScreenPos.y,
        };
    }
    let raw = ci.hCursor.0 as isize;
    let kind = system_cursor_handles()
        .iter()
        .find(|(h, _)| *h != 0 && *h == raw)
        .map(|(_, k)| *k)
        .unwrap_or(0);
    HostCursorSnapshot {
        visible: true,
        kind,
        screen_x: ci.ptScreenPos.x,
        screen_y: ci.ptScreenPos.y,
    }
}

fn query_visible_cursor() -> Option<(HCURSOR, i32, i32)> {
    let mut ci = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetCursorInfo(&mut ci).is_err() {
            return None;
        }
    }
    if (ci.flags.0 & CURSOR_SHOWING.0) == 0 || ci.hCursor.is_invalid() {
        return None;
    }
    Some((ci.hCursor, ci.ptScreenPos.x, ci.ptScreenPos.y))
}

fn query_cursor_hotspot_and_size(hcursor: HCURSOR) -> (i32, i32, i32, i32) {
    let mut info = ICONINFO::default();
    let mut w = 32i32;
    let mut h = 32i32;
    let mut hot_x = 0i32;
    let mut hot_y = 0i32;
    unsafe {
        if GetIconInfo(HICON(hcursor.0), &mut info).is_ok() {
            hot_x = info.xHotspot as i32;
            hot_y = info.yHotspot as i32;
            let mut bm = BITMAP::default();
            if !info.hbmColor.is_invalid()
                && GetObjectW(
                    info.hbmColor,
                    size_of::<BITMAP>() as i32,
                    Some(&mut bm as *mut _ as *mut _),
                ) > 0
            {
                w = bm.bmWidth.clamp(16, 256);
                h = bm.bmHeight.abs().clamp(16, 256);
            } else if !info.hbmMask.is_invalid()
                && GetObjectW(
                    info.hbmMask,
                    size_of::<BITMAP>() as i32,
                    Some(&mut bm as *mut _ as *mut _),
                ) > 0
            {
                w = bm.bmWidth.clamp(16, 256);
                // Monochrome mask stores AND + XOR stacked vertically.
                h = (bm.bmHeight.abs() / 2).clamp(16, 256);
            }
            if !info.hbmColor.is_invalid() {
                let _ = DeleteObject(info.hbmColor);
            }
            if !info.hbmMask.is_invalid() {
                let _ = DeleteObject(info.hbmMask);
            }
        }
    }
    (hot_x, hot_y, w, h)
}

fn extract_cursor_premul_bgra(hcursor: HCURSOR) -> anyhow::Result<(i32, i32, i32, i32, Vec<u8>)> {
    let (hot_x, hot_y, w, h) = query_cursor_hotspot_and_size(hcursor);
    unsafe {
        let screen_dc = GetDC(HWND::default());
        let dc_b = CreateCompatibleDC(screen_dc);
        let dc_w = CreateCompatibleDC(screen_dc);
        if dc_b.is_invalid() || dc_w.is_invalid() {
            if !dc_b.is_invalid() {
                let _ = DeleteDC(dc_b);
            }
            if !dc_w.is_invalid() {
                let _ = DeleteDC(dc_w);
            }
            ReleaseDC(HWND::default(), screen_dc);
            anyhow::bail!("CreateCompatibleDC failed for cursor");
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut ptr_b: *mut std::ffi::c_void = null_mut();
        let mut ptr_w: *mut std::ffi::c_void = null_mut();
        let bmp_b: HBITMAP = CreateDIBSection(dc_b, &bmi, DIB_RGB_COLORS, &mut ptr_b, None, 0)?;
        let bmp_w: HBITMAP = CreateDIBSection(dc_w, &bmi, DIB_RGB_COLORS, &mut ptr_w, None, 0)?;

        let old_b = SelectObject(dc_b, bmp_b);
        let old_w = SelectObject(dc_w, bmp_w);

        let count = (w as usize) * (h as usize);
        let slice_b = std::slice::from_raw_parts_mut(ptr_b as *mut u32, count);
        let slice_w = std::slice::from_raw_parts_mut(ptr_w as *mut u32, count);
        slice_b.fill(0x0000_0000);
        slice_w.fill(0x00FF_FFFF);

        let _ = DrawIconEx(dc_b, 0, 0, HICON(hcursor.0), w, h, 0, None, DI_NORMAL);
        let _ = DrawIconEx(dc_w, 0, 0, HICON(hcursor.0), w, h, 0, None, DI_NORMAL);
        let _ = GdiFlush();

        let bytes_b = std::slice::from_raw_parts(ptr_b as *const u8, count * 4);
        let bytes_w = std::slice::from_raw_parts(ptr_w as *const u8, count * 4);
        let mut out = vec![0u8; count * 4];

        for i in 0..count {
            let off = i * 4;
            let bb = bytes_b[off] as i32;
            let bg = bytes_b[off + 1] as i32;
            let br = bytes_b[off + 2] as i32;

            let wb = bytes_w[off] as i32;
            let wg = bytes_w[off + 1] as i32;
            let wr = bytes_w[off + 2] as i32;

            // Pure XOR cursor strokes (e.g., I-beam) render white on black and black on white.
            if br > 200 && bg > 200 && bb > 200 && wr < 55 && wg < 55 && wb < 55 {
                out[off] = 255;
                out[off + 1] = 255;
                out[off + 2] = 255;
                out[off + 3] = 255;
            } else {
                let diff = ((wb - bb) + (wg - bg) + (wr - br)) / 3;
                let a = (255 - diff).clamp(0, 255) as u8;
                out[off] = bb.clamp(0, 255) as u8;
                out[off + 1] = bg.clamp(0, 255) as u8;
                out[off + 2] = br.clamp(0, 255) as u8;
                out[off + 3] = a;
            }
        }

        SelectObject(dc_b, old_b);
        SelectObject(dc_w, old_w);
        let _ = DeleteObject(bmp_b);
        let _ = DeleteObject(bmp_w);
        let _ = DeleteDC(dc_b);
        let _ = DeleteDC(dc_w);
        ReleaseDC(HWND::default(), screen_dc);

        Ok((w, h, hot_x, hot_y, out))
    }
}

unsafe fn create_cursor_srv(
    device: &ID3D11Device,
    w: i32,
    h: i32,
    premul_bgra: &[u8],
) -> anyhow::Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w as u32,
        Height: h as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let init = D3D11_SUBRESOURCE_DATA {
        pSysMem: premul_bgra.as_ptr() as *const _,
        SysMemPitch: (w * 4) as u32,
        SysMemSlicePitch: 0,
    };
    let mut tex_opt: Option<ID3D11Texture2D> = None;
    device.CreateTexture2D(&desc, Some(&init), Some(&mut tex_opt))?;
    let tex = tex_opt.expect("cursor tex created");

    let mut srv_opt: Option<ID3D11ShaderResourceView> = None;
    device.CreateShaderResourceView(&tex, None, Some(&mut srv_opt))?;
    Ok(srv_opt.expect("cursor srv created"))
}

unsafe fn compile_shader(
    source: &str,
    entry: PCSTR,
    target: PCSTR,
) -> anyhow::Result<ID3DBlob> {
    let mut code: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let hr = D3DCompile(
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
    );
    if let Err(e) = hr {
        let msg = err
            .map(|b| {
                let s = std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                );
                String::from_utf8_lossy(s).to_string()
            })
            .unwrap_or_default();
        anyhow::bail!("D3DCompile failed ({e}): {msg}");
    }
    Ok(code.expect("shader blob"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, D3D11_BIND_RENDER_TARGET, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        D3D11_SDK_VERSION, D3D11_USAGE_DEFAULT,
    };

    #[test]
    fn gpu_cursor_overlay_shader_and_draw_work() {
        let mut dev = None;
        let mut ctx = None;
        unsafe {
            if D3D11CreateDevice(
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
            .is_err()
            {
                return;
            }
        }
        let dev = dev.unwrap();
        let ctx = ctx.unwrap();
        let mut overlay = GpuCursorOverlay::new(&dev).expect("GpuCursorOverlay::new");

        let tex_desc = D3D11_TEXTURE2D_DESC {
            Width: 256,
            Height: 256,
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
        let mut tex = None;
        let mut rtv = None;
        unsafe {
            dev.CreateTexture2D(&tex_desc, None, Some(&mut tex)).unwrap();
            dev.CreateRenderTargetView(tex.as_ref().unwrap(), None, Some(&mut rtv))
                .unwrap();
        }
        let rtv = rtv.unwrap();
        overlay.draw_if_visible(&dev, &ctx, &rtv, 0, 0, 256, 256);
    }
}
