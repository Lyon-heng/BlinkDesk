use crate::cursor::draw_cursor_onto_gdi_dc;
use crate::dxgi::{CaptureError, DisplayDescriptor, VirtualDesktopMetrics};
use std::mem::size_of;
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS,
    HBITMAP, HDC, ROP_CODE, SRCCOPY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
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
        let w = width.max(2) as i32;
        let h = height.max(2) as i32;

        unsafe {
            let screen_dc: HDC = GetDC(HWND::default());
            if screen_dc.is_invalid() {
                return Err(CaptureError::DesktopLocked);
            }

            let mem_dc: HDC = CreateCompatibleDC(screen_dc);
            if mem_dc.is_invalid() {
                ReleaseDC(HWND::default(), screen_dc);
                return Err(CaptureError::DesktopLocked);
            }

            let bmp: HBITMAP = CreateCompatibleBitmap(screen_dc, w, h);
            if bmp.is_invalid() {
                let _ = DeleteDC(mem_dc);
                ReleaseDC(HWND::default(), screen_dc);
                return Err(CaptureError::DesktopLocked);
            }

            let old_obj = SelectObject(mem_dc, bmp);
            let blt_ok = BitBlt(
                mem_dc,
                0,
                0,
                w,
                h,
                screen_dc,
                x,
                y,
                ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0),
            );
            if blt_ok.is_ok() && crate::compose_cursor_enabled() {
                draw_cursor_onto_gdi_dc(mem_dc, x, y, w, h);
            }

            let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
            let copied = if blt_ok.is_ok() {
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

            SelectObject(mem_dc, old_obj);
            let _ = DeleteObject(bmp);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);

            if copied == 0 {
                return Err(CaptureError::DesktopLocked);
            }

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
