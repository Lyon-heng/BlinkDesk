use crate::dxgi::{
    CaptureError, CapturedGpuFrame, DesktopCapturer, DxgiDesktopCapturer, VirtualDesktopMetrics,
};
use crate::gdi::{CpuBgraFrame, GdiBitBltCapturer};
use pc_core::secure_desktop::win32::{
    is_input_desktop_locked_or_secure, SecureDesktopPipeClient,
};
use pc_core::secure_desktop::{
    SecureDesktopRequest, SecureDesktopResponse, SECURE_DESKTOP_PIPE_NAME,
};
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
    secure_pipe: SecureDesktopPipeClient,
    start_instant: Instant,
    was_secure_desktop: bool,
    last_pipe_warn: Instant,
    last_secure_error: Option<String>,
}

impl HybridDesktopCapturer {
    pub fn new(monitor_index: u8) -> Self {
        let gdi = GdiBitBltCapturer::new();
        let secure_pipe = SecureDesktopPipeClient::new(SECURE_DESKTOP_PIPE_NAME);
        let start_instant = Instant::now();
        let locked_at_start = is_input_desktop_locked_or_secure();
        if locked_at_start {
            warn!("Input desktop is locked/secure at startup; initializing in GDI SecureDesktop mode");
            return Self {
                dxgi: None,
                gdi,
                active_backend: CaptureBackendKind::GdiBitBlt,
                active_monitor: monitor_index,
                last_dxgi_probe: Instant::now(),
                secure_pipe,
                start_instant,
                was_secure_desktop: true,
                last_pipe_warn: Instant::now() - Duration::from_secs(10),
                last_secure_error: None,
            };
        }
        match DxgiDesktopCapturer::new(monitor_index) {
            Ok(dxgi) => {
                info!(monitor_index, "HybridDesktopCapturer initialized with DXGI Desktop Duplication");
                Self {
                    dxgi: Some(dxgi),
                    gdi,
                    active_backend: CaptureBackendKind::Dxgi,
                    active_monitor: monitor_index,
                    last_dxgi_probe: Instant::now(),
                    secure_pipe,
                    start_instant,
                    was_secure_desktop: false,
                    last_pipe_warn: Instant::now() - Duration::from_secs(10),
                    last_secure_error: None,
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
                    secure_pipe,
                    start_instant,
                    was_secure_desktop: false,
                    last_pipe_warn: Instant::now() - Duration::from_secs(10),
                    last_secure_error: None,
                }
            }
        }
    }

    pub fn backend(&self) -> CaptureBackendKind {
        self.active_backend
    }

    pub fn last_secure_error(&self) -> Option<&str> {
        self.last_secure_error.as_deref()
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

    fn try_capture_secure_pipe(
        &mut self,
        mx: i32,
        my: i32,
        mw: u32,
        mh: u32,
    ) -> Result<HybridCapturedFrame, CaptureError> {
        let req = SecureDesktopRequest::CaptureRegion {
            monitor_index: self.active_monitor,
            x: mx,
            y: my,
            width: mw,
            height: mh,
            compose_cursor: crate::compose_cursor_enabled(),
        };
        match self.secure_pipe.request(&req) {
            Ok(SecureDesktopResponse::Frame {
                width,
                height,
                bgra,
                ..
            }) => {
                self.last_secure_error = None;
                let ts = self.start_instant.elapsed().as_micros() as u64;
                Ok(HybridCapturedFrame {
                    backend: CaptureBackendKind::GdiBitBlt,
                    monitor_index: self.active_monitor,
                    timestamp_us: ts,
                    width,
                    height,
                    payload: CapturedFramePayload::Cpu(CpuBgraFrame {
                        monitor_index: self.active_monitor,
                        timestamp_us: ts,
                        width,
                        height,
                        bgra,
                    }),
                })
            }
            Ok(SecureDesktopResponse::DesktopUnavailable(msg)) => {
                self.last_secure_error = Some(msg.clone());
                if self.last_pipe_warn.elapsed() >= Duration::from_secs(5) {
                    self.last_pipe_warn = Instant::now();
                    warn!("secure desktop capture unavailable: {msg}");
                }
                Err(CaptureError::DesktopLocked)
            }
            Ok(SecureDesktopResponse::Error(msg)) => {
                self.last_secure_error = Some(msg.clone());
                if self.last_pipe_warn.elapsed() >= Duration::from_secs(5) {
                    self.last_pipe_warn = Instant::now();
                    warn!("secure desktop capture error: {msg}");
                }
                Err(CaptureError::DesktopLocked)
            }
            Ok(_) => {
                self.last_secure_error = Some("unexpected secure desktop pipe response".to_string());
                Err(CaptureError::DesktopLocked)
            }
            Err(err) => {
                self.last_secure_error = Some(err.to_string());
                if self.last_pipe_warn.elapsed() >= Duration::from_secs(5) {
                    self.last_pipe_warn = Instant::now();
                    warn!("secure desktop pipe connect/read failed (is P2PRemotePCService running?): {err}");
                }
                Err(CaptureError::DesktopLocked)
            }
        }
    }

    pub fn acquire_frame(&mut self, timeout: Duration) -> Result<HybridCapturedFrame, CaptureError> {
        let secure_active = is_input_desktop_locked_or_secure();
        if secure_active {
            if !self.was_secure_desktop {
                info!("Input desktop switched to secure/lock desktop; routing capture via SecureDesktop bridge");
            }
            self.was_secure_desktop = true;
            self.active_backend = CaptureBackendKind::GdiBitBlt;
        } else if self.was_secure_desktop {
            self.was_secure_desktop = false;
            info!("Input desktop returned to Default; scheduling immediate DXGI recovery");
            self.last_dxgi_probe = Instant::now() - Duration::from_secs(2);
        }

        // Recover DXGI quickly (every 500ms) after mode switches/UAC/unlock by re-acquiring duplication
        // on the SAME ID3D11Device (so MfHardwareEncoder stays GPU-zero-copy without device mismatch).
        if !secure_active
            && self.active_backend == CaptureBackendKind::GdiBitBlt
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

        if secure_active {
            return self.try_capture_secure_pipe(mx, my, mw, mh);
        }

        match self.gdi.capture_region(self.active_monitor, mx, my, mw, mh) {
            Ok(cpu) => Ok(HybridCapturedFrame {
                backend: CaptureBackendKind::GdiBitBlt,
                monitor_index: cpu.monitor_index,
                timestamp_us: cpu.timestamp_us,
                width: cpu.width,
                height: cpu.height,
                payload: CapturedFramePayload::Cpu(cpu),
            }),
            Err(CaptureError::DesktopLocked) => self.try_capture_secure_pipe(mx, my, mw, mh),
            Err(err) => Err(err),
        }
    }
}
