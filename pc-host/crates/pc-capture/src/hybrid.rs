use crate::dxgi::{
    CaptureError, CapturedGpuFrame, DesktopCapturer, DxgiDesktopCapturer, VirtualDesktopMetrics,
};
use crate::gdi::{CpuBgraFrame, GdiBitBltCapturer};
use std::time::{Duration, Instant};
use tracing::{info, warn};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureBackendKind {
    Dxgi,
    GdiBitBlt,
}

impl CaptureBackendKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dxgi => "DXGI_DUPLICATION",
            Self::GdiBitBlt => "GDI_BITBLT",
        }
    }
}

pub enum CapturedFramePayload {
    Gpu(CapturedGpuFrame),
    Cpu(CpuBgraFrame),
}

pub struct HybridCapturedFrame {
    pub backend: CaptureBackendKind,
    pub monitor_index: u8,
    pub timestamp_us: u64,
    pub width: u32,
    pub height: u32,
    pub payload: CapturedFramePayload,
}

/// 混合桌面采集器：优先 DXGI Desktop Duplication，遇到锁屏/UAC/ACCESS_LOST 自动降级至 GDI BitBlt，
/// 并每隔 2 秒探测恢复 DXGI 零拷贝链路。
pub struct HybridDesktopCapturer {
    dxgi: Option<DxgiDesktopCapturer>,
    gdi: GdiBitBltCapturer,
    active_backend: CaptureBackendKind,
    active_monitor: u8,
    last_dxgi_probe: Instant,
}

impl HybridDesktopCapturer {
    pub fn new(monitor_index: u8) -> Self {
        let gdi = GdiBitBltCapturer::new();
        match DxgiDesktopCapturer::new(monitor_index) {
            Ok(dxgi) => {
                info!(monitor_index, "HybridDesktopCapturer initialized with DXGI Desktop Duplication");
                Self {
                    dxgi: Some(dxgi),
                    gdi,
                    active_backend: CaptureBackendKind::Dxgi,
                    active_monitor: monitor_index,
                    last_dxgi_probe: Instant::now(),
                }
            }
            Err(err) => {
                warn!("DXGI unavailable at startup ({err}); falling back to GDI BitBlt");
                Self {
                    dxgi: None,
                    gdi,
                    active_backend: CaptureBackendKind::GdiBitBlt,
                    active_monitor: monitor_index,
                    last_dxgi_probe: Instant::now(),
                }
            }
        }
    }

    pub fn backend(&self) -> CaptureBackendKind {
        self.active_backend
    }

    pub fn d3d11_device_and_context(&self) -> Option<(&ID3D11Device, &ID3D11DeviceContext)> {
        self.dxgi
            .as_ref()
            .map(|d| (d.device(), d.device_context()))
    }

    pub fn enumerate_displays(&self) -> VirtualDesktopMetrics {
        if let Some(dxgi) = self.dxgi.as_ref() {
            if let Ok(m) = dxgi.enumerate_displays() {
                return m;
            }
        }
        self.gdi.fallback_topology()
    }

    pub fn select_display(&mut self, monitor_index: u8) -> Result<(), CaptureError> {
        self.active_monitor = monitor_index;
        if let Some(dxgi) = self.dxgi.as_mut() {
            match dxgi.select_display(monitor_index) {
                Ok(()) => {
                    self.active_backend = CaptureBackendKind::Dxgi;
                    return Ok(());
                }
                Err(err) => {
                    warn!(monitor_index, "DXGI select_display failed ({err}); falling back to GDI temporarily");
                    self.active_backend = CaptureBackendKind::GdiBitBlt;
                    self.last_dxgi_probe = Instant::now();
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    pub fn acquire_frame(&mut self, timeout: Duration) -> Result<HybridCapturedFrame, CaptureError> {
        // Recover DXGI quickly (every 500ms) after mode switches/UAC by re-acquiring duplication
        // on the SAME ID3D11Device (so MfHardwareEncoder stays GPU-zero-copy without device mismatch).
        if self.active_backend == CaptureBackendKind::GdiBitBlt
            && self.last_dxgi_probe.elapsed() >= Duration::from_millis(500)
        {
            self.last_dxgi_probe = Instant::now();
            if let Some(dxgi) = self.dxgi.as_mut() {
                if dxgi.select_display(self.active_monitor).is_ok() {
                    info!(monitor = self.active_monitor, "Recovered DXGI Desktop Duplication from GDI fallback");
                    self.active_backend = CaptureBackendKind::Dxgi;
                }
            } else if let Ok(dxgi) = DxgiDesktopCapturer::new(self.active_monitor) {
                info!(monitor = self.active_monitor, "Initialized DXGI Desktop Duplication from GDI fallback");
                self.dxgi = Some(dxgi);
                self.active_backend = CaptureBackendKind::Dxgi;
            }
        }

        if self.active_backend == CaptureBackendKind::Dxgi {
            if let Some(dxgi) = self.dxgi.as_mut() {
                match dxgi.acquire_frame(timeout) {
                    Ok(gpu) => {
                        return Ok(HybridCapturedFrame {
                            backend: CaptureBackendKind::Dxgi,
                            monitor_index: gpu.monitor_index,
                            timestamp_us: gpu.timestamp_us,
                            width: gpu.width,
                            height: gpu.height,
                            payload: CapturedFramePayload::Gpu(gpu),
                        });
                    }
                    Err(CaptureError::Timeout) => return Err(CaptureError::Timeout),
                    Err(CaptureError::AccessLost) => {
                        // Mode/fullscreen transitions often clear immediately on a clean re-acquire.
                        if dxgi.select_display(self.active_monitor).is_ok() {
                            if let Ok(gpu) = dxgi.acquire_frame(timeout) {
                                return Ok(HybridCapturedFrame {
                                    backend: CaptureBackendKind::Dxgi,
                                    monitor_index: gpu.monitor_index,
                                    timestamp_us: gpu.timestamp_us,
                                    width: gpu.width,
                                    height: gpu.height,
                                    payload: CapturedFramePayload::Gpu(gpu),
                                });
                            }
                        }
                        warn!("DXGI capture lost access; switching to GDI BitBlt fallback");
                        self.active_backend = CaptureBackendKind::GdiBitBlt;
                        self.last_dxgi_probe = Instant::now();
                    }
                    Err(err) => {
                        warn!("DXGI capture failed ({err}); switching to GDI BitBlt fallback");
                        self.active_backend = CaptureBackendKind::GdiBitBlt;
                        self.last_dxgi_probe = Instant::now();
                    }
                }
            }
        }

        let topo = self.enumerate_displays();
        let mon = topo
            .displays
            .iter()
            .find(|d| d.index == self.active_monitor)
            .or_else(|| topo.displays.first());
        let (mx, my, mw, mh) = mon
            .map(|d| (d.phys_x, d.phys_y, d.phys_width, d.phys_height))
            .unwrap_or((0, 0, 1920, 1080));

        let cpu = self
            .gdi
            .capture_region(self.active_monitor, mx, my, mw, mh)?;
        Ok(HybridCapturedFrame {
            backend: CaptureBackendKind::GdiBitBlt,
            monitor_index: cpu.monitor_index,
            timestamp_us: cpu.timestamp_us,
            width: cpu.width,
            height: cpu.height,
            payload: CapturedFramePayload::Cpu(cpu),
        })
    }
}
