use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::Result;
use pc_core::protocol::{BinaryKeyFrame, MouseButton, PointerAction, PointerFrame};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, ClientToScreen, CreateCompatibleDC, CreateDIBSection, CreateFontW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GdiFlush,
    GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, MonitorFromWindow, ScreenToClient,
    SelectObject, SetBkMode, SetBrushOrgEx, SetStretchBltMode, SetTextColor, StretchDIBits, BI_RGB,
    BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, HALFTONE, HBITMAP, HBRUSH, HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SetFocus, TrackMouseEvent, MAPVK_VK_TO_VSC,
    MAPVK_VSC_TO_VK_EX, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, DrawIconEx, GetClientRect, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetSystemMetrics, GetWindowLongPtrW, GetWindowRect, IsIconic, IsZoomed, LoadCursorW,
    LoadIconW, LoadImageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetCursor,
    SetCursorPos, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos,
    SetWindowsHookExW, ShowCursor, ShowWindow, UnhookWindowsHookEx, CS_HREDRAW, CS_VREDRAW,
    DI_NORMAL, GWLP_USERDATA, GWL_STYLE, HC_ACTION, HCURSOR, HHOOK, HICON, HMENU, HTCAPTION,
    HTCLIENT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG, ICON_SMALL,
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, IDC_UPARROW, IDC_WAIT, IMAGE_ICON, KBDLLHOOKSTRUCT, LLKHF_EXTENDED,
    LLKHF_INJECTED, LR_DEFAULTCOLOR, MSG, NCCALCSIZE_PARAMS, SM_CXICON, SM_CXPADDEDBORDER,
    SM_CXSCREEN, SM_CXSMICON, SM_CYFRAME, SM_CYICON, SM_CYSCREEN, SM_CYSMICON, SWP_FRAMECHANGED,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOW, WH_KEYBOARD_LL, WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SETFOCUS, WM_SETICON, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

#[link(name = "imm32")]
extern "system" {
    fn ImmAssociateContext(hwnd: isize, himc: isize) -> isize;
}

/// 当前正在运行低级键盘钩子隔离的远程控制窗口句柄（单进程单窗口）。
static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);

use crate::video::FrameStore;

#[derive(Debug, Clone)]
pub enum InputEvent {
    Pointer(PointerFrame),
    Key(BinaryKeyFrame),
    Gamepad(pc_core::protocol::GamepadFrame),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScaleMode {
    Fit,
    Actual,
    Stretch,
}

impl ScaleMode {
    fn next(self) -> Self {
        match self {
            ScaleMode::Fit => ScaleMode::Actual,
            ScaleMode::Actual => ScaleMode::Stretch,
            ScaleMode::Stretch => ScaleMode::Fit,
        }
    }

    fn label(self) -> &'static str {
        match self {
            ScaleMode::Fit => "适应窗口",
            ScaleMode::Actual => "原始大小",
            ScaleMode::Stretch => "拉伸填充",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PanelAction {
    Resolution,
    HostResolution,
    Fps,
    Monitor,
    Scale,
    DecodeGpu,
    Fullscreen,
    MouseControl,
    Relative,
    Stats,
    Mute,
    Clipboard,
    Screenshot,
    LockScreen,
    TaskManager,
    Disconnect,
}

const PANEL_ACTIONS: [PanelAction; 16] = [
    PanelAction::Resolution,
    PanelAction::HostResolution,
    PanelAction::Fps,
    PanelAction::Monitor,
    PanelAction::Scale,
    PanelAction::DecodeGpu,
    PanelAction::Fullscreen,
    PanelAction::MouseControl,
    PanelAction::Relative,
    PanelAction::Stats,
    PanelAction::Mute,
    PanelAction::Clipboard,
    PanelAction::Screenshot,
    PanelAction::LockScreen,
    PanelAction::TaskManager,
    PanelAction::Disconnect,
];

#[derive(Clone)]
struct DecodeChoice {
    key: String,
    label: String,
    full_name: String,
}

fn build_decode_choices() -> Vec<DecodeChoice> {
    let mut out = vec![DecodeChoice {
        key: "auto".to_string(),
        label: "自动优先".to_string(),
        full_name: "自动优先 (大显存高性能显卡)".to_string(),
    }];
    for g in crate::mf_dec::list_decode_gpu_options() {
        let vram_tag = if g.vram_mb >= 1024 {
            format!("{}G", (g.vram_mb + 512) / 1024)
        } else if g.vram_mb > 0 {
            format!("{}M", g.vram_mb)
        } else {
            String::new()
        };
        let label = if g.h264_hw {
            g.name.clone()
        } else {
            format!("{} (无D3D11VA)", g.name)
        };
        let full_name = if !g.h264_hw {
            format!("{} (未开放 D3D11VA 硬解 · DXGI {})", g.name, g.dxgi_index)
        } else if vram_tag.is_empty() {
            format!("{} (DXGI {})", g.name, g.dxgi_index)
        } else {
            format!("{} ({} · DXGI {})", g.name, vram_tag, g.dxgi_index)
        };
        out.push(DecodeChoice {
            key: g.key,
            label,
            full_name,
        });
    }
    out.push(DecodeChoice {
        key: "cpu".to_string(),
        label: "CPU 软解".to_string(),
        full_name: "CPU 软解 (Windows MF)".to_string(),
    });
    out
}

/// 可选观看分辨率（仅控制远控串流画面清晰度，不改变被控电脑屏幕分辨率）。
pub const RESOLUTIONS: [(&str, u32, u32); 5] = [
    ("1280×720", 1280, 720),
    ("1600×900", 1600, 900),
    ("1920×1080", 1920, 1080),
    ("2560×1440", 2560, 1440),
    ("3840×2160", 3840, 2160),
];

/// 可选被控端本身分辨率（切换后会直接同步修改被控电脑的 Windows 显示器分辨率）。
pub const HOST_RESOLUTIONS: [(&str, u32, u32); 6] = [
    ("保持原样", 0, 0),
    ("1280×720", 1280, 720),
    ("1600×900", 1600, 900),
    ("1920×1080", 1920, 1080),
    ("2560×1440", 2560, 1440),
    ("3840×2160", 3840, 2160),
];

/// 可选帧率（与被控端与手机端一致，支持 30 / 60 / 120 / 144 / 240 FPS）。
pub const FPS_OPTIONS: [u8; 5] = [30, 60, 120, 144, 240];

/// 按分辨率与帧率估算码率（1080p60 ≈ 14Mbps，高刷按亚线性倍率平滑增长）。
fn bitrate_for(width: u32, height: u32, fps: u8) -> u32 {
    let scale = (width as f32 * height as f32) / (1920.0 * 1080.0);
    let fps_scale = (fps as f32 / 60.0).powf(0.65);
    (14000.0 * scale * fps_scale).clamp(3000.0, 45000.0) as u32
}

#[derive(Clone)]
pub struct MonitorInfo {
    pub index: u8,
    pub name: String,
    pub is_virtual: bool,
}

/// 会话期间 GUI 与后台会话循环共享的状态。
#[derive(Clone)]
pub struct GuiShared {
    pub clipboard_enabled: Arc<AtomicBool>,
    pub monitors: Arc<Mutex<Vec<MonitorInfo>>>,
    pub active_monitor: Arc<AtomicU8>,
    pub notice: Arc<Mutex<(String, Instant)>>,
    /// 远端视频编码格式（如 video/H264），黑屏时显示便于排查。
    pub codec: Arc<Mutex<String>>,
    /// WebRTC 连接状态（连接中/连接失败等）。
    pub ice: Arc<Mutex<String>>,
    /// 被控端光标状态，用于隐藏本地光标后绘制唯一光标。
    pub cursor: Arc<Mutex<Option<crate::rtc::RemoteCursor>>>,
    pub cursor_seq: Arc<AtomicU64>,
    /// 被控端编码显卡与后端（如 "Intel UHD 770 (MF_HW_H264)" 或 "SW_H264"）。
    pub host_encoder: Arc<Mutex<String>>,
    /// 被控端当前实际生效的目标帧率（从 host_telemetry 同步，0 表示尚未上报）
    pub host_target_fps: Arc<AtomicU8>,
}

impl GuiShared {
    pub fn new() -> Self {
        Self {
            clipboard_enabled: Arc::new(AtomicBool::new(true)),
            monitors: Arc::new(Mutex::new(Vec::new())),
            active_monitor: Arc::new(AtomicU8::new(0)),
            notice: Arc::new(Mutex::new((String::new(), Instant::now() - std::time::Duration::from_secs(10)))),
            codec: Arc::new(Mutex::new(String::new())),
            ice: Arc::new(Mutex::new("未连接".to_string())),
            cursor: Arc::new(Mutex::new(None)),
            cursor_seq: Arc::new(AtomicU64::new(0)),
            host_encoder: Arc::new(Mutex::new(String::new())),
            host_target_fps: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn push_notice(&self, message: impl Into<String>) {
        let mut slot = self.notice.lock().unwrap();
        *slot = (message.into(), Instant::now());
    }
}

impl Default for GuiShared {
    fn default() -> Self {
        Self::new()
    }
}

/// GUI 发给后台会话循环的控制命令。
#[derive(Debug, Clone)]
pub enum GuiCommand {
    SwitchMonitor(u8),
    Shortcut(&'static str),
    StreamConfig {
        max_width: u32,
        max_height: u32,
        target_fps: u8,
        max_bitrate_kbps: u32,
        apply_display_mode: bool,
        display_width: Option<u32>,
        display_height: Option<u32>,
        restore_display_mode: bool,
    },
    RequestKeyframe,
}

pub fn command_channel() -> (
    UnboundedSender<GuiCommand>,
    tokio::sync::mpsc::UnboundedReceiver<GuiCommand>,
) {
    tokio::sync::mpsc::unbounded_channel()
}

// 清爽无黑色冰川天蓝浮层视觉体系（与新版 pc-agent 主界面统一，全部采用 SDF 抗锯齿与毛玻璃混色）
const COL_CANVAS_BG: u32 = 0x00F5F0ED; // #EDF0F5 Liquid Glass 柔和折射雾底（取代纯黑留边）
const COL_UI_BG: u32 = 0x00FFFFFF; // #FFFFFF 纯白毛玻璃浮卡与控制胶囊
const COL_UI_BORDER: u32 = 0x00E8D3C3; // #C3D3E8 冰晶玻璃外沿描边
const COL_UI_DIVIDER: u32 = 0x00F2E5DC; // #DCE5F2 1px 晶边分割线
const COL_UI_HOVER: u32 = 0x00FFF5ED; // #EDF5FF 冰晶蓝悬停高亮
const COL_UI_SURFACE_2: u32 = 0x00FCF8F6; // #F6F8FC 内凹晶面底
const COL_UI_TEXT: u32 = 0x001F1714; // #14171F 深曜石主字（无纯黑）
const COL_UI_DIM: u32 = 0x0068554B; // #4B5568 次级字
const COL_UI_MUTED: u32 = 0x0099857A; // #7A8599 弱提示字
const COL_UI_ACCENT: u32 = 0x00FF9132; // #3291FF LiquidGlass-Vue 晶蓝主色
const COL_UI_ACCENT_SOFT: u32 = 0x00FFEEDC; // #DCEEFF 冰晶淡蓝胶囊底
const COL_UI_ACCENT_BORDER: u32 = 0x00FFC28E; // #8EC2FF 冰晶蓝描边
const COL_UI_GREEN: u32 = 0x004A8A0E; // #0E8A4A ● LIVE 翠绿字
const COL_UI_GREEN_SOFT: u32 = 0x00E7F5DC; // #DCF5E7 LIVE 胶囊底
const COL_UI_GREEN_BORDER: u32 = 0x00A7E3C2; // #A7E3C2 LIVE 胶囊边
const COL_UI_DANGER: u32 = 0x001C1CB9; // #B91C1C 断开连接红字
const COL_UI_DANGER_SOFT: u32 = 0x00E2E2FE; // #FEE2E2 柔红底
const COL_UI_DANGER_BORDER: u32 = 0x00A5A5FC; // #FCA5A5 柔红边

// 自绘一体化标题栏与控制胶囊尺寸（窗口模式下三段控制条直接置于三大金刚键左侧，画面 100% 无遮挡）
const TITLEBAR_H: i32 = 38;
const WIN_BTN_W: i32 = 46;
const WIN_BTNS_TOTAL_W: i32 = WIN_BTN_W * 3;
const DOCK_TOP_FS: i32 = 10;
const DOCK_H_TB: i32 = 28;
const DOCK_H_FS: i32 = 34;
const DOCK_W_STATS: i32 = 90;
const DOCK_W_FULL: i32 = 60;
const DOCK_W_MENU: i32 = 74;
const DOCK_W: i32 = DOCK_W_STATS + DOCK_W_FULL + DOCK_W_MENU;
const COL_CLOSE_HOVER: u32 = 0x002311E8; // #E81123 Windows 标准关闭悬停红

// 悬浮控制菜单面板尺寸
const PANEL_W: i32 = 340;
const ITEM_H: i32 = 34;
const PANEL_PAD: i32 = 8;
const GROUP_GAP: i32 = 9;

// 命中区域 ID：0=状态HUD，1=全屏，2=控制菜单，3=最小化，4=最大化/还原，5=关闭，6=快捷键提示胶囊，10..=菜单条目
const HIT_DOCK_STATS: usize = 0;
const HIT_DOCK_FULL: usize = 1;
const HIT_DOCK_MENU: usize = 2;
const HIT_WIN_MIN: usize = 3;
const HIT_WIN_MAX: usize = 4;
const HIT_WIN_CLOSE: usize = 5;
const HIT_MOUSE_HINT: usize = 6;
const HIT_PANEL_BASE: usize = 10;
const MOUSE_HINT_W: i32 = 166;

struct GuiState {
    store: Arc<FrameStore>,
    input_tx: UnboundedSender<InputEvent>,
    title: String,
    icon_small: HICON,
    tracking_mouse: bool,
    video_rect: RECT,
    relative_mode: bool,
    mouse_paused: bool,
    center: POINT,
    seq: u32,
    // 32 位 DIB 双缓冲：既供 StretchDIBits 零闪烁直贴视频，也支持 SDF 抗锯齿毛玻璃浮层直接像素混色。
    mem_dc: HDC,
    mem_bitmap: HBITMAP,
    mem_bits: *mut u32,
    mem_old_bitmap: HGDIOBJ,
    mem_w: i32,
    mem_h: i32,
    last_frame_seq: u64,
    // 画面设置
    scale_mode: ScaleMode,
    show_panel: bool,
    hover: Option<usize>,
    stats_overlay: bool,
    audio_mute: Option<Arc<AtomicBool>>,
    fullscreen: bool,
    saved_style: isize,
    saved_rect: RECT,
    font_ui: HFONT,
    font_ui_bold: HFONT,
    font_small: HFONT,
    font_micro: HFONT,
    hud_rect: RECT,
    hud_ghost: bool,
    stats_frames: u64,
    stats_instant: Instant,
    stats_fps: f32,
    shared: GuiShared,
    cmd_tx: UnboundedSender<GuiCommand>,
    resolution_index: usize,
    host_resolution_index: usize,
    fps_index: usize,
    user_overrode_fps: bool,
    decode_choices: Vec<DecodeChoice>,
    decode_choice_idx: usize,
    ui_instant: Instant,
    last_mouse: POINT,
    last_cursor_seq: u64,
    /// 当前被按住尚未抬起的物理键 `(vk, scan, is_extended)`，切窗失焦时统一抬起防止卡键。
    held_keys: Vec<(u16, u16, bool)>,
}

pub fn run(
    store: Arc<FrameStore>,
    title: String,
    input_tx: UnboundedSender<InputEvent>,
    audio_mute: Option<Arc<AtomicBool>>,
    shared: GuiShared,
    cmd_tx: UnboundedSender<GuiCommand>,
) -> Result<()> {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        let icon_big = LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXICON),
            GetSystemMetrics(SM_CYICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .or_else(|_| LoadIconW(hinstance, PCWSTR(1usize as *const u16)))
        .unwrap_or_default();
        let icon_small = LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            GetSystemMetrics(SM_CXSMICON),
            GetSystemMetrics(SM_CYSMICON),
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or(icon_big);
        let class_name = w!("PcRemoteClientWindow");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            lpszClassName: class_name,
            hIcon: icon_big,
            hIconSm: icon_small,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let font_ui = CreateFontW(
            -14,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft YaHei UI"),
        );
        let font_ui_bold = CreateFontW(
            -14,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft YaHei UI"),
        );
        let font_small = CreateFontW(
            -12,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft YaHei UI"),
        );
        let font_micro = CreateFontW(
            -11,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
            w!("Microsoft YaHei UI"),
        );

        let decode_choices = build_decode_choices();
        let initial_decode_pref = store.decode_pref();
        let show_stats_on_start = !initial_decode_pref.eq_ignore_ascii_case("auto");
        let decode_choice_idx = decode_choices
            .iter()
            .position(|c| c.key.eq_ignore_ascii_case(&initial_decode_pref))
            .unwrap_or(0);

        let title_w: Vec<u16> = format!("{title}\0").encode_utf16().collect();
        let state = Box::new(GuiState {
            store,
            input_tx,
            title,
            icon_small,
            tracking_mouse: false,
            video_rect: RECT::default(),
            relative_mode: false,
            mouse_paused: false,
            center: POINT::default(),
            seq: 1,
            mem_dc: HDC::default(),
            mem_bitmap: HBITMAP::default(),
            mem_bits: std::ptr::null_mut(),
            mem_old_bitmap: HGDIOBJ::default(),
            mem_w: 0,
            mem_h: 0,
            last_frame_seq: u64::MAX,
            scale_mode: ScaleMode::Fit,
            show_panel: false,
            hover: None,
            stats_overlay: show_stats_on_start,
            audio_mute,
            fullscreen: false,
            saved_style: 0,
            saved_rect: RECT::default(),
            font_ui,
            font_ui_bold,
            font_small,
            font_micro,
            hud_rect: RECT::default(),
            hud_ghost: false,
            stats_frames: 0,
            stats_instant: Instant::now(),
            stats_fps: 0.0,
            shared,
            cmd_tx,
            resolution_index: std::env::var("BLINKDESK_MAX_WIDTH")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .and_then(|w| RESOLUTIONS.iter().position(|(_, rw, _)| *rw == w))
                .unwrap_or(2),
            host_resolution_index: 0,
            fps_index: std::env::var("BLINKDESK_TARGET_FPS")
                .ok()
                .and_then(|v| v.parse::<u8>().ok())
                .filter(|&f| f > 0)
                .and_then(|f| FPS_OPTIONS.iter().position(|&rf| rf == f))
                .unwrap_or(1),
            user_overrode_fps: std::env::var("BLINKDESK_TARGET_FPS")
                .ok()
                .and_then(|v| v.parse::<u8>().ok())
                .is_some_and(|f| f > 0),
            decode_choices,
            decode_choice_idx,
            ui_instant: Instant::now(),
            last_mouse: POINT { x: -1, y: -1 },
            last_cursor_seq: u64::MAX,
            held_keys: Vec::with_capacity(16),
        });
        let state_ptr = Box::into_raw(state);

        // 按精确 16:9 视频客户区 + 38px 自绘标题栏计算初始外框并居中，消除首次打开上下留边。
        let win_style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_THICKFRAME
            | WS_VISIBLE;
        let scr_w = GetSystemMetrics(SM_CXSCREEN).max(1280);
        let scr_h = GetSystemMetrics(SM_CYSCREEN).max(720);
        let init_cw = ((scr_w as f32 * 0.72).round() as i32).clamp(1152, 1600);
        let init_vid_h = (init_cw * 9 / 16).min(scr_h - 140 - TITLEBAR_H).max(648);
        let init_cw = init_vid_h * 16 / 9;
        let init_ch = init_vid_h + TITLEBAR_H;
        let mut adj = RECT {
            left: 0,
            top: 0,
            right: init_cw,
            bottom: init_ch,
        };
        let _ = AdjustWindowRectEx(&mut adj, win_style, false, WINDOW_EX_STYLE::default());
        let border_lr = (adj.right - adj.left) - init_cw;
        let border_b = adj.bottom - init_ch;
        let outer_w = init_cw + border_lr;
        let outer_h = init_ch + border_b;
        let pos_x = ((scr_w - outer_w) / 2).max(20);
        let pos_y = ((scr_h - outer_h) / 2).max(20);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            PCWSTR(title_w.as_ptr()),
            win_style,
            pos_x,
            pos_y,
            outer_w,
            outer_h,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(state_ptr as *const _),
        )?;

        // 立即触发一次 WM_NCCALCSIZE 让一体化标题栏生效，同时保留 Windows 11 原生圆角与阴影。
        let _ = SetWindowPos(
            hwnd,
            HWND::default(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );

        if !icon_big.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon_big.0 as isize));
        }
        if !icon_small.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon_small.0 as isize));
        }

        // 彻底脱离本机中文输入法（IME）：远程桌面窗口必须把原始按键直传到被控端，
        // 否则本机中文输入法会把所有字母/数字吞成 VK_PROCESSKEY (0xE5)，导致远端完全无响应。
        let _ = ImmAssociateContext(hwnd.0 as isize, 0);

        if let Some(st) = state_from(hwnd) {
            st.store.set_notify_hwnd(hwnd.0 as isize);
        }
        // 安装低级键盘钩子（WH_KEYBOARD_LL）：只要当前控制窗口处于前台且未打开设置面板，
        // 拦截包括 Win / Win+组合键 / Alt+Tab / Alt+F4 / Ctrl+Esc / 第三方全局热键在内的全部物理按键，
        // 仅发送给被控端，本机桌面与外部程序完全不受影响；切出窗口或最小化后自动放行。
        HOOK_HWND.store(hwnd.0 as isize, Ordering::Release);
        let kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hinstance, 0).ok();

        // 视频帧由解码线程经 WM_APP_NEW_FRAME 事件驱动零延迟唤醒（支持 60/120/240fps）；
        // 定时器只负责 HUD 统计刷新与光标形状同步，不再受 15.625ms 系统时钟粒度限制。
        SetTimer(hwnd, 1, 50, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            // 故意不调用 TranslateMessage：远程桌面窗口没有本地输入框，
            // 调用 TranslateMessage 会触发本机 IME 拦截键盘，把 WM_KEYDOWN 变成 VK_PROCESSKEY。
            DispatchMessageW(&msg);
        }

        HOOK_HWND.store(0, Ordering::Release);
        if let Some(hook) = kb_hook {
            let _ = UnhookWindowsHookEx(hook);
        }
    }
    Ok(())
}

unsafe fn release_remote_held_keys(state: &mut GuiState) {
    for (vk, scan, is_extended) in state.held_keys.drain(..) {
        let _ = state.input_tx.send(InputEvent::Key(BinaryKeyFrame {
            is_down: false,
            is_extended,
            modifiers_mask: 0,
            vk_code: vk,
            scan_code: scan,
        }));
    }
}

/// 低级键盘钩子：远程控制窗口在前台时隔离全部物理按键（含 Win / Alt+Tab / 系统热键），
/// 只转发给被控端，避免触发本机开始菜单、切换窗口或本机输入法。
unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let hwnd_raw = HOOK_HWND.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut _);
            if GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() {
                let kbd = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
                // 放行软件注入的按键，只拦截真实物理键盘输入。
                if (kbd.flags.0 & LLKHF_INJECTED.0) == 0 {
                    let msg = wparam.0 as u32;
                    let is_down = match msg {
                        WM_KEYDOWN | WM_SYSKEYDOWN => Some(true),
                        WM_KEYUP | WM_SYSKEYUP => Some(false),
                        _ => None,
                    };
                    if let (Some(is_down), Some(state)) = (is_down, state_from(hwnd)) {
                        let vk = (kbd.vkCode & 0xFFFF) as u16;
                        // 全局退出/恢复鼠标控制快捷键：Ctrl + Alt + M
                        // 注意：WH_KEYBOARD_LL 会拦截吞掉本机 Ctrl/Alt，因此必须同时检查 state.held_keys，
                        // 否则 GetAsyncKeyState 读不到被拦截的 Ctrl/Alt 导致快捷键失效！
                        let ctrl_held = state
                            .held_keys
                            .iter()
                            .any(|(k, _, _)| matches!(*k, 0x11 | 0xA2 | 0xA3))
                            || (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0;
                        let alt_held = state
                            .held_keys
                            .iter()
                            .any(|(k, _, _)| matches!(*k, 0x12 | 0xA4 | 0xA5))
                            || (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0;
                        if vk == 0x4D && ctrl_held && alt_held {
                            if is_down {
                                release_remote_held_keys(state);
                                toggle_mouse_control(hwnd, state);
                            }
                            return LRESULT(1);
                        }
                        if !state.show_panel {
                            if vk != 0 && vk != 0xE5 {
                                let is_extended = (kbd.flags.0 & LLKHF_EXTENDED.0) != 0;
                                let scan = if kbd.scanCode != 0 {
                                    (kbd.scanCode & 0xFF) as u16
                                } else {
                                    MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16
                                };

                                // 本机快捷控制键：F11 全屏切换、F8 相对鼠标、全屏无修饰键按 ESC 退出全屏。
                                if vk == 0x7A {
                                    if is_down {
                                        release_remote_held_keys(state);
                                        toggle_fullscreen(hwnd, state);
                                    }
                                    return LRESULT(1);
                                }
                                if vk == 0x77 {
                                    if is_down {
                                        release_remote_held_keys(state);
                                        toggle_relative(hwnd, state);
                                    }
                                    return LRESULT(1);
                                }
                                if vk == 0x1B && state.fullscreen && state.held_keys.is_empty() {
                                    if is_down {
                                        release_remote_held_keys(state);
                                        toggle_fullscreen(hwnd, state);
                                    }
                                    return LRESULT(1);
                                }

                                // 防止本机卡键：如果某个键是在切进窗口之前就按下的，抬起时放行给本机系统配对。
                                if !is_down && !state.held_keys.iter().any(|(k, _, _)| *k == vk) {
                                    return CallNextHookEx(HHOOK::default(), code, wparam, lparam);
                                }

                                if is_down {
                                    if !state.held_keys.iter().any(|(k, _, _)| *k == vk) {
                                        state.held_keys.push((vk, scan, is_extended));
                                    }
                                } else {
                                    state.held_keys.retain(|(k, _, _)| *k != vk);
                                }

                                let _ = state.input_tx.send(InputEvent::Key(BinaryKeyFrame {
                                    is_down,
                                    is_extended,
                                    modifiers_mask: 0,
                                    vk_code: vk,
                                    scan_code: scan,
                                }));
                                return LRESULT(1);
                            }
                        }
                    }
                }
            }
        }
    }
    CallNextHookEx(HHOOK::default(), code, wparam, lparam)
}

unsafe fn state_from(hwnd: HWND) -> Option<&'static mut GuiState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState;
    ptr.as_mut()
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW;
            if let Some(create) = create.as_ref() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 {
                let is_fs = state_from(hwnd).map(|s| s.fullscreen).unwrap_or(false);
                if !is_fs {
                    let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                    let orig_top = params.rgrc[0].top;
                    let _ = DefWindowProcW(hwnd, msg, wparam, lparam);
                    if IsZoomed(hwnd).as_bool() {
                        let pad = GetSystemMetrics(SM_CYFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER);
                        params.rgrc[0].top = orig_top + pad;
                    } else {
                        params.rgrc[0].top = orig_top;
                    }
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            let is_fs = state_from(hwnd).map(|s| s.fullscreen).unwrap_or(false);
            if !is_fs {
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let mut pt = POINT { x: sx, y: sy };
                if ScreenToClient(hwnd, &mut pt).as_bool() {
                    let mut client = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client);
                    let cw = client.right.max(1);
                    let zoomed = IsZoomed(hwnd).as_bool();
                    if !zoomed && pt.y >= 0 && pt.y < 5 {
                        if pt.x < 8 {
                            return LRESULT(HTTOPLEFT as isize);
                        }
                        if pt.x > cw - 8 {
                            return LRESULT(HTTOPRIGHT as isize);
                        }
                        return LRESULT(HTTOP as isize);
                    }
                    if pt.y >= 0 && pt.y < TITLEBAR_H && pt.x >= 0 && pt.x < cw {
                        let panel_open = state_from(hwnd).map(|s| s.show_panel).unwrap_or(false);
                        if hit_test(cw, pt.x, pt.y, panel_open, false).is_some() {
                            return LRESULT(HTCLIENT as isize);
                        }
                        return LRESULT(HTCAPTION as isize);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCDESTROY => {
            HOOK_HWND.store(0, Ordering::Release);
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState;
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.store.set_notify_hwnd(0);
                if !state.mem_bitmap.is_invalid() {
                    let _ = SelectObject(state.mem_dc, state.mem_old_bitmap);
                    let _ = DeleteObject(state.mem_bitmap);
                    state.mem_bitmap = HBITMAP::default();
                    state.mem_bits = std::ptr::null_mut();
                }
                if !state.mem_dc.is_invalid() {
                    let _ = DeleteDC(state.mem_dc);
                    state.mem_dc = HDC::default();
                }
                if !state.font_ui.is_invalid() {
                    let _ = DeleteObject(state.font_ui);
                }
                if !state.font_ui_bold.is_invalid() {
                    let _ = DeleteObject(state.font_ui_bold);
                }
                if !state.font_small.is_invalid() {
                    let _ = DeleteObject(state.font_small);
                }
                if !state.font_micro.is_invalid() {
                    let _ = DeleteObject(state.font_micro);
                }
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => {
            // 背景由 paint 在后台缓冲里统一绘制，禁止系统擦除，否则会闪黑。
            LRESULT(1)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        crate::video::WM_APP_NEW_FRAME => {
            if let Some(state) = state_from(hwnd) {
                state.store.clear_notify_pending();
            }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(state) = state_from(hwnd) {
                let now = Instant::now();
                let frames = state.store.decoded_frames.load(Ordering::Relaxed);
                let dt = now.duration_since(state.stats_instant).as_secs_f32();
                let mut stats_tick = false;
                if dt >= 0.5 {
                    state.stats_fps = frames.saturating_sub(state.stats_frames) as f32 / dt;
                    state.stats_frames = frames;
                    state.stats_instant = now;
                    stats_tick = true;
                }
                // 只有解码出新帧（或统计/面板/提示变化）才重绘，避免 60Hz 无效刷新叠加黑底闪烁。
                let latest = state.store.latest();
                let seq = latest.seq;
                let no_frame = latest.width == 0;
                let ui_tick = now.duration_since(state.ui_instant) >= std::time::Duration::from_millis(500);
                if ui_tick {
                    state.ui_instant = now;
                    // 若用户尚未在远控窗口手动覆盖帧率，自动同步显示被控端的真实目标帧率（例如 120/144/240 FPS）
                    if !state.user_overrode_fps {
                        let host_fps = state.shared.host_target_fps.load(Ordering::Relaxed);
                        if host_fps >= 15 {
                            if let Some((idx, _)) = FPS_OPTIONS
                                .iter()
                                .enumerate()
                                .min_by_key(|(_, &opt)| opt.abs_diff(host_fps))
                            {
                                state.fps_index = idx;
                            }
                        }
                    }
                }
                let notice_active = {
                    let (_, at) = &*state.shared.notice.lock().unwrap();
                    at.elapsed() < std::time::Duration::from_secs(3)
                };
                // 被控端光标形状/显隐变化时立即更新系统硬件光标（0 延迟、高刷跟手）。
                let cursor_seq = state.shared.cursor_seq.load(Ordering::Relaxed);
                if cursor_seq != state.last_cursor_seq {
                    state.last_cursor_seq = cursor_seq;
                    if !state.relative_mode
                        && !state.mouse_paused
                        && !state.show_panel
                        && state.hover.is_none()
                        && point_in_video(state, state.last_mouse.x, state.last_mouse.y)
                    {
                        apply_remote_os_cursor(state);
                    }
                }
                if seq != state.last_frame_seq
                    || stats_tick
                    || (ui_tick && (state.show_panel || notice_active || no_frame))
                {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = client.right.max(1);
            if let Some(state) = state_from(hwnd) {
                if !state.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    state.tracking_mouse = true;
                }
                state.last_mouse = POINT { x, y };
                let hit = hit_test(cw, x, y, state.show_panel, state.fullscreen);
                let over_hud = state.stats_overlay
                    && x >= state.hud_rect.left
                    && x < state.hud_rect.right
                    && y >= state.hud_rect.top
                    && y < state.hud_rect.bottom;
                if state.hover != hit || state.hud_ghost != over_hud {
                    state.hover = hit;
                    state.hud_ghost = over_hud;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                // 设置面板打开、已退出鼠标控制、标题栏内或鼠标悬停在工具条上时，不把移动传给被控端。
                if state.show_panel || state.mouse_paused || hit.is_some() || (!state.fullscreen && y < TITLEBAR_H) {
                    return LRESULT(0);
                }
                if state.relative_mode {
                    let dx = x - state.center.x;
                    let dy = y - state.center.y;
                    if dx != 0 || dy != 0 {
                        send_pointer(
                            state,
                            PointerAction::RelativeMove,
                            MouseButton::None,
                            dx as f32,
                            dy as f32,
                            0,
                        );
                        let mut pos = state.center;
                        let _ = ClientToScreen(hwnd, &mut pos);
                        let _ = SetCursorPos(pos.x, pos.y);
                    }
                } else if let Some((nx, ny)) = normalize(state, x, y) {
                    send_pointer(state, PointerAction::Move, MouseButton::None, nx, ny, 0);
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            if let Some(state) = state_from(hwnd) {
                state.tracking_mouse = false;
                if state.hover.is_some() || state.hud_ghost {
                    state.hover = None;
                    state.hud_ghost = false;
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            // 画面区域内直接使用 Windows 系统硬件光标并同步远端光标形状/显隐：
            // 零延迟、高刷跟手、静止画面也不会消失；同时被控端 compose_cursor=false，不会出现双鼠标。
            if (lparam.0 & 0xFFFF) == 1 {
                if let Some(state) = state_from(hwnd) {
                    let mut pt = state.last_mouse;
                    let mut screen_pt = POINT::default();
                    if GetCursorPos(&mut screen_pt).is_ok() && ScreenToClient(hwnd, &mut screen_pt).as_bool() {
                        pt = screen_pt;
                        state.last_mouse = pt;
                    }
                    if let Some(h) = state.hover {
                        if h != usize::MAX {
                            if let Ok(hand) = LoadCursorW(HINSTANCE::default(), IDC_HAND) {
                                let _ = SetCursor(hand);
                                return LRESULT(1);
                            }
                        }
                    }
                    if !state.relative_mode
                        && !state.mouse_paused
                        && !state.show_panel
                        && state.hover.is_none()
                        && point_in_video(state, pt.x, pt.y)
                    {
                        apply_remote_os_cursor(state);
                        return LRESULT(1);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = client.right.max(1);
            if let Some(state) = state_from(hwnd) {
                let hit = hit_test(cw, x, y, state.show_panel, state.fullscreen);
                if msg == WM_LBUTTONDOWN {
                    match hit {
                        Some(HIT_WIN_MIN) => {
                            let _ = ShowWindow(hwnd, SW_MINIMIZE);
                            return LRESULT(0);
                        }
                        Some(HIT_WIN_MAX) => {
                            if IsZoomed(hwnd).as_bool() {
                                let _ = ShowWindow(hwnd, SW_RESTORE);
                            } else {
                                let _ = ShowWindow(hwnd, SW_MAXIMIZE);
                            }
                            return LRESULT(0);
                        }
                        Some(HIT_WIN_CLOSE) => {
                            let _ = DestroyWindow(hwnd);
                            return LRESULT(0);
                        }
                        Some(HIT_DOCK_STATS) => {
                            state.stats_overlay = !state.stats_overlay;
                            let _ = InvalidateRect(hwnd, None, false);
                            return LRESULT(0);
                        }
                        Some(HIT_DOCK_FULL) => {
                            release_remote_held_keys(state);
                            toggle_fullscreen(hwnd, state);
                            return LRESULT(0);
                        }
                        Some(HIT_MOUSE_HINT) => {
                            release_remote_held_keys(state);
                            toggle_mouse_control(hwnd, state);
                            return LRESULT(0);
                        }
                        Some(HIT_DOCK_MENU) => {
                            state.show_panel = !state.show_panel;
                            if state.show_panel {
                                release_remote_held_keys(state);
                            }
                            state.hover = Some(HIT_DOCK_MENU);
                            let _ = InvalidateRect(hwnd, None, false);
                            return LRESULT(0);
                        }
                        Some(idx) if idx >= HIT_PANEL_BASE && idx < HIT_PANEL_BASE + PANEL_ACTIONS.len() => {
                            let action = PANEL_ACTIONS[idx - HIT_PANEL_BASE];
                            handle_panel_action(hwnd, state, action);
                            return LRESULT(0);
                        }
                        Some(_) => {
                            // 面板或浮条空白处，吞掉点击
                            return LRESULT(0);
                        }
                        None if state.show_panel => {
                            state.show_panel = false;
                            state.hover = None;
                            let _ = InvalidateRect(hwnd, None, false);
                            return LRESULT(0);
                        }
                        None => {}
                    }
                } else if hit.is_some() || state.show_panel || (!state.fullscreen && y < TITLEBAR_H) {
                    return LRESULT(0);
                }

                if state.mouse_paused {
                    return LRESULT(0);
                }

                let button = if msg == WM_LBUTTONDOWN {
                    MouseButton::Left
                } else if msg == WM_RBUTTONDOWN {
                    MouseButton::Right
                } else {
                    MouseButton::Middle
                };
                if state.relative_mode {
                    send_pointer(state, PointerAction::RelativeDown, button, 0.0, 0.0, 0);
                } else if let Some((nx, ny)) = normalize(state, x, y) {
                    send_pointer(state, PointerAction::Down, button, nx, ny, 0);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = client.right.max(1);
            if let Some(state) = state_from(hwnd) {
                if hit_test(cw, x, y, state.show_panel, state.fullscreen).is_some()
                    || state.show_panel
                    || state.mouse_paused
                    || (!state.fullscreen && y < TITLEBAR_H)
                {
                    return LRESULT(0);
                }
                let button = if msg == WM_LBUTTONUP {
                    MouseButton::Left
                } else if msg == WM_RBUTTONUP {
                    MouseButton::Right
                } else {
                    MouseButton::Middle
                };
                if state.relative_mode {
                    send_pointer(state, PointerAction::RelativeUp, button, 0.0, 0.0, 0);
                } else if let Some((nx, ny)) = normalize(state, x, y) {
                    send_pointer(state, PointerAction::Up, button, nx, ny, 0);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let mut point = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut point);
            let mut client = RECT::default();
            let _ = GetClientRect(hwnd, &mut client);
            let cw = client.right.max(1);
            if let Some(state) = state_from(hwnd) {
                state.last_mouse = point;
                if hit_test(cw, point.x, point.y, state.show_panel, state.fullscreen).is_some()
                    || state.show_panel
                    || state.mouse_paused
                    || (!state.fullscreen && point.y < TITLEBAR_H)
                {
                    return LRESULT(0);
                }
                // wheel_delta 必须按 WHEEL_DELTA(120) 的整数倍下发，被控端才会真正滚动。
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                if let Some((nx, ny)) = normalize(state, point.x, point.y) {
                    send_pointer(
                        state,
                        PointerAction::Wheel,
                        MouseButton::None,
                        nx,
                        ny,
                        delta,
                    );
                }
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let _ = ImmAssociateContext(hwnd.0 as isize, 0);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(state) = state_from(hwnd) {
                release_remote_held_keys(state);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            let raw_vk = (wparam.0 & 0xFFFF) as u16;
            let raw_scan = ((lparam.0 >> 16) & 0xFF) as u16;
            let is_extended = ((lparam.0 >> 24) & 1) != 0;
            let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;

            // 兜底：若本机 IME 仍强行吐出 VK_PROCESSKEY (0xE5)，按扫描码还原真实虚拟键码。
            let mut vk = if raw_vk == 0xE5 && raw_scan != 0 {
                MapVirtualKeyW(raw_scan as u32, MAPVK_VSC_TO_VK_EX) as u16
            } else {
                raw_vk
            };
            if vk == 0 || vk == 0xE5 {
                return LRESULT(0);
            }
            // 区分左右 Shift / Ctrl / Alt，让被控端热键和游戏按键行为完全一致。
            vk = match vk {
                0x10 => {
                    let mapped = MapVirtualKeyW(raw_scan as u32, MAPVK_VSC_TO_VK_EX) as u16;
                    if mapped != 0 { mapped } else { 0xA0 }
                }
                0x11 => if is_extended { 0xA3 } else { 0xA2 },
                0x12 => if is_extended { 0xA5 } else { 0xA4 },
                _ => vk,
            };
            let scan = if raw_scan != 0 {
                raw_scan
            } else {
                MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16
            };

            if is_down {
                // Ctrl + Alt + M：退出/恢复鼠标控制；F11：全屏切换；全屏下 ESC 退出全屏；F8：相对鼠标模式
                if let Some(state) = state_from(hwnd) {
                    let ctrl_held = state
                        .held_keys
                        .iter()
                        .any(|(k, _, _)| matches!(*k, 0x11 | 0xA2 | 0xA3))
                        || (GetAsyncKeyState(0x11) as u16 & 0x8000) != 0;
                    let alt_held = state
                        .held_keys
                        .iter()
                        .any(|(k, _, _)| matches!(*k, 0x12 | 0xA4 | 0xA5))
                        || (GetAsyncKeyState(0x12) as u16 & 0x8000) != 0;
                    if vk == 0x4D && ctrl_held && alt_held {
                        release_remote_held_keys(state);
                        toggle_mouse_control(hwnd, state);
                        return LRESULT(0);
                    }
                }
                if vk == 0x7A {
                    if let Some(state) = state_from(hwnd) {
                        toggle_fullscreen(hwnd, state);
                    }
                    return LRESULT(0);
                }
                if vk == 0x1B {
                    if let Some(state) = state_from(hwnd) {
                        if state.fullscreen {
                            toggle_fullscreen(hwnd, state);
                            return LRESULT(0);
                        }
                    }
                }
                if vk == 0x77 {
                    if let Some(state) = state_from(hwnd) {
                        toggle_relative(hwnd, state);
                    }
                    return LRESULT(0);
                }
            }
            if let Some(state) = state_from(hwnd) {
                if is_down {
                    if !state.held_keys.iter().any(|(k, _, _)| *k == vk) {
                        state.held_keys.push((vk, scan, is_extended));
                    }
                } else {
                    state.held_keys.retain(|(k, _, _)| *k != vk);
                }
                // PC 端逐个转发物理修饰键的按下/抬起，modifiers_mask 必须为 0，
                // 否则被控端 inject_key 会在主键抬起时错误地把仍按住的 Ctrl/Shift/Alt 一起抬起。
                let _ = state.input_tx.send(InputEvent::Key(BinaryKeyFrame {
                    is_down,
                    is_extended,
                    modifiers_mask: 0,
                    vk_code: vk,
                    scan_code: scan,
                }));
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn point_in_video(state: &GuiState, x: i32, y: i32) -> bool {
    let r = state.video_rect;
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn normalize(state: &GuiState, x: i32, y: i32) -> Option<(f32, f32)> {
    let rect = state.video_rect;
    let w = (rect.right - rect.left).max(1);
    let h = (rect.bottom - rect.top).max(1);
    if x < rect.left || x >= rect.right || y < rect.top || y >= rect.bottom {
        return None;
    }
    Some(((x - rect.left) as f32 / w as f32, (y - rect.top) as f32 / h as f32))
}

fn send_pointer(
    state: &mut GuiState,
    action: PointerAction,
    button: MouseButton,
    x: f32,
    y: f32,
    wheel: i16,
) {
    state.seq = state.seq.wrapping_add(1);
    let _ = state.input_tx.send(InputEvent::Pointer(PointerFrame {
        action,
        button,
        monitor_index: 0,
        norm_x: x,
        norm_y: y,
        wheel_delta: wheel,
        client_seq: state.seq,
    }));
}

fn win_min_rect(cw: i32) -> RECT {
    RECT {
        left: cw - WIN_BTNS_TOTAL_W,
        top: 0,
        right: cw - WIN_BTN_W * 2,
        bottom: TITLEBAR_H - 1,
    }
}

fn win_max_rect(cw: i32) -> RECT {
    RECT {
        left: cw - WIN_BTN_W * 2,
        top: 0,
        right: cw - WIN_BTN_W,
        bottom: TITLEBAR_H - 1,
    }
}

fn win_close_rect(cw: i32) -> RECT {
    RECT {
        left: cw - WIN_BTN_W,
        top: 0,
        right: cw,
        bottom: TITLEBAR_H - 1,
    }
}

fn dock_rect(cw: i32, fullscreen: bool) -> RECT {
    if fullscreen {
        let left = ((cw - DOCK_W) / 2).max(12);
        RECT {
            left,
            top: DOCK_TOP_FS,
            right: left + DOCK_W,
            bottom: DOCK_TOP_FS + DOCK_H_FS,
        }
    } else {
        // 窗口模式：直接置于三大金刚键（— □ ×）左侧，居中垂直对齐于标题栏内
        let right = (cw - WIN_BTNS_TOTAL_W - 10).max(DOCK_W + 12);
        let top = (TITLEBAR_H - DOCK_H_TB) / 2;
        RECT {
            left: right - DOCK_W,
            top,
            right,
            bottom: top + DOCK_H_TB,
        }
    }
}

fn dock_stats_rect(cw: i32, fullscreen: bool) -> RECT {
    let d = dock_rect(cw, fullscreen);
    RECT {
        left: d.left + 2,
        top: d.top + 2,
        right: d.left + DOCK_W_STATS - 1,
        bottom: d.bottom - 2,
    }
}

fn dock_full_rect(cw: i32, fullscreen: bool) -> RECT {
    let d = dock_rect(cw, fullscreen);
    RECT {
        left: d.left + DOCK_W_STATS + 1,
        top: d.top + 2,
        right: d.left + DOCK_W_STATS + DOCK_W_FULL - 1,
        bottom: d.bottom - 2,
    }
}

fn mouse_hint_rect(cw: i32, fullscreen: bool) -> Option<RECT> {
    if fullscreen || cw < 760 {
        return None;
    }
    let d = dock_rect(cw, false);
    let right = d.left - 8;
    let left = right - MOUSE_HINT_W;
    if left < 220 {
        return None;
    }
    Some(RECT {
        left,
        top: d.top + 1,
        right,
        bottom: d.bottom - 1,
    })
}

fn dock_menu_rect(cw: i32, fullscreen: bool) -> RECT {
    let d = dock_rect(cw, fullscreen);
    RECT {
        left: d.left + DOCK_W_STATS + DOCK_W_FULL + 1,
        top: d.top + 2,
        right: d.right - 2,
        bottom: d.bottom - 2,
    }
}

fn panel_group_gaps_before(index: usize) -> i32 {
    // 分组间隔：0..6 画质与显示 | 6..12 操控与开关 | 12..15 快捷操作 | 15 断开连接
    let mut gaps = 0;
    if index >= 6 {
        gaps += 1;
    }
    if index >= 12 {
        gaps += 1;
    }
    if index >= 15 {
        gaps += 1;
    }
    gaps * GROUP_GAP
}

fn panel_rect(cw: i32, fullscreen: bool) -> RECT {
    let dock = dock_rect(cw, fullscreen);
    let left = if fullscreen {
        ((cw - PANEL_W) / 2).max(12)
    } else {
        (dock.right - PANEL_W).clamp(12, (cw - PANEL_W - 12).max(12))
    };
    let top = if fullscreen {
        dock.bottom + 8
    } else {
        TITLEBAR_H + 6
    };
    let total_h = PANEL_PAD * 2
        + ITEM_H * PANEL_ACTIONS.len() as i32
        + panel_group_gaps_before(PANEL_ACTIONS.len() - 1)
        + 4;
    RECT {
        left,
        top,
        right: left + PANEL_W,
        bottom: top + total_h,
    }
}

fn item_rect(cw: i32, index: usize, fullscreen: bool) -> RECT {
    let panel = panel_rect(cw, fullscreen);
    let y = panel.top + PANEL_PAD + index as i32 * ITEM_H + panel_group_gaps_before(index);
    let h = if index == PANEL_ACTIONS.len() - 1 {
        ITEM_H + 2
    } else {
        ITEM_H
    };
    RECT {
        left: panel.left + PANEL_PAD,
        top: y,
        right: panel.right - PANEL_PAD,
        bottom: y + h,
    }
}

/// 返回命中区域：0=状态胶囊，1=全屏按钮，2=菜单按钮，3=最小化，4=最大化，5=关闭，10..=面板条目。
fn hit_test(cw: i32, x: i32, y: i32, panel_open: bool, fullscreen: bool) -> Option<usize> {
    let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if !fullscreen {
        if inside(&win_close_rect(cw)) {
            return Some(HIT_WIN_CLOSE);
        }
        if inside(&win_max_rect(cw)) {
            return Some(HIT_WIN_MAX);
        }
        if inside(&win_min_rect(cw)) {
            return Some(HIT_WIN_MIN);
        }
    }
    if inside(&dock_stats_rect(cw, fullscreen)) {
        return Some(HIT_DOCK_STATS);
    }
    if inside(&dock_full_rect(cw, fullscreen)) {
        return Some(HIT_DOCK_FULL);
    }
    if inside(&dock_menu_rect(cw, fullscreen)) {
        return Some(HIT_DOCK_MENU);
    }
    if let Some(hr) = mouse_hint_rect(cw, fullscreen) {
        if inside(&hr) {
            return Some(HIT_MOUSE_HINT);
        }
    }
    if inside(&dock_rect(cw, fullscreen)) {
        return Some(usize::MAX);
    }
    if panel_open {
        for i in 0..PANEL_ACTIONS.len() {
            if inside(&item_rect(cw, i, fullscreen)) {
                return Some(HIT_PANEL_BASE + i);
            }
        }
        // 面板本体（含内边距）也视为 UI 热区，避免误触远端。
        if inside(&panel_rect(cw, fullscreen)) {
            return Some(usize::MAX);
        }
    }
    None
}

fn handle_panel_action(hwnd: HWND, state: &mut GuiState, action: PanelAction) {
    match action {
        PanelAction::Resolution => {
            state.resolution_index = (state.resolution_index + 1) % RESOLUTIONS.len();
            apply_video_profile(state, false, false);
        }
        PanelAction::HostResolution => {
            state.host_resolution_index = (state.host_resolution_index + 1) % HOST_RESOLUTIONS.len();
            let (_, dw, dh) = HOST_RESOLUTIONS[state.host_resolution_index];
            if dw == 0 || dh == 0 {
                apply_video_profile(state, false, true);
            } else {
                // 切换被控电脑本身分辨率时，同步把观看分辨率对齐到同等清晰度，用户随后也可单独调低观看分辨率
                if let Some(pos) = RESOLUTIONS.iter().position(|(_, rw, rh)| *rw == dw && *rh == dh) {
                    state.resolution_index = pos;
                }
                apply_video_profile(state, true, false);
            }
        }
        PanelAction::Fps => {
            state.user_overrode_fps = true;
            state.fps_index = (state.fps_index + 1) % FPS_OPTIONS.len();
            apply_video_profile(state, false, false);
        }
        PanelAction::Monitor => {
            let monitors = state.shared.monitors.lock().unwrap().clone();
            if monitors.len() > 1 {
                let active = state.shared.active_monitor.load(Ordering::Relaxed);
                let pos = monitors.iter().position(|m| m.index == active).unwrap_or(0);
                let next = &monitors[(pos + 1) % monitors.len()];
                state
                    .shared
                    .active_monitor
                    .store(next.index, Ordering::Relaxed);
                let _ = state.cmd_tx.send(GuiCommand::SwitchMonitor(next.index));
                state
                    .shared
                    .push_notice(format!("已切换到「{}」", next.name));
            } else {
                state.shared.push_notice("被控端只有一块显示器");
            }
        }
        PanelAction::Scale => {
            state.scale_mode = state.scale_mode.next();
        }
        PanelAction::DecodeGpu => {
            if !state.decode_choices.is_empty() {
                state.decode_choice_idx =
                    (state.decode_choice_idx + 1) % state.decode_choices.len();
                let choice = state.decode_choices[state.decode_choice_idx].clone();
                state.store.set_decode_pref(&choice.key);
                let _ = state.cmd_tx.send(GuiCommand::RequestKeyframe);
                state
                    .shared
                    .push_notice(format!("解码显卡已切换：{}", choice.full_name));
            }
        }
        PanelAction::Fullscreen => {
            toggle_fullscreen(hwnd, state);
        }
        PanelAction::MouseControl => {
            toggle_mouse_control(hwnd, state);
        }
        PanelAction::Relative => {
            toggle_relative(hwnd, state);
        }
        PanelAction::Stats => {
            state.stats_overlay = !state.stats_overlay;
        }
        PanelAction::Mute => {
            if let Some(flag) = state.audio_mute.as_ref() {
                let muted = flag.load(Ordering::Relaxed);
                flag.store(!muted, Ordering::Relaxed);
            }
        }
        PanelAction::Clipboard => {
            let enabled = state.shared.clipboard_enabled.load(Ordering::Relaxed);
            state
                .shared
                .clipboard_enabled
                .store(!enabled, Ordering::Relaxed);
            state.shared.push_notice(if enabled {
                "已关闭剪贴板同步"
            } else {
                "已开启剪贴板同步"
            });
        }
        PanelAction::Screenshot => {
            let frame = state.store.latest();
            match save_screenshot(&frame) {
                Ok(path) => state.shared.push_notice(format!("截图已保存：{path}")),
                Err(err) => state.shared.push_notice(format!("截图失败：{err}")),
            }
        }
        PanelAction::LockScreen => {
            let _ = state.cmd_tx.send(GuiCommand::Shortcut("WIN_L"));
            state.shared.push_notice("已发送锁屏指令");
        }
        PanelAction::TaskManager => {
            let _ = state.cmd_tx.send(GuiCommand::Shortcut("TASK_MGR"));
            state.shared.push_notice("已发送任务管理器指令");
        }
        PanelAction::Disconnect => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        }
    }
    unsafe {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// 把当前分辨率/帧率选择下发给被控端：
/// - `apply_host_mode = false`：只调整远控观看串流分辨率，不改变被控电脑本身的桌面分辨率；
/// - `apply_host_mode = true`：同步切换被控电脑本身的显示器分辨率（`HOST_RESOLUTIONS`）；
/// - `restore_host_mode = true`：恢复被控电脑在远控前的原始分辨率。
fn apply_video_profile(state: &mut GuiState, apply_host_mode: bool, restore_host_mode: bool) {
    let (stream_label, stream_w, stream_h) = RESOLUTIONS[state.resolution_index];
    let (host_label, host_w, host_h) = HOST_RESOLUTIONS[state.host_resolution_index];
    let fps = FPS_OPTIONS[state.fps_index];
    let kbps = bitrate_for(stream_w, stream_h, fps);
    let _ = state.cmd_tx.send(GuiCommand::StreamConfig {
        max_width: stream_w,
        max_height: stream_h,
        target_fps: fps,
        max_bitrate_kbps: kbps,
        apply_display_mode: apply_host_mode && host_w > 0 && host_h > 0,
        display_width: if apply_host_mode && host_w > 0 { Some(host_w) } else { None },
        display_height: if apply_host_mode && host_h > 0 { Some(host_h) } else { None },
        restore_display_mode: restore_host_mode,
    });
    if restore_host_mode {
        state
            .shared
            .push_notice("正在恢复被控电脑原有分辨率");
    } else if apply_host_mode && host_w > 0 && host_h > 0 {
        state
            .shared
            .push_notice(format!("被控电脑分辨率切换为 {host_label} @ {fps} FPS"));
    } else {
        state
            .shared
            .push_notice(format!("观看分辨率已设为 {stream_label} @ {fps} FPS"));
    }
}

/// 把当前帧保存为 32bpp BMP（无需额外图像编码依赖）。
fn save_screenshot(frame: &crate::video::Frame) -> Result<String, String> {
    if frame.width <= 0 || frame.height <= 0 || frame.bgra.is_empty() {
        return Err("当前还没有画面".to_string());
    }
    let dir = std::env::var("USERPROFILE")
        .map(std::path::PathBuf::from)
        .map(|p| p.join("Pictures").join("BlinkDesk"))
        .map_err(|_| "无法定位用户目录".to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = dir.join(format!("shot_{stamp}.bmp"));

    let width = frame.width as u32;
    let height = frame.height as u32;
    let row_bytes = width * 4;
    let image_size = row_bytes * height;
    let file_size = 14 + 40 + image_size;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(file_size).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&image_size.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&2835i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // BMP 行序自下而上
    for y in (0..height as usize).rev() {
        let start = y * width as usize * 4;
        out.extend_from_slice(&frame.bgra[start..start + row_bytes as usize]);
    }

    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}

fn toggle_mouse_control(hwnd: HWND, state: &mut GuiState) {
    unsafe {
        if state.relative_mode {
            state.relative_mode = false;
            state.mouse_paused = true;
            let _ = ShowCursor(true);
            if let Ok(arrow) = LoadCursorW(HINSTANCE::default(), IDC_ARROW) {
                let _ = SetCursor(arrow);
            }
            state
                .shared
                .push_notice("已退出鼠标控制（再按 Ctrl+Alt+M 恢复）");
        } else {
            state.mouse_paused = !state.mouse_paused;
            if state.mouse_paused {
                if let Ok(arrow) = LoadCursorW(HINSTANCE::default(), IDC_ARROW) {
                    let _ = SetCursor(arrow);
                }
                state
                    .shared
                    .push_notice("已退出鼠标控制（再按 Ctrl+Alt+M 恢复）");
            } else {
                state.shared.push_notice("已恢复鼠标控制");
            }
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn toggle_relative(hwnd: HWND, state: &mut GuiState) {
    unsafe {
        state.relative_mode = !state.relative_mode;
        if state.relative_mode {
            state.mouse_paused = false;
            let _ = ShowCursor(false);
            let mut rect = RECT::default();
            let _ = GetClientRect(hwnd, &mut rect);
            state.center = POINT {
                x: (rect.right - rect.left) / 2,
                y: (rect.bottom - rect.top) / 2,
            };
            let mut pos = state.center;
            let _ = ClientToScreen(hwnd, &mut pos);
            let _ = SetCursorPos(pos.x, pos.y);
            state
                .shared
                .push_notice("已开启相对鼠标锁定（按 F8 退出锁鼠，按 Ctrl+Alt+M 退出控鼠）");
        } else {
            let _ = ShowCursor(true);
            state.shared.push_notice("已退出相对鼠标锁定");
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn toggle_fullscreen(hwnd: HWND, state: &mut GuiState) {
    unsafe {
        if !state.fullscreen {
            state.saved_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let _ = GetWindowRect(hwnd, &mut state.saved_rect);
            SetWindowLongPtrW(
                hwnd,
                GWL_STYLE,
                (WS_POPUP.0 | WS_VISIBLE.0) as isize,
            );
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut width = 1280;
            let mut height = 800;
            let mut left = 0;
            let mut top = 0;
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                left = info.rcMonitor.left;
                top = info.rcMonitor.top;
                width = info.rcMonitor.right - info.rcMonitor.left;
                height = info.rcMonitor.bottom - info.rcMonitor.top;
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                left,
                top,
                width,
                height,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
            state.fullscreen = true;
        } else {
            SetWindowLongPtrW(hwnd, GWL_STYLE, state.saved_style);
            let r = state.saved_rect;
            let _ = SetWindowPos(
                hwnd,
                HWND_NOTOPMOST,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
            state.fullscreen = false;
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

/// 确保 32 位 DIB 后台缓冲与客户区尺寸一致；尺寸变化时重建。
unsafe fn ensure_back_buffer(state: &mut GuiState, hdc: HDC, w: i32, h: i32) {
    if !state.mem_dc.is_invalid() && !state.mem_bits.is_null() && state.mem_w == w && state.mem_h == h {
        return;
    }
    if state.mem_dc.is_invalid() {
        state.mem_dc = CreateCompatibleDC(hdc);
    }
    if !state.mem_dc.is_invalid() && !state.mem_bitmap.is_invalid() {
        let _ = SelectObject(state.mem_dc, state.mem_old_bitmap);
        let _ = DeleteObject(state.mem_bitmap);
        state.mem_bitmap = HBITMAP::default();
        state.mem_bits = std::ptr::null_mut();
    }
    if !state.mem_dc.is_invalid() {
        let rw = w.max(1);
        let rh = h.max(1);
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: rw,
                biHeight: -rh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        if let Ok(bmp) = CreateDIBSection(state.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            if !bmp.is_invalid() && !bits.is_null() {
                state.mem_bitmap = bmp;
                state.mem_bits = bits as *mut u32;
                state.mem_old_bitmap = SelectObject(state.mem_dc, state.mem_bitmap);
                state.mem_w = rw;
                state.mem_h = rh;
                return;
            }
        }
    }
    state.mem_w = 0;
    state.mem_h = 0;
    state.mem_bits = std::ptr::null_mut();
}

#[inline]
fn colorref_to_rgb(c: u32) -> (f32, f32, f32) {
    ((c & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, ((c >> 16) & 0xFF) as f32)
}

#[inline]
fn blend_px(dst: &mut u32, sr: f32, sg: f32, sb: f32, a: f32) {
    if a >= 0.998 {
        let r = sr.clamp(0.0, 255.0) as u32;
        let g = sg.clamp(0.0, 255.0) as u32;
        let b = sb.clamp(0.0, 255.0) as u32;
        *dst = 0xFF00_0000 | (r << 16) | (g << 8) | b;
        return;
    }
    if a <= 0.002 {
        return;
    }
    let d = *dst;
    let dr = ((d >> 16) & 0xFF) as f32;
    let dg = ((d >> 8) & 0xFF) as f32;
    let db = (d & 0xFF) as f32;
    let inv = 1.0 - a;
    let r = (sr * a + dr * inv + 0.5).clamp(0.0, 255.0) as u32;
    let g = (sg * a + dg * inv + 0.5).clamp(0.0, 255.0) as u32;
    let b = (sb * a + db * inv + 0.5).clamp(0.0, 255.0) as u32;
    *dst = 0xFF00_0000 | (r << 16) | (g << 8) | b;
}

/// SDF 亚像素抗锯齿毛玻璃圆角卡片/胶囊（带柔和投影与平滑 1px 冰蓝描边）
unsafe fn aa_glass_round_rect(
    state: &GuiState,
    rect: &RECT,
    radius: f32,
    fill: u32,
    border: Option<u32>,
    opacity: f32,
    soft_shadow: bool,
) {
    if state.mem_bits.is_null() || state.mem_w <= 0 || state.mem_h <= 0 {
        return;
    }
    let _ = GdiFlush();
    let w = state.mem_w;
    let h = state.mem_h;
    let buf = std::slice::from_raw_parts_mut(state.mem_bits, (w * h) as usize);

    let x0 = rect.left as f32;
    let y0 = rect.top as f32;
    let x1 = rect.right as f32;
    let y1 = rect.bottom as f32;
    let hx = (x1 - x0).max(1.0) * 0.5;
    let hy = (y1 - y0).max(1.0) * 0.5;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let rad = radius.min(hx).min(hy).max(0.0);

    let (fr, fg, fb) = colorref_to_rgb(fill);
    let (br, bg, bb) = border.map(colorref_to_rgb).unwrap_or((fr, fg, fb));
    let has_border = border.is_some();

    let pad = if soft_shadow { 6 } else { 1 };
    let px_min = (rect.left - pad).max(0);
    let px_max = (rect.right + pad).min(w);
    let py_min = (rect.top - pad).max(0);
    let py_max = (rect.bottom + pad + 2).min(h);

    for py in py_min..py_max {
        let row_off = (py * w) as usize;
        let pyf = py as f32 + 0.5;
        let qy = (pyf - cy).abs() - (hy - rad);
        let qy_pos = qy.max(0.0);
        let qy_s = (pyf - (cy + 2.0)).abs() - (hy - rad);
        let qy_s_pos = qy_s.max(0.0);

        for px in px_min..px_max {
            let pxf = px as f32 + 0.5;
            let qx = (pxf - cx).abs() - (hx - rad);
            let d = qx.max(0.0).hypot(qy_pos) + qx.max(qy).min(0.0) - rad;

            if soft_shadow && d > -0.5 {
                let ds = qx.max(0.0).hypot(qy_s_pos) + qx.max(qy_s).min(0.0) - rad;
                if ds > -1.0 && ds < 6.0 {
                    let s = ((6.0 - ds) / 6.0).clamp(0.0, 1.0);
                    let sa = s * s * 0.11;
                    // 淡靛蓝柔和投影（不用纯黑）
                    blend_px(&mut buf[row_off + px as usize], 28.0, 56.0, 102.0, sa);
                }
            }

            let outer_a = (0.5 - d).clamp(0.0, 1.0);
            if outer_a <= 0.002 {
                continue;
            }
            if !has_border {
                blend_px(&mut buf[row_off + px as usize], fr, fg, fb, outer_a * opacity);
            } else {
                let inner_a = (0.5 - (d + 1.0)).clamp(0.0, 1.0);
                let t = (inner_a / outer_a).clamp(0.0, 1.0);
                let sr = br + (fr - br) * t;
                let sg = bg + (fg - bg) * t;
                let sb = bb + (fb - bb) * t;
                let eff_a = outer_a * (opacity + (1.0 - opacity) * (1.0 - t));
                blend_px(&mut buf[row_off + px as usize], sr, sg, sb, eff_a);
            }
        }
    }
}

/// SDF 亚像素抗锯齿圆点
unsafe fn aa_dot(state: &GuiState, cx: f32, cy: f32, r: f32, color: u32) {
    if state.mem_bits.is_null() || state.mem_w <= 0 || state.mem_h <= 0 {
        return;
    }
    let _ = GdiFlush();
    let w = state.mem_w;
    let h = state.mem_h;
    let buf = std::slice::from_raw_parts_mut(state.mem_bits, (w * h) as usize);
    let (sr, sg, sb) = colorref_to_rgb(color);
    let px_min = ((cx - r - 1.5).floor() as i32).max(0);
    let px_max = ((cx + r + 1.5).ceil() as i32).min(w);
    let py_min = ((cy - r - 1.5).floor() as i32).max(0);
    let py_max = ((cy + r + 1.5).ceil() as i32).min(h);
    for py in py_min..py_max {
        let row_off = (py * w) as usize;
        let dy = py as f32 + 0.5 - cy;
        for px in px_min..px_max {
            let dx = px as f32 + 0.5 - cx;
            let a = (0.5 - (dx.hypot(dy) - r)).clamp(0.0, 1.0);
            if a > 0.002 {
                blend_px(&mut buf[row_off + px as usize], sr, sg, sb, a);
            }
        }
    }
}

/// 绘制半透明细分割线/填充矩形
unsafe fn aa_line_rect(state: &GuiState, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, alpha: f32) {
    if state.mem_bits.is_null() || state.mem_w <= 0 || state.mem_h <= 0 {
        return;
    }
    let _ = GdiFlush();
    let w = state.mem_w;
    let h = state.mem_h;
    let buf = std::slice::from_raw_parts_mut(state.mem_bits, (w * h) as usize);
    let (sr, sg, sb) = colorref_to_rgb(color);
    let xa = x0.max(0);
    let xb = x1.min(w);
    let ya = y0.max(0);
    let yb = y1.min(h);
    for py in ya..yb {
        let row_off = (py * w) as usize;
        for px in xa..xb {
            blend_px(&mut buf[row_off + px as usize], sr, sg, sb, alpha);
        }
    }
}

/// SDF 亚像素抗锯齿线段（用于绘制清晰的关闭 × 符号）
unsafe fn aa_segment(state: &GuiState, x0: f32, y0: f32, x1: f32, y1: f32, half_w: f32, color: u32) {
    if state.mem_bits.is_null() || state.mem_w <= 0 || state.mem_h <= 0 {
        return;
    }
    let _ = GdiFlush();
    let w = state.mem_w;
    let h = state.mem_h;
    let buf = std::slice::from_raw_parts_mut(state.mem_bits, (w * h) as usize);
    let (sr, sg, sb) = colorref_to_rgb(color);
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = (dx * dx + dy * dy).max(1e-6);
    let px_min = ((x0.min(x1) - half_w - 1.5).floor() as i32).max(0);
    let px_max = ((x0.max(x1) + half_w + 1.5).ceil() as i32).min(w);
    let py_min = ((y0.min(y1) - half_w - 1.5).floor() as i32).max(0);
    let py_max = ((y0.max(y1) + half_w + 1.5).ceil() as i32).min(h);
    for py in py_min..py_max {
        let row_off = (py * w) as usize;
        let pyf = py as f32 + 0.5;
        for px in px_min..px_max {
            let pxf = px as f32 + 0.5;
            let t = (((pxf - x0) * dx + (pyf - y0) * dy) / len2).clamp(0.0, 1.0);
            let proj_x = x0 + t * dx;
            let proj_y = y0 + t * dy;
            let dist = (pxf - proj_x).hypot(pyf - proj_y) - half_w;
            let a = (0.5 - dist).clamp(0.0, 1.0);
            if a > 0.002 {
                blend_px(&mut buf[row_off + px as usize], sr, sg, sb, a);
            }
        }
    }
}

/// 绘制窗口三大金刚键（最小化 —、最大化/还原 □、关闭 ×）
unsafe fn paint_window_caption_buttons(hwnd: HWND, state: &GuiState, cw: i32) {
    let r_min = win_min_rect(cw);
    let r_max = win_max_rect(cw);
    let r_cls = win_close_rect(cw);

    // 最小化
    if state.hover == Some(HIT_WIN_MIN) {
        aa_line_rect(state, r_min.left, r_min.top, r_min.right, r_min.bottom, COL_UI_SURFACE_2, 1.0);
    }
    let mcx = (r_min.left + r_min.right) / 2;
    let mcy = (r_min.top + r_min.bottom) / 2;
    aa_line_rect(state, mcx - 5, mcy, mcx + 5, mcy + 1, COL_UI_TEXT, 0.9);

    // 最大化 / 还原
    if state.hover == Some(HIT_WIN_MAX) {
        aa_line_rect(state, r_max.left, r_max.top, r_max.right, r_max.bottom, COL_UI_SURFACE_2, 1.0);
    }
    let xcx = (r_max.left + r_max.right) / 2;
    let xcy = (r_max.top + r_max.bottom) / 2;
    if IsZoomed(hwnd).as_bool() {
        // 还原双框
        aa_line_rect(state, xcx - 3, xcy - 5, xcx + 5, xcy - 4, COL_UI_TEXT, 0.85);
        aa_line_rect(state, xcx + 4, xcy - 5, xcx + 5, xcy + 3, COL_UI_TEXT, 0.85);
        aa_line_rect(state, xcx - 5, xcy - 3, xcx + 3, xcy - 2, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx - 5, xcy + 4, xcx + 3, xcy + 5, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx - 5, xcy - 3, xcx - 4, xcy + 5, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx + 2, xcy - 3, xcx + 3, xcy + 5, COL_UI_TEXT, 0.9);
    } else {
        // 最大化单框
        aa_line_rect(state, xcx - 5, xcy - 5, xcx + 5, xcy - 4, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx - 5, xcy + 4, xcx + 5, xcy + 5, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx - 5, xcy - 5, xcx - 4, xcy + 5, COL_UI_TEXT, 0.9);
        aa_line_rect(state, xcx + 4, xcy - 5, xcx + 5, xcy + 5, COL_UI_TEXT, 0.9);
    }

    // 关闭（悬停时 Windows 标准红底白叉）
    let cls_hover = state.hover == Some(HIT_WIN_CLOSE);
    if cls_hover {
        aa_line_rect(state, r_cls.left, r_cls.top, r_cls.right, r_cls.bottom, COL_CLOSE_HOVER, 1.0);
    }
    let ccx = (r_cls.left + r_cls.right) as f32 * 0.5;
    let ccy = (r_cls.top + r_cls.bottom) as f32 * 0.5;
    let cross_col = if cls_hover { 0x00FFFFFF } else { COL_UI_TEXT };
    aa_segment(state, ccx - 4.5, ccy - 4.5, ccx + 4.5, ccy + 4.5, 0.62, cross_col);
    aa_segment(state, ccx + 4.5, ccy - 4.5, ccx - 4.5, ccy + 4.5, 0.62, cross_col);
}

unsafe fn apply_remote_os_cursor(state: &GuiState) {
    let cursor = *state.shared.cursor.lock().unwrap();
    if let Some(c) = cursor {
        if !c.visible {
            let _ = SetCursor(HCURSOR::default());
            return;
        }
    }
    let kind = cursor.map(|c| c.kind).unwrap_or(0);
    let id = match kind {
        1 => IDC_IBEAM,
        2 => IDC_WAIT,
        3 => IDC_CROSS,
        4 => IDC_UPARROW,
        5 => IDC_SIZENWSE,
        6 => IDC_SIZENESW,
        7 => IDC_SIZEWE,
        8 => IDC_SIZENS,
        9 => IDC_SIZEALL,
        10 => IDC_NO,
        11 => IDC_HAND,
        _ => IDC_ARROW,
    };
    if let Ok(cur) = LoadCursorW(HINSTANCE::default(), id) {
        let _ = SetCursor(cur);
    }
}

unsafe fn measure_text_w(hdc: HDC, font: HFONT, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let old = SelectObject(hdc, font);
    let wide: Vec<u16> = text.encode_utf16().collect();
    let mut sz = SIZE::default();
    let _ = GetTextExtentPoint32W(hdc, &wide, &mut sz);
    SelectObject(hdc, old);
    sz.cx
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    rect: RECT,
    color: u32,
    format: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let old = SelectObject(hdc, font);
    let _ = SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(color));
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let mut r = rect;
    let _ = DrawTextW(hdc, &mut wide, &mut r, format);
    SelectObject(hdc, old);
}

fn panel_value(state: &GuiState, action: PanelAction) -> String {
    match action {
        PanelAction::Resolution => RESOLUTIONS[state.resolution_index].0.to_string(),
        PanelAction::HostResolution => HOST_RESOLUTIONS[state.host_resolution_index].0.to_string(),
        PanelAction::Fps => format!("{} FPS", FPS_OPTIONS[state.fps_index]),
        PanelAction::Monitor => {
            let monitors = state.shared.monitors.lock().unwrap();
            let active = state.shared.active_monitor.load(Ordering::Relaxed);
            let label_of = |m: &MonitorInfo| -> String {
                if m.is_virtual {
                    format!("虚拟屏 {}", m.index + 1)
                } else if m.name.is_empty() || m.name.starts_with("\\\\.\\") {
                    format!("显示器 {}", m.index + 1)
                } else {
                    m.name.clone()
                }
            };
            if monitors.len() > 1 {
                monitors
                    .iter()
                    .find(|m| m.index == active)
                    .map(label_of)
                    .unwrap_or_else(|| format!("显示器 {}", active + 1))
            } else if monitors.len() == 1 {
                label_of(&monitors[0])
            } else {
                "1 台".to_string()
            }
        }
        PanelAction::Scale => state.scale_mode.label().to_string(),
        PanelAction::DecodeGpu => state
            .decode_choices
            .get(state.decode_choice_idx)
            .map(|c| c.label.clone())
            .unwrap_or_else(|| "自动优先".to_string()),
        PanelAction::Fullscreen => {
            if state.fullscreen { "开".into() } else { "关".into() }
        }
        PanelAction::MouseControl => {
            if state.mouse_paused { "已退出".into() } else { "控制中".into() }
        }
        PanelAction::Relative => {
            if state.relative_mode { "开".into() } else { "关".into() }
        }
        PanelAction::Stats => {
            if state.stats_overlay { "开".into() } else { "关".into() }
        }
        PanelAction::Mute => match state.audio_mute.as_ref() {
            Some(flag) => {
                if flag.load(Ordering::Relaxed) { "已静音".into() } else { "关".into() }
            }
            None => "不可用".into(),
        },
        PanelAction::Clipboard => {
            if state.shared.clipboard_enabled.load(Ordering::Relaxed) {
                "开".into()
            } else {
                "关".into()
            }
        }
        PanelAction::Screenshot | PanelAction::LockScreen | PanelAction::TaskManager => {
            "执行".to_string()
        }
        PanelAction::Disconnect => String::new(),
    }
}

fn panel_label(action: PanelAction) -> &'static str {
    match action {
        PanelAction::Resolution => "观看分辨率",
        PanelAction::HostResolution => "被控端分辨率",
        PanelAction::Fps => "帧率",
        PanelAction::Monitor => "显示器",
        PanelAction::Scale => "画面缩放",
        PanelAction::DecodeGpu => "解码显卡",
        PanelAction::Fullscreen => "全屏显示 (F11)",
        PanelAction::MouseControl => "鼠标控制 (Ctrl+Alt+M)",
        PanelAction::Relative => "相对鼠标 (F8)",
        PanelAction::Stats => "连接信息",
        PanelAction::Mute => "静音",
        PanelAction::Clipboard => "剪贴板同步",
        PanelAction::Screenshot => "截图保存",
        PanelAction::LockScreen => "锁屏对方电脑",
        PanelAction::TaskManager => "任务管理器",
        PanelAction::Disconnect => "断开连接",
    }
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);

    if let Some(state) = state_from(hwnd) {
        let frame = state.store.latest();
        state.last_frame_seq = frame.seq;

        ensure_back_buffer(state, hdc, cw, ch);
        // 双缓冲可用时画到内存 DC；不可用时退化为直接画窗口。
        let target = if !state.mem_dc.is_invalid() && !state.mem_bitmap.is_invalid() {
            state.mem_dc
        } else {
            hdc
        };

        let bg = CreateSolidBrush(COLORREF(COL_CANVAS_BG));
        FillRect(target, &client, bg);
        let _ = DeleteObject(bg);

        let content_top = if state.fullscreen { 0 } else { TITLEBAR_H };
        let avail_h = (ch - content_top).max(1);

        if frame.width > 0 && frame.height > 0 && !frame.bgra.is_empty() {
            let src_w = if frame.src_width > 0 { frame.src_width } else { frame.width };
            let src_h = if frame.src_height > 0 { frame.src_height } else { frame.height };
            let (dx, dy, dw, dh) = match state.scale_mode {
                ScaleMode::Fit => {
                    let scale = (cw as f32 / src_w as f32).min(avail_h as f32 / src_h as f32);
                    let dw = ((src_w as f32 * scale).round() as i32).max(2);
                    let dh = ((src_h as f32 * scale).round() as i32).max(2);
                    ((cw - dw) / 2, content_top + (avail_h - dh) / 2, dw, dh)
                }
                ScaleMode::Actual => {
                    ((cw - src_w) / 2, content_top + (avail_h - src_h) / 2, src_w, src_h)
                }
                ScaleMode::Stretch => (0, content_top, cw.max(2), avail_h.max(2)),
            };
            // 把窗口目标物理像素尺寸回传给 MF GPU 解码器，由 GPU VideoProcessor 直接高质量缩放，
            // 后续帧到达时 frame.width == dw && frame.height == dh，StretchDIBits 走 1:1 零缩放直贴。
            match state.scale_mode {
                ScaleMode::Actual => state.store.set_target_size(0, 0),
                ScaleMode::Fit | ScaleMode::Stretch => {
                    state.store.set_target_size(dw as u32, dh as u32);
                }
            }
            state.video_rect = RECT {
                left: dx,
                top: dy,
                right: dx + dw,
                bottom: dy + dh,
            };
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: frame.width,
                    biHeight: -frame.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            // 稳态下 GPU 已按窗口像素 1:1 输出（无拉伸成本）；仅拖拽缩放瞬间或软解回退时才走 HALFTONE。
            if frame.width != dw || frame.height != dh {
                let _ = SetStretchBltMode(target, HALFTONE);
                let _ = SetBrushOrgEx(target, 0, 0, None);
            }
            let _ = StretchDIBits(
                target,
                dx,
                dy,
                dw,
                dh,
                0,
                0,
                frame.width,
                frame.height,
                Some(frame.bgra.as_ptr() as *const _),
                &bmi,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
        } else {
            // 等待/连接提示：清爽浅冰蓝底 + 居中纯白卡片（无黑屏）
            let codec = state.shared.codec.lock().unwrap().clone();
            let ice = state.shared.ice.lock().unwrap().clone();
            let (title_msg, sub_msg, is_err) = if ice.contains("失败") {
                (
                    "连接失败".to_string(),
                    "请确认被控端已运行最新版并放行防火墙".to_string(),
                    true,
                )
            } else if ice == "连接中断" || ice == "已关闭" {
                (
                    "连接已中断".to_string(),
                    "请关闭窗口后从主界面重新发起远程控制".to_string(),
                    true,
                )
            } else if ice == "连接中" || ice == "未连接" {
                (
                    "正在建立加密连接…".to_string(),
                    if codec.is_empty() {
                        "正在协商局域网直连 / P2P 通道".to_string()
                    } else {
                        format!("视频协商：{codec}")
                    },
                    false,
                )
            } else {
                (
                    "正在接收远程画面…".to_string(),
                    if codec.is_empty() {
                        "即将进入高帧率实时桌面".to_string()
                    } else {
                        format!("视频格式：{codec}")
                    },
                    false,
                )
            };
            let card_w = 420.min(cw - 40).max(260);
            let card_cy = content_top + avail_h / 2;
            let card = RECT {
                left: (cw - card_w) / 2,
                top: card_cy - 56,
                right: (cw + card_w) / 2,
                bottom: card_cy + 56,
            };
            aa_glass_round_rect(state, &card, 14.0, COL_UI_BG, Some(COL_UI_BORDER), 1.0, true);
            aa_dot(
                state,
                (card.left + card.right) as f32 * 0.5,
                card.top as f32 + 24.0,
                5.0,
                if is_err { COL_UI_DANGER } else { COL_UI_ACCENT },
            );
            draw_text(
                target,
                state.font_ui_bold,
                &title_msg,
                RECT {
                    left: card.left + 20,
                    top: card.top + 38,
                    right: card.right - 20,
                    bottom: card.top + 64,
                },
                if is_err { COL_UI_DANGER } else { COL_UI_TEXT },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            draw_text(
                target,
                state.font_small,
                &sub_msg,
                RECT {
                    left: card.left + 20,
                    top: card.top + 68,
                    right: card.right - 20,
                    bottom: card.bottom - 14,
                },
                COL_UI_DIM,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // 窗口模式：绘制一体化纯白顶栏（左图标+标题，右三段控制条紧邻三大金刚键）
        let dock = dock_rect(cw, state.fullscreen);
        if !state.fullscreen {
            aa_line_rect(state, 0, 0, cw, TITLEBAR_H - 1, COL_UI_BG, 1.0);
            aa_line_rect(state, 0, TITLEBAR_H - 1, cw, TITLEBAR_H, COL_UI_DIVIDER, 1.0);
            let _ = GdiFlush();
            if !state.icon_small.is_invalid() {
                let _ = DrawIconEx(
                    target,
                    12,
                    10,
                    state.icon_small,
                    18,
                    18,
                    0,
                    HBRUSH::default(),
                    DI_NORMAL,
                );
            }
            let hint_opt = mouse_hint_rect(cw, false);
            let title_right = hint_opt
                .map(|hr| hr.left - 12)
                .unwrap_or(dock.left - 12)
                .max(40);
            draw_text(
                target,
                state.font_small,
                &state.title,
                RECT {
                    left: 38,
                    top: 0,
                    right: title_right,
                    bottom: TITLEBAR_H - 1,
                },
                COL_UI_DIM,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            paint_window_caption_buttons(hwnd, state, cw);
        }

        // 窗口模式标题栏快捷键提示胶囊（紧贴控制条左侧，0 遮挡画面且可直接点击切换）；
        // 全屏模式下仅在锁鼠/退出控鼠时于顶部控制条下方轻提示。
        let hint_rect_opt = if !state.fullscreen {
            mouse_hint_rect(cw, false)
        } else if state.mouse_paused || state.relative_mode {
            Some(RECT {
                left: (cw - MOUSE_HINT_W) / 2,
                top: dock.bottom + 6,
                right: (cw + MOUSE_HINT_W) / 2,
                bottom: dock.bottom + 28,
            })
        } else {
            None
        };
        if let Some(hr) = hint_rect_opt {
            let hovered = !state.fullscreen && state.hover == Some(HIT_MOUSE_HINT);
            let (h_bg, h_bd, h_fg, h_txt) = if state.mouse_paused {
                (
                    if hovered { COL_UI_DANGER_BORDER } else { COL_UI_DANGER_SOFT },
                    COL_UI_DANGER_BORDER,
                    COL_UI_DANGER,
                    "已退出控鼠 · Ctrl+Alt+M",
                )
            } else if state.relative_mode {
                (
                    COL_UI_ACCENT_SOFT,
                    COL_UI_ACCENT_BORDER,
                    COL_UI_ACCENT,
                    "按 F8 退出锁鼠",
                )
            } else {
                (
                    if hovered { COL_UI_ACCENT_SOFT } else { COL_UI_SURFACE_2 },
                    if hovered { COL_UI_ACCENT_BORDER } else { COL_UI_DIVIDER },
                    if hovered { COL_UI_ACCENT } else { COL_UI_DIM },
                    "Ctrl+Alt+M 退出控鼠",
                )
            };
            let hr_rad = ((hr.bottom - hr.top) as f32) * 0.5;
            aa_glass_round_rect(
                state,
                &hr,
                hr_rad,
                h_bg,
                Some(h_bd),
                if state.fullscreen { 0.88 } else { 1.0 },
                state.fullscreen,
            );
            draw_text(
                target,
                state.font_micro,
                h_txt,
                hr,
                h_fg,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // 右下角任务栏上方紧凑连接信息浮层：按内容自适应宽度完整展示全部编解码信息、零截断，
        // 避开左上角桌面图标与中央工作区，且鼠标移入自动淡出并穿透点击，完全不遮挡视野。
        if state.stats_overlay {
            let line1 = if frame.width > 0 {
                let sw = if frame.src_width > 0 { frame.src_width } else { frame.width };
                let sh = if frame.src_height > 0 { frame.src_height } else { frame.height };
                let target_fps = FPS_OPTIONS[state.fps_index];
                format!(
                    "{}×{} · {:.0}/{} fps · {} ms",
                    sw,
                    sh,
                    state.stats_fps,
                    target_fps,
                    state.store.decode_ms.load(Ordering::Relaxed)
                )
            } else {
                "等待远端画面…".to_string()
            };
            let host_enc = state.shared.host_encoder.lock().unwrap().clone();
            let dec_gpu = state.store.decoder_gpu();
            let has_enc = !host_enc.is_empty();

            let w1 = measure_text_w(target, state.font_small, &line1) + 40;
            let w_enc = if has_enc {
                measure_text_w(target, state.font_micro, &host_enc) + 74
            } else {
                0
            };
            let w_dec = measure_text_w(target, state.font_micro, &dec_gpu) + 74;
            let hud_w = w1.max(w_enc).max(w_dec).clamp(220, (cw - 28).max(220));
            let hud_h = if has_enc { 68 } else { 49 };

            let right = (cw - 14).max(hud_w + 14);
            let bottom = (ch - 52).max(content_top + hud_h + 10);
            let chip = RECT {
                left: right - hud_w,
                top: bottom - hud_h,
                right,
                bottom,
            };
            state.hud_rect = chip;

            let ghost = state.hud_ghost;
            let bg_alpha = if ghost { 0.24 } else { 0.84 };
            aa_glass_round_rect(
                state,
                &chip,
                10.0,
                COL_UI_BG,
                Some(COL_UI_BORDER),
                bg_alpha,
                !ghost,
            );
            aa_dot(
                state,
                chip.left as f32 + 13.0,
                chip.top as f32 + 15.0,
                3.2,
                COL_UI_GREEN,
            );
            draw_text(
                target,
                state.font_small,
                &line1,
                RECT {
                    left: chip.left + 22,
                    top: chip.top + 5,
                    right: chip.right - 10,
                    bottom: chip.top + 25,
                },
                if ghost { COL_UI_MUTED } else { COL_UI_TEXT },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            let mut row_y = chip.top + 26;
            if has_enc {
                let tag_r = RECT {
                    left: chip.left + 10,
                    top: row_y + 1,
                    right: chip.left + 40,
                    bottom: row_y + 16,
                };
                aa_glass_round_rect(
                    state,
                    &tag_r,
                    5.0,
                    COL_UI_ACCENT_SOFT,
                    Some(COL_UI_ACCENT_BORDER),
                    if ghost { 0.35 } else { 0.95 },
                    false,
                );
                draw_text(
                    target,
                    state.font_micro,
                    "编码",
                    tag_r,
                    COL_UI_ACCENT,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                draw_text(
                    target,
                    state.font_micro,
                    &host_enc,
                    RECT {
                        left: chip.left + 46,
                        top: row_y,
                        right: chip.right - 10,
                        bottom: row_y + 18,
                    },
                    if ghost { COL_UI_MUTED } else { COL_UI_DIM },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                row_y += 19;
            }

            let dec_tag_r = RECT {
                left: chip.left + 10,
                top: row_y + 1,
                right: chip.left + 40,
                bottom: row_y + 16,
            };
            aa_glass_round_rect(
                state,
                &dec_tag_r,
                5.0,
                COL_UI_GREEN_SOFT,
                Some(COL_UI_GREEN_BORDER),
                if ghost { 0.35 } else { 0.95 },
                false,
            );
            draw_text(
                target,
                state.font_micro,
                "解码",
                dec_tag_r,
                COL_UI_GREEN,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            draw_text(
                target,
                state.font_micro,
                &dec_gpu,
                RECT {
                    left: chip.left + 46,
                    top: row_y,
                    right: chip.right - 10,
                    bottom: row_y + 18,
                },
                if ghost { COL_UI_MUTED } else { COL_UI_DIM },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        } else {
            state.hud_rect = RECT::default();
            state.hud_ghost = false;
        }

        // 三段式控制胶囊（窗口模式嵌入标题栏三大金刚键左侧，全屏模式柔和悬浮于顶部居中）
        let dock_h = (dock.bottom - dock.top) as f32;
        let dock_fill = if state.fullscreen { COL_UI_BG } else { COL_UI_SURFACE_2 };
        let dock_opacity = if state.fullscreen { 0.93 } else { 1.0 };
        aa_glass_round_rect(
            state,
            &dock,
            dock_h * 0.5,
            dock_fill,
            Some(COL_UI_BORDER),
            dock_opacity,
            state.fullscreen,
        );

        let r_stats = dock_stats_rect(cw, state.fullscreen);
        let r_full = dock_full_rect(cw, state.fullscreen);
        let r_menu = dock_menu_rect(cw, state.fullscreen);
        let seg_rad = ((r_stats.bottom - r_stats.top) as f32) * 0.5;

        if state.hover == Some(HIT_DOCK_STATS) || state.stats_overlay {
            aa_glass_round_rect(state, &r_stats, seg_rad, COL_UI_ACCENT_SOFT, None, 1.0, false);
        }
        if state.hover == Some(HIT_DOCK_FULL) || state.fullscreen {
            aa_glass_round_rect(state, &r_full, seg_rad, COL_UI_ACCENT_SOFT, None, 1.0, false);
        }
        if state.hover == Some(HIT_DOCK_MENU) || state.show_panel {
            aa_glass_round_rect(state, &r_menu, seg_rad, COL_UI_ACCENT, None, 1.0, false);
        }

        // 分割竖线
        aa_line_rect(state, dock.left + DOCK_W_STATS, dock.top + 7, dock.left + DOCK_W_STATS + 1, dock.bottom - 7, COL_UI_DIVIDER, 1.0);
        aa_line_rect(state, dock.left + DOCK_W_STATS + DOCK_W_FULL, dock.top + 7, dock.left + DOCK_W_STATS + DOCK_W_FULL + 1, dock.bottom - 7, COL_UI_DIVIDER, 1.0);

        // 段 1：实时帧率与在线绿点（退出鼠标控制时提示「已退出」）
        aa_dot(
            state,
            r_stats.left as f32 + 12.0,
            (r_stats.top + r_stats.bottom) as f32 * 0.5,
            3.3,
            if state.mouse_paused {
                COL_UI_DANGER
            } else if frame.width > 0 {
                COL_UI_GREEN
            } else {
                COL_UI_ACCENT
            },
        );
        let fps_txt = if state.mouse_paused {
            "未控鼠".to_string()
        } else if frame.width > 0 {
            format!("{:.0} fps", state.stats_fps.max(1.0))
        } else {
            "连接中".to_string()
        };
        draw_text(
            target,
            state.font_small,
            &fps_txt,
            RECT {
                left: r_stats.left + 20,
                top: r_stats.top,
                right: r_stats.right - 4,
                bottom: r_stats.bottom,
            },
            if state.stats_overlay { COL_UI_ACCENT } else { COL_UI_TEXT },
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // 段 2：全屏切换
        draw_text(
            target,
            state.font_small,
            if state.fullscreen { "退出" } else { "全屏" },
            r_full,
            if state.fullscreen || state.hover == Some(HIT_DOCK_FULL) {
                COL_UI_ACCENT
            } else {
                COL_UI_TEXT
            },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // 段 3：控制菜单开关
        let menu_active = state.hover == Some(HIT_DOCK_MENU) || state.show_panel;
        draw_text(
            target,
            state.font_small,
            if state.show_panel { "收起 ▴" } else { "控制 ▾" },
            r_menu,
            if menu_active { 0x00FFFFFF } else { COL_UI_ACCENT },
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        // 悬浮控制菜单面板（纯白毛玻璃分组卡片 + 彩色状态胶囊，零黑色元素）
        if state.show_panel {
            let panel = panel_rect(cw, state.fullscreen);
            aa_glass_round_rect(state, &panel, 14.0, COL_UI_BG, Some(COL_UI_BORDER), 0.97, true);

            // 分组细分割线
            for split_idx in [6usize, 12, 15] {
                let next_row = item_rect(cw, split_idx, state.fullscreen);
                let line_y = next_row.top - GROUP_GAP / 2 - 1;
                aa_line_rect(state, panel.left + 14, line_y, panel.right - 14, line_y + 1, COL_UI_DIVIDER, 1.0);
            }

            for (i, action) in PANEL_ACTIONS.iter().enumerate() {
                let row = item_rect(cw, i, state.fullscreen);
                let is_hovered = state.hover == Some(HIT_PANEL_BASE + i);

                if *action == PanelAction::Disconnect {
                    let bg = if is_hovered { COL_UI_DANGER_BORDER } else { COL_UI_DANGER_SOFT };
                    aa_glass_round_rect(state, &row, 9.0, bg, Some(COL_UI_DANGER_BORDER), 1.0, false);
                    draw_text(
                        target,
                        state.font_ui_bold,
                        "断开远程连接",
                        row,
                        COL_UI_DANGER,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    continue;
                }

                if is_hovered {
                    aa_glass_round_rect(state, &row, 8.0, COL_UI_HOVER, None, 1.0, false);
                }

                let is_wide_pill = matches!(action, PanelAction::DecodeGpu);
                let label = panel_label(*action);
                draw_text(
                    target,
                    state.font_ui,
                    label,
                    RECT {
                        left: row.left + 12,
                        top: row.top,
                        right: row.right - if is_wide_pill { 166 } else { 104 },
                        bottom: row.bottom,
                    },
                    COL_UI_TEXT,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );

                let value = panel_value(state, *action);
                if !value.is_empty() {
                    let is_host_res_active =
                        matches!(action, PanelAction::HostResolution) && state.host_resolution_index > 0;
                    let is_mouse_active =
                        matches!(action, PanelAction::MouseControl) && !state.mouse_paused;
                    let is_mouse_exited =
                        matches!(action, PanelAction::MouseControl) && state.mouse_paused;
                    let is_toggle_on = (matches!(
                        action,
                        PanelAction::Fullscreen
                            | PanelAction::Relative
                            | PanelAction::Stats
                            | PanelAction::Clipboard
                    ) && value == "开")
                        || is_host_res_active
                        || is_mouse_active;
                    let is_muted = (matches!(action, PanelAction::Mute) && value == "已静音")
                        || is_mouse_exited;
                    let is_metric = matches!(
                        action,
                        PanelAction::Resolution
                            | PanelAction::HostResolution
                            | PanelAction::Fps
                            | PanelAction::Monitor
                            | PanelAction::Scale
                            | PanelAction::DecodeGpu
                    );

                    let pill_w = if is_wide_pill {
                        156
                    } else if is_metric {
                        92
                    } else {
                        56
                    };
                    let pill = RECT {
                        left: row.right - pill_w - 6,
                        top: row.top + 6,
                        right: row.right - 6,
                        bottom: row.bottom - 6,
                    };
                    let (p_bg, p_bd, p_fg) = if is_toggle_on {
                        (COL_UI_GREEN_SOFT, Some(COL_UI_GREEN_BORDER), COL_UI_GREEN)
                    } else if is_muted {
                        (COL_UI_DANGER_SOFT, Some(COL_UI_DANGER_BORDER), COL_UI_DANGER)
                    } else if matches!(action, PanelAction::HostResolution) {
                        (COL_UI_SURFACE_2, Some(COL_UI_DIVIDER), COL_UI_MUTED)
                    } else if is_metric {
                        (COL_UI_ACCENT_SOFT, Some(COL_UI_ACCENT_BORDER), COL_UI_ACCENT)
                    } else {
                        (COL_UI_SURFACE_2, Some(COL_UI_DIVIDER), COL_UI_MUTED)
                    };
                    aa_glass_round_rect(state, &pill, 11.0, p_bg, p_bd, 1.0, false);
                    draw_text(
                        target,
                        state.font_small,
                        &value,
                        pill,
                        p_fg,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                }
            }
        }

        // 底部提示条（电光天蓝胶囊，纯白文字，SDF 抗锯齿）
        {
            let notice = state.shared.notice.lock().unwrap().clone();
            if !notice.0.is_empty() && notice.1.elapsed() < std::time::Duration::from_secs(3) {
                let width = 460.min(cw - 40).max(200);
                let rect = RECT {
                    left: (cw - width) / 2,
                    top: ch - 62,
                    right: (cw + width) / 2,
                    bottom: ch - 24,
                };
                aa_glass_round_rect(state, &rect, 19.0, COL_UI_ACCENT, None, 0.94, true);
                draw_text(
                    target,
                    state.font_ui_bold,
                    &notice.0,
                    RECT {
                        left: rect.left + 16,
                        top: rect.top,
                        right: rect.right - 16,
                        bottom: rect.bottom,
                    },
                    0x00FFFFFF,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
        }

        let _ = GdiFlush();
        if target != hdc {
            let _ = BitBlt(hdc, 0, 0, cw, ch, state.mem_dc, 0, 0, SRCCOPY);
        }
    } else {
        let bg = CreateSolidBrush(COLORREF(COL_CANVAS_BG));
        FillRect(hdc, &client, bg);
        let _ = DeleteObject(bg);
    }

    let _ = EndPaint(hwnd, &ps);
}

pub fn input_sender() -> (UnboundedSender<InputEvent>, tokio::sync::mpsc::UnboundedReceiver<InputEvent>) {
    tokio::sync::mpsc::unbounded_channel()
}

