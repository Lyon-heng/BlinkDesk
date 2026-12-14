use crate::cursor::draw_cursor_onto_gdi_dc;
use crate::dxgi::{CaptureError, DisplayDescriptor, VirtualDesktopMetrics};
use std::mem::size_of;
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetWindowDC, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
    DIB_RGB_COLORS, HBITMAP, HDC, ROP_CODE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetDesktopWindow, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

pub struct CpuBgraFrame {
    pub monitor_index: u8,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// GDI BitBlt 桌面采集器（当 DXGI 因锁屏/UAC/Session 隔离失效时的自动降级兜底）。
pub struct GdiBitBltCapturer {
    start_instant: Instant,
}

fn is_bgra_strided_black(bgra: &[u8]) -> bool {
    let step = (bgra.len() / 512).max(4) & !3;
    let mut i = 0usize;
    while i + 2 < bgra.len() {
        if bgra[i] != 0 || bgra[i + 1] != 0 || bgra[i + 2] != 0 {
            return false;
        }
        i += step;
    }
    true
}

impl GdiBitBltCapturer {
    pub fn new() -> Self {
        Self {
            start_instant: Instant::now(),
        }
    }

    pub fn fallback_topology(&self) -> VirtualDesktopMetrics {
        let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
        let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
        let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1) as u32;
        let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1) as u32;
        let pw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(1) as u32;
        let ph = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(1) as u32;

        VirtualDesktopMetrics {
            x: vx,
            y: vy,
            width: vw,
            height: vh,
            displays: vec![DisplayDescriptor {
                index: 0,
                device_name: "GDI-DISPLAY0".to_string(),
                is_primary: true,
                is_virtual: false,
                phys_x: 0,
                phys_y: 0,
                phys_width: pw,
                phys_height: ph,
                scale_factor: 1.0,
            }],
        }
    }

    pub fn capture_region(
        &self,
        monitor_index: u8,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<CpuBgraFrame, CaptureError> {
        self.capture_region_detailed(monitor_index, x, y, width, height)
            .map_err(|_| CaptureError::DesktopLocked)
    }

    pub fn capture_region_detailed(
        &self,
        monitor_index: u8,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> Result<CpuBgraFrame, String> {
        let w = width.max(2) as i32;
        let h = height.max(2) as i32;

        unsafe {
            let try_capture_from_dc = |screen_dc: HDC, use_desktop_wnd: HWND, rop: ROP_CODE| -> Result<Vec<u8>, String> {
                let mem_dc: HDC = CreateCompatibleDC(screen_dc);
                if mem_dc.is_invalid() {
                    let err = std::io::Error::last_os_error();
                    return Err(format!("CreateCompatibleDC failed: {err}"));
                }

                let bmp: HBITMAP = CreateCompatibleBitmap(screen_dc, w, h);
                if bmp.is_invalid() {
                    let err = std::io::Error::last_os_error();
                    let _ = DeleteDC(mem_dc);
                    return Err(format!("CreateCompatibleBitmap({w}x{h}) failed: {err}"));
                }

                let old_obj = SelectObject(mem_dc, bmp);
                let blt_res = BitBlt(mem_dc, 0, 0, w, h, screen_dc, x, y, rop);
                let blt_err = blt_res.as_ref().err().map(|e| e.to_string());
                if blt_res.is_ok() && crate::compose_cursor_enabled() {
                    draw_cursor_onto_gdi_dc(mem_dc, x, y, w, h);
                }

                let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
                let copied = if blt_res.is_ok() {
                    let mut bmi = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: w,
                            biHeight: -h, // Top-down scanlines matching DXGI BGRA layout
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    GetDIBits(
                        mem_dc,
                        bmp,
                        0,
                        h as u32,
                        Some(bgra.as_mut_ptr() as *mut _),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    )
                } else {
                    0
                };
                let dib_err = if copied == 0 && blt_err.is_none() {
                    Some(std::io::Error::last_os_error().to_string())
                } else {
                    None
                };

                SelectObject(mem_dc, old_obj);
                let _ = DeleteObject(bmp);
                let _ = DeleteDC(mem_dc);
                let _ = use_desktop_wnd;

                if let Some(e) = blt_err {
                    return Err(format!("BitBlt({x},{y},{w}x{h}) failed: {e}"));
                }
                if copied == 0 {
                    return Err(format!(
                        "GetDIBits({w}x{h}) returned 0: {}",
                        dib_err.unwrap_or_default()
                    ));
                }
                Ok(bgra)
            };

            let screen_dc: HDC = GetDC(HWND::default());
            if screen_dc.is_invalid() {
                return Err(format!(
                    "GetDC(NULL) returned invalid HDC: {}",
                    std::io::Error::last_os_error()
                ));
            }

            let mut bgra_res = try_capture_from_dc(
                screen_dc,
                HWND::default(),
                ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
            );
            if bgra_res.as_ref().is_err() || bgra_res.as_ref().is_ok_and(|b| is_bgra_strided_black(b)) {
                let fallback = try_capture_from_dc(screen_dc, HWND::default(), SRCCOPY);
                if fallback.as_ref().is_ok_and(|b| !is_bgra_strided_black(b))
                    || bgra_res.is_err()
                {
                    bgra_res = fallback;
                }
            }
            ReleaseDC(HWND::default(), screen_dc);

            if bgra_res.as_ref().is_err() || bgra_res.as_ref().is_ok_and(|b| is_bgra_strided_black(b)) {
                let desktop_hwnd = GetDesktopWindow();
                let wnd_dc = GetWindowDC(desktop_hwnd);
                if !wnd_dc.is_invalid() {
                    let wnd_try = try_capture_from_dc(wnd_dc, desktop_hwnd, SRCCOPY);
                    ReleaseDC(desktop_hwnd, wnd_dc);
                    if wnd_try.as_ref().is_ok_and(|b| !is_bgra_strided_black(b))
                        || bgra_res.is_err()
                    {
                        bgra_res = wnd_try;
                    }
                }
            }

            let bgra = bgra_res?;
            let cursor_pos = crate::cursor::visible_cursor_pos();
            crate::frame_dump::dump_bgra(&bgra, w as u32, h as u32, "gdi", cursor_pos);

            Ok(CpuBgraFrame {
                monitor_index,
                timestamp_us: self.start_instant.elapsed().as_micros() as u64,
                width: w as u32,
                height: h as u32,
                bgra,
            })
        }
    }
}

impl Default for GdiBitBltCapturer {
    fn default() -> Self {
        Self::new()
    }
}
