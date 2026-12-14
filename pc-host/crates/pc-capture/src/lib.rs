pub mod cursor;
pub mod dxgi;
pub mod frame_dump;
pub mod gdi;
pub mod hybrid;
pub mod vdd;
pub mod vdd_native;

pub use dxgi::{
    CaptureError, CapturedGpuFrame, DesktopCapturer, DisplayDescriptor, DxgiDesktopCapturer,
    VirtualDesktopMetrics,
};
pub use gdi::{CpuBgraFrame, GdiBitBltCapturer};
pub use hybrid::{
    CaptureBackendKind, CapturedFramePayload, HybridCapturedFrame, HybridDesktopCapturer,
};
pub use vdd::{
    active_virtual_display_names, attach_virtual_display, create_virtual_display,
    detach_virtual_display, is_vdd_driver_ready, query_display_mode, query_vdd_status,
    remove_virtual_display, set_display_resolution, VddDriverState, VddStatusSnapshot,
};

use std::sync::atomic::{AtomicBool, Ordering};

/// 是否把 Windows 硬件光标合成进视频帧。
///
/// - `true`（历史行为）：服务端每帧把光标烧进画面，画面里永远有指针，但指针的刷新率被
///   帧率锁死；静止桌面时不会有新帧，光标移走后编码残差抹不干净的区域会一直留在客户端，
///   表现就是"鼠标停了还留着一个指针轮廓"。
/// - `false`（推荐，对标 Moonlight/PiuLink）：画面里不出现任何光标像素，由客户端本地
///   按指针位置绘制箭头。指针 0 延迟跟手，且不会产生任何编码残影。
static COMPOSE_CURSOR: AtomicBool = AtomicBool::new(true);

/// 设置是否在服务端合成光标（应在会话开始前调用一次）。
pub fn set_compose_cursor(on: bool) {
    COMPOSE_CURSOR.store(on, Ordering::Relaxed);
}

/// 读取当前光标合成开关。
pub fn compose_cursor_enabled() -> bool {
    COMPOSE_CURSOR.load(Ordering::Relaxed)
}
