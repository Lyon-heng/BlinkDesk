use crate::lan_discovery;
use crate::tray::{StandaloneTrayBridge, TrayIconHandle, TrayUiCommand};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, LUID, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6, DXGI_ADAPTER_FLAG_SOFTWARE,
    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreatePen,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GdiFlush,
    GetStockObject, GetSysColorBrush, InvalidateRect, Polygon, RoundRect, ScreenToClient,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER,
    FF_SWISS, HBRUSH, HDC, HFONT, NULL_BRUSH, OUT_DEFAULT_PRECIS, PAINTSTRUCT, PS_SOLID, SRCCOPY,
    TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, DrawIconEx,
    GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowTextLengthW,
    GetWindowTextW, LoadCursorW, LoadIconW, LoadImageW, MessageBoxW, MoveWindow, PostQuitMessage,
    RegisterClassExW, SendMessageW, SetCursor, SetForegroundWindow, SetTimer, SetWindowTextW,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, DI_NORMAL, ES_AUTOHSCROLL, ES_PASSWORD,
    HICON, HMENU, HTCLIENT, ICON_BIG, ICON_SMALL, IDC_ARROW, IDC_HAND, IDYES, IMAGE_ICON,
    LR_DEFAULTCOLOR, MB_ICONQUESTION, MB_YESNO, MSG, SM_CXICON, SM_CXSCREEN, SM_CXSMICON,
    SM_CYICON, SM_CYSCREEN, SM_CYSMICON, SW_HIDE, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_PAINT, WM_SETCURSOR, WM_SETFONT, WM_SETICON, WM_TIMER, WNDCLASSEXW, WS_CAPTION, WS_CHILD,
    WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_TABSTOP,
};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_APP_ACTIVATE_EXISTING: u32 = WM_APP + 10;
const LOGICAL_W: i32 = 960;
const LOGICAL_H: i32 = 680;
const SIDEBAR_W: i32 = 244;
const CONTENT_X: i32 = 258;
const CONTENT_W: i32 = 686;

const IDC_EDIT_WS_URL: usize = 201;
const IDC_EDIT_REMOTE_TARGET: usize = 202;
const IDC_EDIT_REMOTE_PWD: usize = 203;

// GDI COLORREF = 0x00BBGGRR（TuDouPn/LiquidGlass-Vue 冰晶高透 Frosted Crystal 色板）
const COL_BG: u32 = 0x00F5F0ED; // #EDF0F5 折射雾底基色
const COL_CAPTION: u32 = 0x00F8F2EE; // #EEF2F8 与顶部环境漫射边缘无缝衔接
const COL_SIDEBAR: u32 = 0x00FFFFFF; // #FFFFFF 悬浮液态玻璃侧栏底色（叠加半透明混合）
const COL_SIDEBAR_HOVER: u32 = 0x00FDF9F5; // #F5F9FD 玻璃悬停高光
const COL_SIDEBAR_ACTIVE: u32 = 0x00FFF1E3; // #E3F1FF 冰晶选区高亮
const COL_SURFACE: u32 = 0x00FFFFFF; // #FFFFFF Clear GlassCard 主面（半透明绘制）
const COL_SURFACE_2: u32 = 0x00FCF8F6; // #F6F8FC 内凹晶面 / 原生输入框底
const COL_SURFACE_3: u32 = 0x00FAEEF0; // #F0EEFA 柔微偏紫玻璃高光
const COL_PROMPT_BG: u32 = 0x00FFF5ED; // #EDF5FF 冰晶浅蓝透光分格
const COL_BORDER: u32 = 0x00F2E5DC; // #DCE5F2 玻璃外沿冷光细边
const COL_BORDER_DASH: u32 = 0x00E8D3C3; // #C3D3E8 输入井/强化晶边
const COL_TEXT_1: u32 = 0x001F1714; // #14171F 深曜石字（无纯黑）
const COL_TEXT_2: u32 = 0x0068554B; // #4B5568 清爽次级字
const COL_TEXT_3: u32 = 0x0099857A; // #7A8599 弱提示/Eyebrow
const COL_ACCENT: u32 = 0x00FF9132; // #3291FF LiquidGlass-Vue 晶蓝主色
const COL_ACCENT_END: u32 = 0x00FF7C5B; // #5B7CFF 晶蓝-钴紫渐变终点
const COL_HERO_START: u32 = 0x00FF8228; // #2882FF 透光蓝宝石 Hero 起点
const COL_HERO_END: u32 = 0x00FF6478; // #7864FF 透光紫罗兰 Hero 终点
const COL_HERO_INK: u32 = 0x007A3A0F; // #0F3A7A 冰晶高透主按钮深蓝字
const COL_ACCENT_HOVER: u32 = 0x00F58024; // #2480F5 悬停晶蓝
const COL_ACCENT_DOWN: u32 = 0x00DC6C15; // #156CDC 按下深晶蓝
const COL_ACCENT_SOFT: u32 = 0x00FFEEDC; // #DCEEFF 冰晶淡蓝胶囊底
const COL_ACCENT_BORDER: u32 = 0x00FFC28E; // #8EC2FF 冰晶蓝高光描边
const COL_ACCENT_TEXT: u32 = 0x00FFFFFF; // #FFFFFF
const COL_INFO: u32 = 0x00FF9132; // #3291FF
const COL_WARN: u32 = 0x000677D9; // #D97706
const COL_DANGER: u32 = 0x001C1CB9; // #B91C1C
const COL_DANGER_SOFT: u32 = 0x00E2E2FE; // #FEE2E2
const COL_DANGER_BORDER: u32 = 0x00A5A5FC; // #FCA5A5
const COL_GREEN: u32 = 0x004A8A0E; // #0E8A4A ● LIVE 翠绿字
const COL_GREEN_SOFT: u32 = 0x00E7F5DC; // #DCF5E7 LIVE 胶囊底
const COL_GREEN_BORDER: u32 = 0x00A7E3C2; // #A7E3C2 LIVE 胶囊边
const COL_HERO_GLASS: u32 = 0x00FFA864; // #64A8FF Hero 浮标
const COL_HERO_GLASS_BORDER: u32 = 0x00FFC8A0; // #A0C8FF Hero 浮标亮边
const COL_HERO_SUB: u32 = 0x00FFF2EB; // #EBF2FF Hero 次字

pub enum GuiUserAction {
    RotatePassword,
    SaveSignalingUrl(String),
    DisconnectSession,
    DisplayTopologyChanged,
    ToggleVirtualDisplay,
    CreateVirtualDisplay,
    DetachAllVirtualDisplays,
    CycleVddResolution,
    ToggleVddFps,
    ToggleVddPrivacy,
    ToggleAutoVdd,
    InstallVddDriver,
    EnableVddDriver,
    UninstallVddDriver,
    RefreshVddStatus,
    TailscaleLogin,
    TailscaleLogout,
    SetLanPasswordless(bool),
    RebootPc,
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnId {
    CopyInvite,
    ConnectRemote,
    DetectLan,
    OpenPairing,
    QuickDevices,
    QuickNetwork,
    CopyPairCode,
    TogglePwd,
    CopyPwd,
    RotatePwd,
    CopyDeviceId,
    CopyPhoneWs,
    SaveWs,
    TailscalePrimary,
    TailscaleLogout,
    VddCycleRes,
    VddToggleFps,
    VddTogglePrivacy,
    VddPrimary,
    VddDetachAll,
    VddToggleAuto,
    VddSecondaryRight,
    ToggleLanPasswordless,
    ToggleDevicePasswordless,
    CycleDeviceFps,
    CycleDeviceQuality,
    ToggleDeviceAudio,
    CycleDeviceDecodeGpu,
    Disconnect,
    InstallSvc,
    HideTray,
    Quit,
    SelectLocalHost,
    SelectManualConnect,
    LanRow(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BtnKind {
    Primary,
    Secondary,
    AccentSoft,
    Danger,
    Link,
    HeroWhite,
    HeroGlass,
    HitOnly,
}

#[derive(Clone)]
struct BtnItem {
    id: BtnId,
    kind: BtnKind,
    rect: RECT,
    label: String,
}

struct ToastBanner {
    text: String,
    is_error: bool,
    expires_at: Instant,
}

struct UiFonts {
    h1: HFONT,
    title: HFONT,
    section: HFONT,
    body: HFONT,
    body_bold: HFONT,
    small: HFONT,
    mono: HFONT,
    mono_lg: HFONT,
    hero_code: HFONT,
}

impl UiFonts {
    unsafe fn create(dpi: i32) -> Self {
        let s = |px: i32| (px * dpi / 96).max(10);
        Self {
            h1: create_font(s(22), true, false),
            title: create_font(s(17), true, false),
            section: create_font(s(14), true, false),
            body: create_font(s(13), false, false),
            body_bold: create_font(s(13), true, false),
            small: create_font(s(12), false, false),
            mono: create_font(s(13), false, true),
            mono_lg: create_font(s(16), false, true),
            hero_code: create_font(s(40), true, true),
        }
    }

    unsafe fn destroy(&self) {
        for f in [
            self.h1,
            self.title,
            self.section,
            self.body,
            self.body_bold,
            self.small,
            self.mono,
            self.mono_lg,
            self.hero_code,
        ] {
            if !f.0.is_null() {
                let _ = DeleteObject(f);
            }
        }
    }
}

struct VddUiModel {
    summary: String,
    installed: bool,
    disabled: bool,
    restart_required: bool,
    attached: bool,
    count: usize,
    privacy_mode: bool,
    auto_vdd: bool,
    width: u32,
    height: u32,
    fps: u32,
}

#[derive(Clone, Default)]
struct TailscaleUiModel {
    enabled: bool,
    state: String,
    auth_url: String,
    ip4: String,
    ws_url: String,
    error: String,
}

fn default_pref_fps() -> u32 {
    0
}

fn default_pref_true() -> bool {
    true
}

/// 每台远端设备完全独立的页面设置（按 device_id 持久化到 device_prefs.json）
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct DevicePagePrefs {
    /// 仅针对当前设备是否开启免密连接（默认 false，互不影响）
    #[serde(default)]
    passwordless_enabled: bool,
    /// 当前设备独立记住的连接密码
    #[serde(default)]
    saved_password: String,
    /// 当前设备独立目标帧率（0 = 跟随被控端，60 / 120 / 144 / 240）
    #[serde(default = "default_pref_fps")]
    target_fps: u32,
    /// 当前设备独立画质预设：0 = 2K高清(2560x1440), 1 = 1080P(1920x1080), 2 = 4K超清(3840x2160)
    #[serde(default)]
    quality_preset: u8,
    /// 当前设备独立远端声音开关
    #[serde(default = "default_pref_true")]
    audio_enabled: bool,
    /// 当前设备独立控制端解码显卡偏好：""/"auto" = 自动优先, "dxgi:<idx>" = 指定本机显卡, "cpu" = CPU 软解
    #[serde(default)]
    decode_gpu: String,
    /// 最近一次扫描到的设备真实名称（用于在 ADB 短暂未授权/离线时继续显示设备名而非 IP）
    #[serde(default)]
    cached_name: String,
}

impl Default for DevicePagePrefs {
    fn default() -> Self {
        Self {
            passwordless_enabled: false,
            saved_password: String::new(),
            target_fps: 0,
            quality_preset: 0,
            audio_enabled: true,
            decode_gpu: String::new(),
            cached_name: String::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct LocalDecodeGpu {
    key: String,
    label: String,
    full_desc: String,
}

fn luid_to_u64(luid: LUID) -> u64 {
    ((luid.HighPart as u64) << 32) | (luid.LowPart as u32 as u64)
}

fn enumerate_local_decode_gpus() -> Vec<LocalDecodeGpu> {
    let mut gpus = vec![LocalDecodeGpu {
        key: "auto".to_string(),
        label: "自动优先".to_string(),
        full_desc: "自动优先 (大显存高性能显卡)".to_string(),
    }];

    struct Candidate {
        dxgi_idx: u32,
        name: String,
        vram_bytes: usize,
        hp_rank: u32,
    }

    let mut candidates = Vec::new();
    let mut hp_ranks: HashMap<u64, u32> = HashMap::new();
    if let Ok(factory) = unsafe { CreateDXGIFactory1::<IDXGIFactory1>() } {
        if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
            let mut hp_idx = 0u32;
            while let Ok(adapter) = unsafe {
                factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    hp_idx,
                    DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                )
            } {
                if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                    hp_ranks.entry(luid_to_u64(desc.AdapterLuid)).or_insert(hp_idx);
                }
                hp_idx += 1;
            }
        }
        let mut idx = 0u32;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(idx) } {
            let cur_idx = idx;
            idx += 1;
            let Ok(desc) = (unsafe { adapter.GetDesc1() }) else {
                continue;
            };
            let is_sw = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0 || desc.VendorId == 0x1414;
            if is_sw {
                continue;
            }
            let end = desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end])
                .trim()
                .to_string();
            if name.is_empty() {
                continue;
            }
            let hp_rank = *hp_ranks.get(&luid_to_u64(desc.AdapterLuid)).unwrap_or(&(1000 + cur_idx));
            candidates.push(Candidate {
                dxgi_idx: cur_idx,
                name,
                vram_bytes: desc.DedicatedVideoMemory,
                hp_rank,
            });
        }
    }

    candidates.sort_by(|a, b| {
        b.vram_bytes
            .cmp(&a.vram_bytes)
            .then_with(|| a.hp_rank.cmp(&b.hp_rank))
            .then_with(|| a.dxgi_idx.cmp(&b.dxgi_idx))
    });

    for c in candidates {
        let vram_mb = c.vram_bytes / (1024 * 1024);
        let vram_tag = if vram_mb >= 1024 {
            format!("{}G", (vram_mb + 512) / 1024)
        } else if vram_mb > 0 {
            format!("{}M", vram_mb)
        } else {
            String::new()
        };
        let label = if vram_tag.is_empty() {
            c.name.clone()
        } else {
            format!("{} ({})", c.name, vram_tag)
        };
        let full_desc = format!("{} [DXGI {}]", label, c.dxgi_idx);
        gpus.push(LocalDecodeGpu {
            key: format!("dxgi:{}", c.dxgi_idx),
            label,
            full_desc,
        });
    }

    gpus.push(LocalDecodeGpu {
        key: "cpu".to_string(),
        label: "CPU 软解".to_string(),
        full_desc: "CPU 软解 (Windows MF)".to_string(),
    });
    gpus
}

fn resolve_local_decode_gpu<'a>(gpus: &'a [LocalDecodeGpu], key: &str) -> &'a LocalDecodeGpu {
    let norm = if key.trim().is_empty() { "auto" } else { key.trim() };
    gpus.iter()
        .find(|g| g.key.eq_ignore_ascii_case(norm))
        .unwrap_or(&gpus[0])
}

fn next_local_decode_gpu<'a>(gpus: &'a [LocalDecodeGpu], key: &str) -> &'a LocalDecodeGpu {
    let norm = if key.trim().is_empty() { "auto" } else { key.trim() };
    let idx = gpus
        .iter()
        .position(|g| g.key.eq_ignore_ascii_case(norm))
        .unwrap_or(0);
    &gpus[(idx + 1) % gpus.len()]
}

impl DevicePagePrefs {
    fn quality_dims(&self) -> (u32, u32, u32, &'static str) {
        match self.quality_preset {
            1 => (1920, 1080, 10000, "1080P"),
            2 => (3840, 2160, 28000, "4K 超清"),
            _ => (2560, 1440, 16000, "2K 高清"),
        }
    }
}

fn device_prefs_path() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("device_prefs.json")))
        .unwrap_or_else(|| PathBuf::from("device_prefs.json"))
}

fn load_device_prefs() -> HashMap<String, DevicePagePrefs> {
    let path = device_prefs_path();
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<HashMap<String, DevicePagePrefs>>(&raw).ok())
        .unwrap_or_default()
}

fn save_device_prefs(map: &HashMap<String, DevicePagePrefs>) {
    let path = device_prefs_path();
    if let Ok(json) = serde_json::to_string_pretty(map) {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, &json).is_ok() {
            let _ = std::fs::rename(&tmp, &path).or_else(|_| std::fs::write(&path, &json));
        } else {
            let _ = std::fs::write(&path, &json);
        }
    }
}

fn get_device_prefs(state: &WindowHandles, device_id: &str) -> DevicePagePrefs {
    state.device_prefs.get(device_id).cloned().unwrap_or_default()
}

fn resolved_device_secret(host: &lan_discovery::LanHost, prefs: &DevicePagePrefs) -> Option<String> {
    // 手机被控端通过 UDP 广播的局域网免密口令：直接使用，无需用户输入或开启免密开关
    if host.is_android {
        if let Some(secret) = host.lan_secret.as_deref() {
            if !secret.trim().is_empty() {
                return Some(secret.to_string());
            }
        }
    }
    if !prefs.passwordless_enabled {
        return None;
    }
    if host.passwordless {
        if let Some(secret) = host.lan_secret.as_deref() {
            if !secret.trim().is_empty() {
                return Some(secret.to_string());
            }
        }
    }
    if !prefs.saved_password.trim().is_empty() {
        return Some(prefs.saved_password.clone());
    }
    None
}

fn effective_device_passwordless(host: &lan_discovery::LanHost, prefs: &DevicePagePrefs) -> bool {
    // 安卓手机走 ADB 直连，不需要密码输入框
    if host.phone_serial.is_some() {
        return true;
    }
    // UDP 自报身份的手机被控端：只要带了局域网免密口令即视为免密
    if host.is_android
        && matches!(host.lan_secret.as_deref(), Some(s) if !s.trim().is_empty())
    {
        return true;
    }
    resolved_device_secret(host, prefs).is_some()
}

struct WindowHandles {
    main_hwnd: HWND,
    edit_ws_url: HWND,
    edit_remote_target: HWND,
    edit_remote_pwd: HWND,
    signaling_url: String,
    default_signaling_url: String,
    local_hostname: String,
    brand_icon: HICON,
    edit_bg_brush: HBRUSH,
    dpi: i32,
    fonts: UiFonts,
    device_id: String,
    pair_code: String,
    password: String,
    phone_ws_url: String,
    hw_summary: String,
    status_text: String,
    active_stream_screen: Option<String>,
    link_active: bool,
    show_password: bool,
    lan_passwordless: bool,
    vdd: VddUiModel,
    tailscale: TailscaleUiModel,
    toast: Option<ToastBanner>,
    buttons: Vec<BtnItem>,
    hovered: Option<BtnId>,
    pressed: Option<BtnId>,
    /// 0 = 我的设备（仅展示其他电脑 + 手动连接），1 = 本机被控，2 = 虚拟显示器，3 = 网络与中继，4 = 设置
    rail_tab: usize,
    rail_hover: Option<usize>,
    lan_devices: Vec<lan_discovery::LanHost>,
    lan_selected: Option<usize>,
    device_prefs: HashMap<String, DevicePagePrefs>,
    device_draft_pwds: HashMap<String, String>,
    local_decode_gpus: Vec<LocalDecodeGpu>,
    manual_connect_mode: bool,
    lan_scanning: bool,
    lan_scroll: usize,
    lan_rx: mpsc::Receiver<(Vec<lan_discovery::LanHost>, bool)>,
    lan_tx: mpsc::Sender<(Vec<lan_discovery::LanHost>, bool)>,
    tracking_mouse: bool,
    ui_rx: mpsc::Receiver<TrayUiCommand>,
    tray_handle: Option<TrayIconHandle>,
}

#[derive(Clone, Copy)]
struct ActiveDib {
    ptr: *mut u32,
    w: i32,
    h: i32,
}

thread_local! {
    static UI_STATE: RefCell<Option<WindowHandles>> = const { RefCell::new(None) };
    static ACTION_CB: RefCell<Option<Box<dyn FnMut(GuiUserAction)>>> = const { RefCell::new(None) };
    static PAINT_DIB: Cell<Option<ActiveDib>> = const { Cell::new(None) };
}

pub struct InitialGuiData {
    pub device_id: String,
    pub pair_code: String,
    pub password: String,
    pub ws_url: String,
    pub phone_ws_url: String,
    pub hw_summary: String,
    pub start_minimized: bool,
    pub vdd_summary: String,
    pub vdd_installed: bool,
    pub vdd_disabled: bool,
    pub vdd_attached: bool,
    pub vdd_count: usize,
    pub vdd_privacy_mode: bool,
    pub vdd_auto: bool,
    pub vdd_width: u32,
    pub vdd_height: u32,
    pub vdd_fps: u32,
    pub lan_passwordless: bool,
}

pub fn run_desktop_gui(
    initial: InitialGuiData,
    ui_rx: mpsc::Receiver<TrayUiCommand>,
    tray_handle: Option<TrayIconHandle>,
    on_action: Box<dyn FnMut(GuiUserAction)>,
) -> anyhow::Result<()> {
    unsafe {
        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);

        let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        let class_name = w!("P2PRemotePCMainWindow");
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

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hIcon: icon_big,
            hIconSm: icon_small,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            hbrBackground: HBRUSH::default(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let screen_w = GetSystemMetrics(SM_CXSCREEN);
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        let pos_x = ((screen_w - LOGICAL_W) / 2).max(0);
        let pos_y = ((screen_h - LOGICAL_H) / 2).max(0);

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("BlinkDesk"),
            style,
            pos_x,
            pos_y,
            LOGICAL_W + 16,
            LOGICAL_H + 39,
            HWND::default(),
            HMENU::default(),
            hinstance,
            None,
        )?;

        if !icon_big.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon_big.0 as isize));
        }
        if !icon_small.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_SMALL as usize), LPARAM(icon_small.0 as isize));
        }

        apply_light_dwm_chrome(hwnd);

        let dpi = (GetDpiForWindow(hwnd) as i32).max(96);
        let mut adj = RECT {
            left: 0,
            top: 0,
            right: scale_px(LOGICAL_W, dpi),
            bottom: scale_px(LOGICAL_H, dpi),
        };
        let _ = AdjustWindowRectExForDpi(
            &mut adj,
            style,
            false,
            WINDOW_EX_STYLE::default(),
            dpi as u32,
        );
        let target_w = adj.right - adj.left;
        let target_h = adj.bottom - adj.top;
        let cx = ((screen_w - target_w) / 2).max(0);
        let cy = ((screen_h - target_h) / 2).max(0);
        let _ = MoveWindow(hwnd, cx, cy, target_w, target_h, false);

        let fonts = UiFonts::create(dpi);
        let edit_bg_brush = CreateSolidBrush(COLORREF(COL_SURFACE_2));
        let brand_sz = scale_px(32, dpi);
        let brand_icon = LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            brand_sz,
            brand_sz,
            LR_DEFAULTCOLOR,
        )
        .map(|h| HICON(h.0))
        .unwrap_or(icon_big);

        let edit_ws_url = create_ws_edit(hwnd, hinstance, fonts.mono, &initial.ws_url, dpi);
        let edit_remote_target = create_plain_edit(
            hwnd,
            hinstance,
            fonts.body,
            "",
            dpi,
            IDC_EDIT_REMOTE_TARGET,
            276,
            498,
            270,
            32,
            false,
        );
        let edit_remote_pwd = create_plain_edit(
            hwnd,
            hinstance,
            fonts.body,
            "",
            dpi,
            IDC_EDIT_REMOTE_PWD,
            560,
            498,
            182,
            32,
            true,
        );
        let vdd_model = VddUiModel {
            summary: initial.vdd_summary,
            installed: initial.vdd_installed,
            disabled: initial.vdd_disabled,
            restart_required: false,
            attached: initial.vdd_attached,
            count: initial.vdd_count,
            privacy_mode: initial.vdd_privacy_mode,
            auto_vdd: initial.vdd_auto,
            width: initial.vdd_width,
            height: initial.vdd_height,
            fps: initial.vdd_fps,
        };
        let local_hostname = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "本机电脑".to_string());
        let (lan_tx, lan_rx) = mpsc::channel::<(Vec<lan_discovery::LanHost>, bool)>();

        let mut handles = WindowHandles {
            main_hwnd: hwnd,
            edit_ws_url,
            edit_remote_target,
            edit_remote_pwd,
            signaling_url: initial.ws_url.clone(),
            default_signaling_url: initial.ws_url,
            local_hostname,
            brand_icon,
            edit_bg_brush,
            dpi,
            fonts,
            device_id: initial.device_id,
            pair_code: initial.pair_code,
            password: initial.password,
            phone_ws_url: initial.phone_ws_url,
            hw_summary: initial.hw_summary,
            status_text: "正在连接信令服务器…".to_string(),
            active_stream_screen: None,
            link_active: false,
            show_password: false,
            lan_passwordless: initial.lan_passwordless,
            vdd: vdd_model,
            tailscale: TailscaleUiModel::default(),
            toast: None,
            buttons: Vec::new(),
            hovered: None,
            pressed: None,
            rail_tab: 0,
            rail_hover: None,
            lan_devices: Vec::new(),
            lan_selected: None,
            device_prefs: load_device_prefs(),
            device_draft_pwds: HashMap::new(),
            local_decode_gpus: enumerate_local_decode_gpus(),
            manual_connect_mode: false,
            lan_scanning: true,
            lan_scroll: 0,
            lan_rx,
            lan_tx: lan_tx.clone(),
            tracking_mouse: false,
            ui_rx,
            tray_handle,
        };
        handles.buttons = rebuild_buttons(&handles);
        sync_ws_edit(&handles);

        UI_STATE.with(|cell| {
            *cell.borrow_mut() = Some(handles);
        });
        ACTION_CB.with(|cell| {
            *cell.borrow_mut() = Some(on_action);
        });

        // 启动后后台异步扫描局域网设备（不阻塞界面），像 UU 远程一样自动填满左侧「我的设备」。
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(350));
            let hosts = scan_all_hosts();
            let _ = lan_tx.send((hosts, false));
        });

        let _ = SetTimer(hwnd, 1, 60, None);
        if !initial.start_minimized {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        UI_STATE.with(|cell| {
            if let Some(state) = cell.borrow_mut().take() {
                state.fonts.destroy();
                if !state.edit_bg_brush.0.is_null() {
                    let _ = DeleteObject(state.edit_bg_brush);
                }
                if !state.brand_icon.is_invalid() {
                    let _ = DestroyIcon(state.brand_icon);
                }
            }
        });
    }
    Ok(())
}

unsafe fn apply_light_dwm_chrome(hwnd: HWND) {
    let dark_mode: i32 = 0;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark_mode as *const _ as *const _,
        std::mem::size_of::<i32>() as u32,
    );
    let caption_col: u32 = COL_CAPTION;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_CAPTION_COLOR,
        &caption_col as *const _ as *const _,
        std::mem::size_of::<u32>() as u32,
    );
    let text_col: u32 = COL_TEXT_1;
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_TEXT_COLOR,
        &text_col as *const _ as *const _,
        std::mem::size_of::<u32>() as u32,
    );
    let corner_pref: u32 = 2; // DWMWCP_ROUND
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        &corner_pref as *const _ as *const _,
        std::mem::size_of::<u32>() as u32,
    );
}

unsafe fn create_ws_edit(
    parent: HWND,
    inst: HINSTANCE,
    font: HFONT,
    text: &str,
    dpi: i32,
) -> HWND {
    let text_w: Vec<u16> = format!("{text}\0").encode_utf16().collect();
    let style = WINDOW_STYLE(WS_CHILD.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        w!("EDIT"),
        PCWSTR(text_w.as_ptr()),
        style,
        scale_px(396, dpi),
        scale_px(210, dpi),
        scale_px(356, dpi),
        scale_px(32, dpi),
        parent,
        HMENU(IDC_EDIT_WS_URL as *mut _),
        inst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
}

unsafe fn create_plain_edit(
    parent: HWND,
    inst: HINSTANCE,
    font: HFONT,
    text: &str,
    dpi: i32,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    password: bool,
) -> HWND {
    let text_w: Vec<u16> = format!("{text}\0").encode_utf16().collect();
    let mut style = WS_CHILD.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32;
    if password {
        style |= ES_PASSWORD as u32;
    }
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        w!("EDIT"),
        PCWSTR(text_w.as_ptr()),
        WINDOW_STYLE(style),
        scale_px(x, dpi),
        scale_px(y, dpi),
        scale_px(w, dpi),
        scale_px(h, dpi),
        parent,
        HMENU(id as *mut _),
        inst,
        None,
    )
    .unwrap_or_default();
    SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    hwnd
}

fn scale_px(logical: i32, dpi: i32) -> i32 {
    (logical * dpi + 48) / 96
}

fn mk_rect(x: i32, y: i32, w: i32, h: i32, dpi: i32) -> RECT {
    let sx = scale_px(x, dpi);
    let sy = scale_px(y, dpi);
    RECT {
        left: sx,
        top: sy,
        right: sx + scale_px(w, dpi),
        bottom: sy + scale_px(h, dpi),
    }
}

fn rebuild_buttons(state: &WindowHandles) -> Vec<BtnItem> {
    let dpi = state.dpi;
    let vdd = &state.vdd;
    let ts = &state.tailscale;
    let page = state.rail_tab;

    let (vdd_primary_label, vdd_primary_kind) = if !vdd.installed {
        ("安装虚拟屏驱动".to_string(), BtnKind::Primary)
    } else if vdd.disabled {
        ("启用虚拟屏设备".to_string(), BtnKind::Primary)
    } else if vdd.attached {
        if vdd.count < 3 {
            (format!("+ 新建虚拟屏 ({}/3)", vdd.count), BtnKind::Primary)
        } else {
            ("虚拟屏已满 (3/3)".to_string(), BtnKind::Secondary)
        }
    } else {
        ("+ 新建虚拟屏 (0/3)".to_string(), BtnKind::Primary)
    };

    let (vdd_right_label, vdd_right_kind) = if vdd.restart_required {
        ("重启生效".to_string(), BtnKind::Primary)
    } else if !vdd.installed {
        ("刷新".to_string(), BtnKind::Secondary)
    } else {
        ("卸载".to_string(), BtnKind::Danger)
    };

    let mut items = Vec::new();

    // 悬浮玻璃侧栏内「局域网设备」右侧胶囊扫描按钮
    items.push(BtnItem {
        id: BtnId::DetectLan,
        kind: if state.lan_scanning {
            BtnKind::AccentSoft
        } else {
            BtnKind::Secondary
        },
        rect: mk_rect(162, 60, 70, 24, dpi),
        label: if state.lan_scanning {
            "扫描中…".to_string()
        } else {
            "扫描刷新".to_string()
        },
    });
    // 右侧悬浮胶囊状态栏内右对齐工具按钮 (capsule right = 944, inset 8px -> 936)
    items.push(BtnItem {
        id: BtnId::OpenPairing,
        kind: BtnKind::AccentSoft,
        rect: mk_rect(726, 19, 98, 28, dpi),
        label: "无线调试".to_string(),
    });
    items.push(BtnItem {
        id: BtnId::HideTray,
        kind: BtnKind::Secondary,
        rect: mk_rect(832, 19, 104, 28, dpi),
        label: "隐藏到托盘".to_string(),
    });

    if page == 0 {
        if let Some(sel_idx) = state.lan_selected {
            let passwordless = state
                .lan_devices
                .get(sel_idx)
                .map(|h| {
                    let prefs = get_device_prefs(state, &h.device_id);
                    effective_device_passwordless(h, &prefs)
                })
                .unwrap_or(false);
            // 2x2 玻璃 Hero 主视觉格内底部胶囊 CTA
            items.push(BtnItem {
                id: BtnId::ConnectRemote,
                kind: BtnKind::HeroWhite,
                rect: mk_rect(278, 200, 170, 38, dpi),
                label: "发起远程控制 →".to_string(),
            });
            // 右侧 4 个 1x1 玻璃指标格 (col2=606, col3=780, w=164) + 左侧 2x1 解码显卡格 (258, w=338)
            items.extend([
                BtnItem {
                    id: BtnId::CycleDeviceFps,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(606, 66, 164, 91, dpi),
                    label: String::new(),
                },
                BtnItem {
                    id: BtnId::CycleDeviceQuality,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(780, 66, 164, 91, dpi),
                    label: String::new(),
                },
                BtnItem {
                    id: BtnId::ToggleDevicePasswordless,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(606, 167, 164, 91, dpi),
                    label: String::new(),
                },
                BtnItem {
                    id: BtnId::ToggleDeviceAudio,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(780, 167, 164, 91, dpi),
                    label: String::new(),
                },
                BtnItem {
                    id: BtnId::CycleDeviceDecodeGpu,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(258, 268, 338, 86, dpi),
                    label: String::new(),
                },
            ]);
            if !passwordless {
                items.push(BtnItem {
                    id: BtnId::ConnectRemote,
                    kind: BtnKind::Primary,
                    rect: mk_rect(794, 450, 130, 40, dpi),
                    label: "立即连接".to_string(),
                });
            } else {
                items.extend([
                    BtnItem {
                        id: BtnId::CopyPairCode,
                        kind: BtnKind::Secondary,
                        rect: mk_rect(278, 458, 110, 34, dpi),
                        label: "复制短码".to_string(),
                    },
                    BtnItem {
                        id: BtnId::CopyInvite,
                        kind: BtnKind::Primary,
                        rect: mk_rect(626, 458, 136, 34, dpi),
                        label: "复制手机口令".to_string(),
                    },
                ]);
            }
        } else {
            items.extend([
                BtnItem {
                    id: BtnId::CycleDeviceDecodeGpu,
                    kind: BtnKind::HitOnly,
                    rect: mk_rect(278, 326, 472, 36, dpi),
                    label: String::new(),
                },
                BtnItem {
                    id: BtnId::ConnectRemote,
                    kind: BtnKind::Primary,
                    rect: mk_rect(278, 374, 188, 36, dpi),
                    label: "发起远程控制".to_string(),
                },
                BtnItem {
                    id: BtnId::SelectLocalHost,
                    kind: BtnKind::Secondary,
                    rect: mk_rect(478, 374, 148, 36, dpi),
                    label: "查看本机被控".to_string(),
                },
            ]);
        }
    }

    if page == 1 {
        if state.active_stream_screen.is_some() {
            items.push(BtnItem {
                id: BtnId::Disconnect,
                kind: BtnKind::Danger,
                rect: mk_rect(806, 308, 118, 32, dpi),
                label: "断开远程会话".to_string(),
            });
        }
        items.extend([
            BtnItem {
                id: BtnId::CopyPairCode,
                kind: BtnKind::HeroWhite,
                rect: mk_rect(278, 214, 108, 36, dpi),
                label: "复制短码".to_string(),
            },
            BtnItem {
                id: BtnId::CopyInvite,
                kind: BtnKind::HeroGlass,
                rect: mk_rect(396, 214, 136, 36, dpi),
                label: "复制手机口令".to_string(),
            },
            BtnItem {
                id: BtnId::TogglePwd,
                kind: BtnKind::Secondary,
                rect: mk_rect(626, 134, 90, 30, dpi),
                label: if state.show_password { "隐藏" } else { "显示" }.to_string(),
            },
            BtnItem {
                id: BtnId::CopyPwd,
                kind: BtnKind::Secondary,
                rect: mk_rect(724, 134, 90, 30, dpi),
                label: "复制".to_string(),
            },
            BtnItem {
                id: BtnId::RotatePwd,
                kind: BtnKind::AccentSoft,
                rect: mk_rect(822, 134, 102, 30, dpi),
                label: "换一个".to_string(),
            },
            BtnItem {
                id: BtnId::ToggleLanPasswordless,
                kind: if state.lan_passwordless {
                    BtnKind::AccentSoft
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(798, 224, 128, 32, dpi),
                label: if state.lan_passwordless { "免密已开" } else { "免密已关" }.to_string(),
            },
            BtnItem {
                id: BtnId::CopyPhoneWs,
                kind: BtnKind::Secondary,
                rect: mk_rect(278, 544, 114, 34, dpi),
                label: "复制地址".to_string(),
            },
            BtnItem {
                id: BtnId::CopyDeviceId,
                kind: BtnKind::Secondary,
                rect: mk_rect(626, 544, 114, 34, dpi),
                label: "复制 ID".to_string(),
            },
        ]);
    }

    if page == 2 {
        items.extend([
            BtnItem {
                id: BtnId::VddCycleRes,
                kind: BtnKind::Secondary,
                rect: mk_rect(274, 240, 132, 30, dpi),
                label: "切换分辨率".to_string(),
            },
            BtnItem {
                id: BtnId::VddToggleFps,
                kind: BtnKind::Secondary,
                rect: mk_rect(448, 240, 132, 30, dpi),
                label: "切换帧率".to_string(),
            },
            BtnItem {
                id: BtnId::VddTogglePrivacy,
                kind: if vdd.privacy_mode {
                    BtnKind::AccentSoft
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(622, 240, 132, 30, dpi),
                label: if vdd.privacy_mode { "已开启" } else { "已关闭" }.to_string(),
            },
            BtnItem {
                id: BtnId::VddToggleAuto,
                kind: if vdd.auto_vdd {
                    BtnKind::AccentSoft
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(796, 240, 132, 30, dpi),
                label: if vdd.auto_vdd { "已开启" } else { "已关闭" }.to_string(),
            },
        ]);
        if vdd.attached && vdd.installed && !vdd.disabled {
            items.extend([
                BtnItem {
                    id: BtnId::VddPrimary,
                    kind: vdd_primary_kind,
                    rect: mk_rect(278, 352, 208, 38, dpi),
                    label: vdd_primary_label,
                },
                BtnItem {
                    id: BtnId::VddDetachAll,
                    kind: BtnKind::AccentSoft,
                    rect: mk_rect(496, 352, 208, 38, dpi),
                    label: "关闭全部".to_string(),
                },
                BtnItem {
                    id: BtnId::VddSecondaryRight,
                    kind: vdd_right_kind,
                    rect: mk_rect(714, 352, 210, 38, dpi),
                    label: vdd_right_label,
                },
            ]);
        } else {
            items.extend([
                BtnItem {
                    id: BtnId::VddPrimary,
                    kind: vdd_primary_kind,
                    rect: mk_rect(278, 352, 318, 38, dpi),
                    label: vdd_primary_label,
                },
                BtnItem {
                    id: BtnId::VddSecondaryRight,
                    kind: vdd_right_kind,
                    rect: mk_rect(606, 352, 318, 38, dpi),
                    label: vdd_right_label,
                },
            ]);
        }
        items.push(BtnItem {
            id: BtnId::Disconnect,
            kind: BtnKind::Secondary,
            rect: mk_rect(278, 542, 124, 34, dpi),
            label: "断开当前会话".to_string(),
        });
    }

    if page == 3 {
        items.extend([
            BtnItem {
                id: BtnId::CopyPhoneWs,
                kind: BtnKind::Secondary,
                rect: mk_rect(278, 264, 114, 32, dpi),
                label: "复制地址".to_string(),
            },
            BtnItem {
                id: BtnId::TailscalePrimary,
                kind: if ts.state == "Running" {
                    BtnKind::AccentSoft
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(626, 264, 114, 32, dpi),
                label: if ts.state == "Running" && !ts.ws_url.is_empty() {
                    "复制地址".to_string()
                } else if !ts.auth_url.is_empty() {
                    "网页登录".to_string()
                } else {
                    "登录组网".to_string()
                },
            },
            BtnItem {
                id: BtnId::TailscaleLogout,
                kind: if ts.state == "Running" {
                    BtnKind::Danger
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(750, 264, 94, 32, dpi),
                label: if ts.state == "Running" { "注销" } else { "刷新" }.to_string(),
            },
            BtnItem {
                id: BtnId::SaveWs,
                kind: BtnKind::Primary,
                rect: mk_rect(794, 376, 130, 38, dpi),
                label: "保存并重连".to_string(),
            },
        ]);
    }

    if page == 4 {
        items.extend([
            BtnItem {
                id: BtnId::ToggleLanPasswordless,
                kind: if state.lan_passwordless {
                    BtnKind::AccentSoft
                } else {
                    BtnKind::Secondary
                },
                rect: mk_rect(278, 238, 116, 32, dpi),
                label: if state.lan_passwordless { "免密已开" } else { "免密已关" }.to_string(),
            },
            BtnItem {
                id: BtnId::Disconnect,
                kind: BtnKind::Secondary,
                rect: mk_rect(626, 238, 128, 32, dpi),
                label: "断开当前会话".to_string(),
            },
            BtnItem {
                id: BtnId::InstallSvc,
                kind: BtnKind::Secondary,
                rect: mk_rect(274, 380, 132, 32, dpi),
                label: "配置自启".to_string(),
            },
            BtnItem {
                id: BtnId::HideTray,
                kind: BtnKind::Secondary,
                rect: mk_rect(448, 380, 132, 32, dpi),
                label: "隐藏托盘".to_string(),
            },
            BtnItem {
                id: BtnId::Quit,
                kind: BtnKind::Danger,
                rect: mk_rect(622, 380, 132, 32, dpi),
                label: "退出程序".to_string(),
            },
            BtnItem {
                id: BtnId::CopyDeviceId,
                kind: BtnKind::Secondary,
                rect: mk_rect(626, 548, 114, 32, dpi),
                label: "复制 ID".to_string(),
            },
        ]);
    }

    items
}

// ---- 左侧悬浮玻璃侧栏列表与工作区导航几何 ----
const SIDEBAR_LIST_TOP: i32 = 92;
const SIDEBAR_ROW_H: i32 = 42;
const SIDEBAR_VISIBLE_ROWS: usize = 8;

fn sidebar_row_rect(dpi: i32, slot: usize) -> RECT {
    mk_rect(
        20,
        SIDEBAR_LIST_TOP + (slot as i32) * SIDEBAR_ROW_H + 2,
        216,
        SIDEBAR_ROW_H - 4,
        dpi,
    )
}

fn sidebar_nav_rect(dpi: i32, nav_idx: usize) -> RECT {
    // nav_idx: 0 -> 本机被控 (tab 1), 1 -> 虚拟显示器 (tab 2), 2 -> 网络与中继 (tab 3), 3 -> 设置 (tab 4)
    mk_rect(25, 482 + (nav_idx as i32) * 43, 206, 37, dpi)
}

fn sidebar_entries_count(state: &WindowHandles) -> usize {
    // 顺序：仅展示其他局域网电脑 + 手动连接（不展示本机自身，符合「电脑不远控自己」逻辑）
    state.lan_devices.len() + 1
}

fn sidebar_entry_id(state: &WindowHandles, virtual_idx: usize) -> BtnId {
    if virtual_idx < state.lan_devices.len() {
        BtnId::LanRow(virtual_idx)
    } else {
        BtnId::SelectManualConnect
    }
}

fn rect_contains(rect: &RECT, x: i32, y: i32) -> bool {
    x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom
}

fn hit_test_sidebar_list(state: &WindowHandles, x: i32, y: i32) -> Option<BtnId> {
    if x > scale_px(SIDEBAR_W, state.dpi) {
        return None;
    }
    let total = sidebar_entries_count(state);
    for slot in 0..SIDEBAR_VISIBLE_ROWS {
        let v_idx = state.lan_scroll + slot;
        if v_idx >= total {
            break;
        }
        if rect_contains(&sidebar_row_rect(state.dpi, slot), x, y) {
            return Some(sidebar_entry_id(state, v_idx));
        }
    }
    None
}

fn hit_test_rail(x: i32, y: i32, dpi: i32) -> Option<usize> {
    if x > scale_px(SIDEBAR_W, dpi) {
        return None;
    }
    for i in 0..4usize {
        if rect_contains(&sidebar_nav_rect(dpi, i), x, y) {
            return Some(i + 1);
        }
    }
    None
}

fn hit_test_state(state: &WindowHandles, x: i32, y: i32) -> Option<BtnId> {
    if let Some(id) = hit_test_sidebar_list(state, x, y) {
        return Some(id);
    }
    state
        .buttons
        .iter()
        .find(|b| rect_contains(&b.rect, x, y))
        .map(|b| b.id)
}

fn select_lan_device(state: &mut WindowHandles, idx: usize) {
    // 切换前暂存当前设备的未提交输入密码，避免误串到其他设备
    if let Some(prev_idx) = state.lan_selected {
        if prev_idx != idx {
            if let Some(prev_host) = state.lan_devices.get(prev_idx).cloned() {
                let prev_prefs = get_device_prefs(state, &prev_host.device_id);
                if !effective_device_passwordless(&prev_host, &prev_prefs) {
                    let typed = get_hwnd_text(state.edit_remote_pwd);
                    state.device_draft_pwds.insert(prev_host.device_id, typed);
                }
            }
        }
    }
    let Some(host) = state.lan_devices.get(idx).cloned() else {
        return;
    };
    state.rail_tab = 0;
    state.manual_connect_mode = false;
    state.lan_selected = Some(idx);
    set_hwnd_text(state.edit_remote_target, &host.device_id);
    let prefs = get_device_prefs(state, &host.device_id);
    if let Some(secret) = resolved_device_secret(&host, &prefs) {
        set_hwnd_text(state.edit_remote_pwd, &secret);
    } else {
        let draft = state
            .device_draft_pwds
            .get(&host.device_id)
            .cloned()
            .unwrap_or_default();
        set_hwnd_text(state.edit_remote_pwd, &draft);
    }
    if let Some(ws) = host.local_ws_url() {
        state.signaling_url = ws;
    } else {
        state.signaling_url = state.default_signaling_url.clone();
    }
    state.buttons = rebuild_buttons(state);
    unsafe { sync_ws_edit(state) };
}

fn is_generic_android_name(name: &str, ip: &str) -> bool {
    let t = name.trim();
    t.is_empty()
        || t == ip
        || t.parse::<std::net::IpAddr>().is_ok()
        || t.starts_with("安卓手机")
        || t.starts_with("安卓设备")
}

fn lan_device_title(host: &lan_discovery::LanHost) -> String {
    let t = host.name.trim();
    if t.is_empty() || t == host.ip || t.parse::<std::net::IpAddr>().is_ok() {
        if host.is_android || host.phone_serial.is_some() {
            return "安卓手机".to_string();
        }
        format!("设备 {}", host.device_id.chars().take(8).collect::<String>())
    } else {
        t.to_string()
    }
}

unsafe fn sync_ws_edit(state: &WindowHandles) {
    if state.rail_tab == 3 {
        let _ = MoveWindow(
            state.edit_ws_url,
            scale_px(292, state.dpi),
            scale_px(384, state.dpi),
            scale_px(480, state.dpi),
            scale_px(22, state.dpi),
            true,
        );
        let _ = ShowWindow(state.edit_ws_url, SW_SHOW);
    } else {
        let _ = ShowWindow(state.edit_ws_url, SW_HIDE);
    }

    if state.rail_tab == 0 {
        if let Some(sel_idx) = state.lan_selected {
            let passwordless = state
                .lan_devices
                .get(sel_idx)
                .map(|h| {
                    let prefs = get_device_prefs(state, &h.device_id);
                    effective_device_passwordless(h, &prefs)
                })
                .unwrap_or(false);
            let _ = ShowWindow(state.edit_remote_target, SW_HIDE);
            if !passwordless {
                let _ = MoveWindow(
                    state.edit_remote_pwd,
                    scale_px(292, state.dpi),
                    scale_px(459, state.dpi),
                    scale_px(476, state.dpi),
                    scale_px(22, state.dpi),
                    true,
                );
                let _ = ShowWindow(state.edit_remote_pwd, SW_SHOW);
            } else {
                let _ = ShowWindow(state.edit_remote_pwd, SW_HIDE);
            }
        } else {
            let _ = MoveWindow(
                state.edit_remote_target,
                scale_px(292, state.dpi),
                scale_px(214, state.dpi),
                scale_px(444, state.dpi),
                scale_px(22, state.dpi),
                true,
            );
            let _ = MoveWindow(
                state.edit_remote_pwd,
                scale_px(292, state.dpi),
                scale_px(284, state.dpi),
                scale_px(444, state.dpi),
                scale_px(22, state.dpi),
                true,
            );
            let _ = ShowWindow(state.edit_remote_target, SW_SHOW);
            let _ = ShowWindow(state.edit_remote_pwd, SW_SHOW);
        }
    } else {
        let _ = ShowWindow(state.edit_remote_target, SW_HIDE);
        let _ = ShowWindow(state.edit_remote_pwd, SW_HIDE);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            paint_window(hwnd);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(hdc, COLORREF(COL_TEXT_1));
            SetBkColor(hdc, COLORREF(COL_SURFACE_2));
            let brush = UI_STATE.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .map(|s| s.edit_bg_brush)
                    .unwrap_or_else(|| GetSysColorBrush(windows::Win32::Graphics::Gdi::COLOR_WINDOW))
            });
            LRESULT(brush.0 as isize)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_mouse_move(hwnd, x, y);
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            handle_mouse_leave(hwnd);
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_mouse_down(hwnd, x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            handle_mouse_up(hwnd, x, y);
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let changed = UI_STATE.with(|cell| {
                let mut borrow = cell.borrow_mut();
                let Some(state) = borrow.as_mut() else {
                    return false;
                };
                let max = sidebar_entries_count(state).saturating_sub(SIDEBAR_VISIBLE_ROWS);
                let next = if delta < 0 {
                    (state.lan_scroll + 1).min(max)
                } else {
                    state.lan_scroll.saturating_sub(1)
                };
                if next != state.lan_scroll {
                    state.lan_scroll = next;
                    true
                } else {
                    false
                }
            });
            if changed {
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() && ScreenToClient(hwnd, &mut pt).as_bool() {
                    let over_clickable = UI_STATE.with(|cell| {
                        cell.borrow()
                            .as_ref()
                            .map(|s| {
                                hit_test_state(s, pt.x, pt.y).is_some()
                                    || hit_test_rail(pt.x, pt.y, s.dpi).is_some()
                            })
                            .unwrap_or(false)
                    });
                    if over_clickable {
                        if let Ok(hand) = LoadCursorW(HINSTANCE::default(), IDC_HAND) {
                            SetCursor(hand);
                            return LRESULT(1);
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_DPICHANGED => {
            let new_dpi = ((wparam.0 & 0xFFFF) as i32).max(96);
            let suggested = *(lparam.0 as *const RECT);
            UI_STATE.with(|cell| {
                if let Some(state) = cell.borrow_mut().as_mut() {
                    state.dpi = new_dpi;
                    state.fonts.destroy();
                    state.fonts = UiFonts::create(new_dpi);
                    state.buttons = rebuild_buttons(state);
                    SendMessageW(
                        state.edit_ws_url,
                        WM_SETFONT,
                        WPARAM(state.fonts.mono.0 as usize),
                        LPARAM(1),
                    );
                    SendMessageW(
                        state.edit_remote_target,
                        WM_SETFONT,
                        WPARAM(state.fonts.body.0 as usize),
                        LPARAM(1),
                    );
                    SendMessageW(
                        state.edit_remote_pwd,
                        WM_SETFONT,
                        WPARAM(state.fonts.body.0 as usize),
                        LPARAM(1),
                    );
                    sync_ws_edit(state);
                }
            });
            let _ = MoveWindow(
                hwnd,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                true,
            );
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_TIMER => {
            pump_tray_and_channels();
            LRESULT(0)
        }
        WM_APP_ACTIVATE_EXISTING => {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_COMMAND => LRESULT(0),
        WM_DISPLAYCHANGE => {
            dispatch_gui_action(GuiUserAction::DisplayTopologyChanged);
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn handle_mouse_move(hwnd: HWND, x: i32, y: i32) {
    let changed = UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return false;
        };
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
        let next = hit_test_state(state, x, y);
        let next_rail = hit_test_rail(x, y, state.dpi);
        if next != state.hovered || next_rail != state.rail_hover {
            state.hovered = next;
            state.rail_hover = next_rail;
            true
        } else {
            false
        }
    });
    if changed {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe fn handle_mouse_leave(hwnd: HWND) {
    let changed = UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return false;
        };
        state.tracking_mouse = false;
        if state.hovered.is_some() || state.pressed.is_some() || state.rail_hover.is_some() {
            state.hovered = None;
            state.pressed = None;
            state.rail_hover = None;
            true
        } else {
            false
        }
    });
    if changed {
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe fn handle_mouse_down(hwnd: HWND, x: i32, y: i32) {
    let rail_hit = UI_STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .and_then(|state| hit_test_rail(x, y, state.dpi))
    });
    let hit = UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return None;
        };
        let target = hit_test_state(state, x, y);
        if target.is_some() {
            state.pressed = target;
        }
        target
    });
    if hit.is_some() || rail_hit.is_some() {
        SetCapture(hwnd);
        let _ = InvalidateRect(hwnd, None, false);
    }
}

unsafe fn handle_mouse_up(hwnd: HWND, x: i32, y: i32) {
    let _ = ReleaseCapture();
    let (clicked, rail_clicked) = UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return (None, None);
        };
        let was_pressed = state.pressed.take();
        let released_over = hit_test_state(state, x, y);
        state.hovered = released_over;
        let clicked = if was_pressed.is_some() && was_pressed == released_over {
            was_pressed
        } else {
            None
        };
        let rail = hit_test_rail(x, y, state.dpi);
        if let Some(idx) = rail {
            if state.rail_tab != idx {
                state.rail_tab = idx;
                state.buttons = rebuild_buttons(state);
                sync_ws_edit(state);
            }
        }
        (clicked, rail)
    });
    let _ = InvalidateRect(hwnd, None, false);
    if rail_clicked.is_some() {
        return;
    }
    if let Some(btn) = clicked {
        execute_button_action(hwnd, btn);
    }
}

fn trigger_lan_scan(show_toast: bool) {
    let tx_opt = UI_STATE.with(|c| {
        let mut borrow = c.borrow_mut();
        if let Some(state) = borrow.as_mut() {
            if state.lan_scanning {
                return None;
            }
            state.lan_scanning = true;
            state.buttons = rebuild_buttons(state);
            let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
            Some(state.lan_tx.clone())
        } else {
            None
        }
    });
    if let Some(tx) = tx_opt {
        std::thread::spawn(move || {
            let hosts = scan_all_hosts();
            let _ = tx.send((hosts, show_toast));
        });
    }
}

/// 同时扫描电脑被控端（UDP 48899）与局域网里的安卓手机（ADB 5555），合并成一个设备列表。
fn scan_all_hosts() -> Vec<lan_discovery::LanHost> {
    std::thread::scope(|scope| {
        let pcs = scope.spawn(|| lan_discovery::scan(Duration::from_millis(900)));
        let phones = scope.spawn(lan_discovery::scan_phones);
        let mut udp_hosts = pcs.join().unwrap_or_default();
        let mut adb_phones = phones.join().unwrap_or_default();

        // 同 IP 的 UDP 安卓被控端与 ADB 手机互通真实设备名；
        // 若 ADB 当前未拿到真实型号（如未授权）但同 IP 的 UDP 安卓端已在线，则跳过未就绪的 ADB 重复项。
        let mut drop_adb = vec![false; adb_phones.len()];
        for (i, adb) in adb_phones.iter_mut().enumerate() {
            if let Some(udp) = udp_hosts
                .iter_mut()
                .find(|u| u.is_android && !u.ip.is_empty() && u.ip == adb.ip)
            {
                if is_generic_android_name(&adb.name, &adb.ip) && !is_generic_android_name(&udp.name, &udp.ip) {
                    adb.name = udp.name.clone();
                    if udp.ws_port > 0 {
                        drop_adb[i] = true;
                    }
                } else if is_generic_android_name(&udp.name, &udp.ip) && !is_generic_android_name(&adb.name, &adb.ip) {
                    udp.name = adb.name.clone();
                }
            }
        }
        for (i, adb) in adb_phones.into_iter().enumerate() {
            if !drop_adb[i] {
                udp_hosts.push(adb);
            }
        }
        udp_hosts
    })
}

fn execute_button_action(hwnd: HWND, btn: BtnId) {
    match btn {
        BtnId::CopyPairCode => {
            let code = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.pair_code.clone()));
            if let Some(code) = code {
                if StandaloneTrayBridge::copy_to_clipboard(&code).is_ok() {
                    set_inline_toast(&format!("已复制 6 位配对短码 {code}"), false);
                }
            }
        }
        BtnId::CopyInvite => {
            let invite = UI_STATE.with(|c| {
                c.borrow().as_ref().map(|s| {
                    if !s.tailscale.ws_url.is_empty() {
                        format!(
                            "pcremote://connect?ws={}&ts={}&id={}&pwd={}",
                            s.phone_ws_url, s.tailscale.ws_url, s.pair_code, s.password
                        )
                    } else {
                        format!(
                            "pcremote://connect?ws={}&id={}&pwd={}",
                            s.phone_ws_url, s.pair_code, s.password
                        )
                    }
                })
            });
            if let Some(invite) = invite {
                if StandaloneTrayBridge::copy_to_clipboard(&invite).is_ok() {
                    set_inline_toast("已复制手机连接口令（含公网/局域网地址）", false);
                }
            }
        }
        BtnId::TogglePwd => {
            UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    state.show_password = !state.show_password;
                    state.buttons = rebuild_buttons(state);
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                }
            });
        }
        BtnId::CopyPwd => {
            let pwd = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.password.clone()));
            if let Some(pwd) = pwd {
                if StandaloneTrayBridge::copy_to_clipboard(&pwd).is_ok() {
                    set_inline_toast("已复制临时连接密码", false);
                }
            }
        }
        BtnId::RotatePwd => dispatch_gui_action(GuiUserAction::RotatePassword),
        BtnId::CopyDeviceId => {
            let dev_id = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.device_id.clone()));
            if let Some(dev_id) = dev_id {
                if StandaloneTrayBridge::copy_to_clipboard(&dev_id).is_ok() {
                    set_inline_toast("已复制完整设备 ID", false);
                }
            }
        }
        BtnId::ConnectRemote => {
            // 选中的是安卓手机：直接拉起 scrcpy 投屏窗口（不走信令/密码流程）
            let phone = UI_STATE.with(|c| {
                c.borrow().as_ref().and_then(|s| {
                    if s.rail_tab == 0 {
                        s.lan_selected
                            .and_then(|i| s.lan_devices.get(i))
                            .and_then(|h| h.phone_serial.clone())
                    } else {
                        None
                    }
                })
            });
            if let Some(serial) = phone {
                let dir = std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                    .unwrap_or_default();
                let exe = dir.join("pc-client.exe");
                let mut cmd = std::process::Command::new(&exe);
                cmd.args(["--phone", serial.as_str(), "--size", "1080", "--fps", "60"])
                    .current_dir(&dir)
                    .creation_flags(0x08000000);
                match cmd.spawn() {
                    Ok(_) => set_inline_toast("正在打开手机投屏窗口…", false),
                    Err(err) => set_inline_toast(&format!("启动 pc-client 失败: {err}"), true),
                }
                return;
            }
            let data = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let s = borrow.as_mut()?;
                if s.rail_tab == 0 {
                    if let Some(sel_idx) = s.lan_selected {
                        if let Some(host) = s.lan_devices.get(sel_idx).cloned() {
                            let prefs = get_device_prefs(s, &host.device_id);
                            let pwd = resolved_device_secret(&host, &prefs)
                                .unwrap_or_else(|| get_hwnd_text(s.edit_remote_pwd));
                            // 若当前设备已开启免密但对方未广播局域网免密口令，把本次输入的密码仅保存到该设备
                            if prefs.passwordless_enabled && !pwd.trim().is_empty() && !host.passwordless {
                                let entry = s
                                    .device_prefs
                                    .entry(host.device_id.clone())
                                    .or_default();
                                entry.saved_password = pwd.trim().to_string();
                                save_device_prefs(&s.device_prefs);
                                s.buttons = rebuild_buttons(s);
                                unsafe { sync_ws_edit(s) };
                                let _ = unsafe { InvalidateRect(s.main_hwnd, None, false) };
                            }
                            let connect_ws = if host.is_android {
                                host.local_ws_url()
                                    .unwrap_or_else(|| s.signaling_url.clone())
                            } else {
                                s.signaling_url.clone()
                            };
                            return Some((
                                host.device_id.clone(),
                                pwd,
                                connect_ws,
                                Some(prefs),
                                true,
                                host.is_android,
                            ));
                        }
                    }
                }
                Some((
                    get_hwnd_text(s.edit_remote_target),
                    get_hwnd_text(s.edit_remote_pwd),
                    s.signaling_url.clone(),
                    s.device_prefs.get("__manual__").cloned(),
                    false,
                    false,
                ))
            });
            if let Some((target, password, ws_url, dev_prefs, is_lan_device, is_android_host)) = data {
                let target = target.trim().to_string();
                let password = password.trim().to_string();
                if target.is_empty() || password.is_empty() {
                    if is_lan_device {
                        set_inline_toast("当前设备未开启免密，请先输入验证码或在上方开启「免密连接」", true);
                    } else {
                        set_inline_toast("请填写伙伴设备 ID 和验证码", true);
                    }
                } else {
                    let dir = std::env::current_exe()
                        .ok()
                        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
                        .unwrap_or_default();
                    let exe = dir.join("pc-client.exe");
                    let mut cmd = std::process::Command::new(&exe);
                    cmd.args([ws_url, target, password])
                        .current_dir(&dir)
                        .creation_flags(0x08000000);
                    if is_android_host {
                        cmd.env("BLINKDESK_TARGET_ANDROID", "1");
                    }
                    if let Some(p) = dev_prefs {
                        if is_lan_device {
                            let (w, h, br, _) = p.quality_dims();
                            cmd.env("BLINKDESK_TARGET_FPS", p.target_fps.to_string())
                                .env("BLINKDESK_MAX_WIDTH", w.to_string())
                                .env("BLINKDESK_MAX_HEIGHT", h.to_string())
                                .env("BLINKDESK_BITRATE_KBPS", br.to_string())
                                .env(
                                    "BLINKDESK_AUDIO_ENABLED",
                                    if p.audio_enabled { "1" } else { "0" },
                                );
                        }
                        if !p.decode_gpu.trim().is_empty() {
                            cmd.env("BLINKDESK_DECODE_GPU", p.decode_gpu.trim());
                        }
                    }
                    match cmd.spawn() {
                        Ok(_) => set_inline_toast("已打开远程控制窗口", false),
                        Err(err) => set_inline_toast(&format!("启动 pc-client 失败: {err}"), true),
                    }
                }
            }
        }
        BtnId::DetectLan => trigger_lan_scan(true),
        BtnId::OpenPairing => crate::pair::open(),
        BtnId::LanRow(idx) => {
            UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    select_lan_device(state, idx);
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                }
            });
        }
        BtnId::SelectLocalHost => {
            UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    state.rail_tab = 1;
                    state.buttons = rebuild_buttons(state);
                    unsafe { sync_ws_edit(state) };
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                }
            });
        }
        BtnId::SelectManualConnect => {
            UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    if state.lan_selected.is_some() {
                        set_hwnd_text(state.edit_remote_target, "");
                        set_hwnd_text(state.edit_remote_pwd, "");
                    }
                    state.rail_tab = 0;
                    state.lan_selected = None;
                    state.manual_connect_mode = true;
                    state.signaling_url = state.default_signaling_url.clone();
                    state.buttons = rebuild_buttons(state);
                    unsafe { sync_ws_edit(state) };
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                }
            });
        }
        BtnId::QuickDevices | BtnId::QuickNetwork => {
            let target = match btn {
                BtnId::QuickDevices => 2,
                _ => 3,
            };
            UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    state.rail_tab = target;
                    state.buttons = rebuild_buttons(state);
                    unsafe { sync_ws_edit(state) };
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                }
            });
        }
        BtnId::ToggleLanPasswordless => {
            let toggled = UI_STATE.with(|c| {
                if let Some(state) = c.borrow_mut().as_mut() {
                    state.lan_passwordless = !state.lan_passwordless;
                    state.buttons = rebuild_buttons(state);
                    let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                    Some(state.lan_passwordless)
                } else {
                    None
                }
            });
            if let Some(enabled) = toggled {
                dispatch_gui_action(GuiUserAction::SetLanPasswordless(enabled));
                set_inline_toast(
                    if enabled {
                        "已开启本机局域网免密被控，仅建议在可信网络使用"
                    } else {
                        "已关闭本机局域网免密被控，其他设备连本机需验证码"
                    },
                    false,
                );
            }
        }
        BtnId::ToggleDevicePasswordless => {
            let msg = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let state = borrow.as_mut()?;
                let sel_idx = state.lan_selected?;
                let host = state.lan_devices.get(sel_idx)?.clone();
                let title = lan_device_title(&host);
                let new_val = {
                    let entry = state.device_prefs.entry(host.device_id.clone()).or_default();
                    entry.passwordless_enabled = !entry.passwordless_enabled;
                    entry.passwordless_enabled
                };
                save_device_prefs(&state.device_prefs);
                let prefs = get_device_prefs(state, &host.device_id);
                if let Some(secret) = resolved_device_secret(&host, &prefs) {
                    set_hwnd_text(state.edit_remote_pwd, &secret);
                } else {
                    let draft = state
                        .device_draft_pwds
                        .get(&host.device_id)
                        .cloned()
                        .unwrap_or_default();
                    set_hwnd_text(state.edit_remote_pwd, &draft);
                }
                state.buttons = rebuild_buttons(state);
                unsafe { sync_ws_edit(state) };
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                Some(if new_val {
                    if effective_device_passwordless(&host, &prefs) {
                        format!("已为「{title}」单独开启免密连接（不影响其他设备）")
                    } else {
                        format!("已为「{title}」开启免密：首次输入验证码连接后将自动记住")
                    }
                } else {
                    format!("已为「{title}」关闭免密连接，下次连接需输入验证码")
                })
            });
            if let Some(text) = msg {
                set_inline_toast(&text, false);
            }
        }
        BtnId::CycleDeviceFps => {
            let msg = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let state = borrow.as_mut()?;
                let sel_idx = state.lan_selected?;
                let host = state.lan_devices.get(sel_idx)?.clone();
                let title = lan_device_title(&host);
                let next_fps = {
                    let entry = state.device_prefs.entry(host.device_id.clone()).or_default();
                    entry.target_fps = match entry.target_fps {
                        0 => 60,
                        60 => 120,
                        120 => 144,
                        144 => 240,
                        _ => 0,
                    };
                    entry.target_fps
                };
                save_device_prefs(&state.device_prefs);
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                Some(if next_fps == 0 {
                    format!("「{title}」已设为跟随被控端帧率")
                } else {
                    format!("「{title}」独立目标帧率已设为 {next_fps} fps")
                })
            });
            if let Some(text) = msg {
                set_inline_toast(&text, false);
            }
        }
        BtnId::CycleDeviceQuality => {
            let msg = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let state = borrow.as_mut()?;
                let sel_idx = state.lan_selected?;
                let host = state.lan_devices.get(sel_idx)?.clone();
                let title = lan_device_title(&host);
                let label = {
                    let entry = state.device_prefs.entry(host.device_id.clone()).or_default();
                    entry.quality_preset = (entry.quality_preset + 1) % 3;
                    entry.quality_dims().3
                };
                save_device_prefs(&state.device_prefs);
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                Some(format!("「{title}」独立画质预设已切换为 {label}"))
            });
            if let Some(text) = msg {
                set_inline_toast(&text, false);
            }
        }
        BtnId::ToggleDeviceAudio => {
            let msg = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let state = borrow.as_mut()?;
                let sel_idx = state.lan_selected?;
                let host = state.lan_devices.get(sel_idx)?.clone();
                let title = lan_device_title(&host);
                let enabled = {
                    let entry = state.device_prefs.entry(host.device_id.clone()).or_default();
                    entry.audio_enabled = !entry.audio_enabled;
                    entry.audio_enabled
                };
                save_device_prefs(&state.device_prefs);
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                Some(if enabled {
                    format!("「{title}」已开启远端声音同步")
                } else {
                    format!("「{title}」已设为静音连接（不影响其他设备）")
                })
            });
            if let Some(text) = msg {
                set_inline_toast(&text, false);
            }
        }
        BtnId::CycleDeviceDecodeGpu => {
            let msg = UI_STATE.with(|c| {
                let mut borrow = c.borrow_mut();
                let state = borrow.as_mut()?;
                if state.local_decode_gpus.is_empty() {
                    return None;
                }
                let (pref_key, target_label) = if let Some(sel_idx) = state.lan_selected {
                    if let Some(host) = state.lan_devices.get(sel_idx).cloned() {
                        (host.device_id.clone(), format!("「{}」", lan_device_title(&host)))
                    } else {
                        ("__manual__".to_string(), "手动连接".to_string())
                    }
                } else {
                    ("__manual__".to_string(), "手动连接".to_string())
                };
                let next_choice = {
                    let entry = state.device_prefs.entry(pref_key).or_default();
                    let next = next_local_decode_gpu(&state.local_decode_gpus, &entry.decode_gpu).clone();
                    entry.decode_gpu = next.key.clone();
                    next
                };
                save_device_prefs(&state.device_prefs);
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
                Some(format!("{target_label} 本机解码已设：{}", next_choice.full_desc))
            });
            if let Some(text) = msg {
                set_inline_toast(&text, false);
            }
        }
        BtnId::CopyPhoneWs => {
            let ws = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.phone_ws_url.clone()));
            if let Some(ws) = ws {
                if StandaloneTrayBridge::copy_to_clipboard(&ws).is_ok() {
                    set_inline_toast(&format!("已复制手机接入地址 {ws}"), false);
                }
            }
        }
        BtnId::SaveWs => {
            let edit_hwnd = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.edit_ws_url));
            if let Some(edit_hwnd) = edit_hwnd {
                let url = get_hwnd_text(edit_hwnd).trim().to_string();
                if url.starts_with("ws://") || url.starts_with("wss://") {
                    dispatch_gui_action(GuiUserAction::SaveSignalingUrl(url));
                    set_inline_toast("信令地址已保存至 agent.toml 并正在重连", false);
                } else {
                    set_inline_toast("信令地址需以 ws:// 或 wss:// 开头", true);
                }
            }
        }
        BtnId::TailscalePrimary => {
            let (state, ws_url, auth_url) = UI_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.tailscale.state.clone(), s.tailscale.ws_url.clone(), s.tailscale.auth_url.clone()))
                    .unwrap_or_default()
            });
            if state == "Running" && !ws_url.is_empty() {
                if StandaloneTrayBridge::copy_to_clipboard(&ws_url).is_ok() {
                    set_inline_toast(&format!("已复制 Tailscale 公网接入地址 {ws_url}"), false);
                }
            } else if !auth_url.is_empty() {
                open_browser_url(&auth_url);
                set_inline_toast("已在浏览器打开 Tailscale 登录页，请完成授权", false);
            } else {
                dispatch_gui_action(GuiUserAction::TailscaleLogin);
                set_inline_toast("正在请求 Tailscale 登录链接…", false);
            }
        }
        BtnId::TailscaleLogout => {
            let state = UI_STATE.with(|c| c.borrow().as_ref().map(|s| s.tailscale.state.clone()).unwrap_or_default());
            if state == "Running" {
                dispatch_gui_action(GuiUserAction::TailscaleLogout);
                set_inline_toast("正在退出当前 Tailscale 账号…", false);
            } else {
                dispatch_gui_action(GuiUserAction::TailscaleLogin);
            }
        }
        BtnId::VddCycleRes => dispatch_gui_action(GuiUserAction::CycleVddResolution),
        BtnId::VddToggleFps => dispatch_gui_action(GuiUserAction::ToggleVddFps),
        BtnId::VddTogglePrivacy => dispatch_gui_action(GuiUserAction::ToggleVddPrivacy),
        BtnId::VddToggleAuto => dispatch_gui_action(GuiUserAction::ToggleAutoVdd),
        BtnId::VddPrimary => {
            let (installed, disabled) = UI_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.vdd.installed, s.vdd.disabled))
                    .unwrap_or((false, false))
            });
            if !installed {
                dispatch_gui_action(GuiUserAction::InstallVddDriver);
            } else if disabled {
                dispatch_gui_action(GuiUserAction::EnableVddDriver);
            } else {
                dispatch_gui_action(GuiUserAction::CreateVirtualDisplay);
            }
        }
        BtnId::VddDetachAll => dispatch_gui_action(GuiUserAction::DetachAllVirtualDisplays),
        BtnId::VddSecondaryRight => {
            let (installed, restart_required) = UI_STATE.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|s| (s.vdd.installed, s.vdd.restart_required))
                    .unwrap_or((false, false))
            });
            if restart_required {
                let answer = unsafe {
                    MessageBoxW(
                        hwnd,
                        w!("虚拟屏驱动已安装，需重启电脑一次才能生效。\n\n现在重启？"),
                        w!("确认重启"),
                        MB_YESNO | MB_ICONQUESTION,
                    )
                };
                if answer == IDYES {
                    dispatch_gui_action(GuiUserAction::RebootPc);
                }
            } else if installed {
                dispatch_gui_action(GuiUserAction::UninstallVddDriver);
            } else {
                dispatch_gui_action(GuiUserAction::RefreshVddStatus);
                set_inline_toast("已刷新虚拟显示器驱动状态", false);
            }
        }
        BtnId::Disconnect => {
            dispatch_gui_action(GuiUserAction::DisconnectSession);
            set_inline_toast("已请求断开当前远程会话", false);
        }
        BtnId::InstallSvc => launch_service_install_uac(hwnd),
        BtnId::HideTray => unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        },
        BtnId::Quit => {
            dispatch_gui_action(GuiUserAction::Quit);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

fn set_inline_toast(text: &str, is_error: bool) {
    UI_STATE.with(|c| {
        if let Some(state) = c.borrow_mut().as_mut() {
            state.toast = Some(ToastBanner {
                text: text.to_string(),
                is_error,
                expires_at: Instant::now() + Duration::from_millis(3800),
            });
            let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
        }
    });
}

fn dispatch_gui_action(act: GuiUserAction) {
    ACTION_CB.with(|cell| {
        if let Some(cb) = cell.borrow_mut().as_mut() {
            cb(act);
        }
    });
}

fn pump_tray_and_channels() {
    let mut pending_cmds = Vec::new();
    let mut pending_actions = Vec::new();
    let mut show_wnd = None;
    let mut destroy_wnd = None;
    let mut copy_invite_payload = None;
    let mut lan_toast: Option<(String, bool)> = None;

    UI_STATE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return;
        };

        if let Some(t) = state.toast.as_ref() {
            if Instant::now() >= t.expires_at {
                state.toast = None;
                let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
            }
        }

        while let Ok((hosts, notify)) = state.lan_rx.try_recv() {
            state.lan_scanning = false;
            let prev_id = state
                .lan_selected
                .and_then(|i| state.lan_devices.get(i))
                .map(|h| h.device_id.clone());
            // 过滤掉本机自身（本机已在左侧固定有「本机」独立入口，避免重复列出），并同步缓存/恢复真实设备名称
            let mut prefs_dirty = false;
            let mut merged: Vec<_> = hosts
                .into_iter()
                .filter(|h| h.device_id != state.device_id)
                .collect();
            for h in &mut merged {
                if !is_generic_android_name(&h.name, &h.ip) {
                    let entry = state.device_prefs.entry(h.device_id.clone()).or_default();
                    if entry.cached_name != h.name {
                        entry.cached_name = h.name.clone();
                        prefs_dirty = true;
                    }
                } else if let Some(cached) = state
                    .device_prefs
                    .get(&h.device_id)
                    .map(|p| p.cached_name.clone())
                    .filter(|n| !is_generic_android_name(n, &h.ip))
                {
                    h.name = cached;
                }
            }
            if prefs_dirty {
                save_device_prefs(&state.device_prefs);
            }
            // 无线调试（ADB）手机排最前：点「发起远程控制」直接走 MediaCodec 直连的极速引擎
            merged.sort_by_key(|h| if h.phone_serial.is_some() { 0 } else { 1 });
            state.lan_devices = merged;
            state.lan_scroll = 0;

            if let Some(prev) = prev_id {
                if let Some(pos) = state.lan_devices.iter().position(|h| h.device_id == prev) {
                    select_lan_device(state, pos);
                } else if !state.lan_devices.is_empty() && state.rail_tab == 0 && !state.manual_connect_mode {
                    select_lan_device(state, 0);
                } else {
                    state.lan_selected = None;
                    state.buttons = rebuild_buttons(state);
                    unsafe { sync_ws_edit(state) };
                }
            } else if !state.lan_devices.is_empty() && state.rail_tab == 0 && !state.manual_connect_mode {
                // 首次启动发现局域网设备时自动高亮第一台，打开即与 UU 远程一致可直接点「发起远程控制」
                select_lan_device(state, 0);
            } else {
                state.buttons = rebuild_buttons(state);
                unsafe { sync_ws_edit(state) };
            }

            if notify {
                if state.lan_devices.is_empty() {
                    lan_toast = Some((
                        "未发现其他局域网设备，请确认对方已运行 BlinkDesk".to_string(),
                        true,
                    ));
                } else {
                    lan_toast = Some((
                        format!("已发现 {} 台局域网设备，点击左侧设备即可连接", state.lan_devices.len()),
                        false,
                    ));
                }
            }
            let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
        }

        while let Ok(cmd) = state.ui_rx.try_recv() {
            if let Some(tray) = state.tray_handle.as_ref() {
                tray.apply_tray_command(&cmd);
            }
            pending_cmds.push(cmd);
        }

        if let Some(tray) = state.tray_handle.as_ref() {
            if let Some(menu_id) = tray.poll_menu_or_click() {
                match menu_id.as_str() {
                    "open" => show_wnd = Some(state.main_hwnd),
                    "copy_invite" => {
                        copy_invite_payload = Some(if !state.tailscale.ws_url.is_empty() {
                            format!(
                                "pcremote://connect?ws={}&ts={}&id={}&pwd={}",
                                state.phone_ws_url, state.tailscale.ws_url, state.pair_code, state.password
                            )
                        } else {
                            format!(
                                "pcremote://connect?ws={}&id={}&pwd={}",
                                state.phone_ws_url, state.pair_code, state.password
                            )
                        });
                    }
                    "toggle_vdd" => pending_actions.push(GuiUserAction::ToggleVirtualDisplay),
                    "rotate_pwd" => pending_actions.push(GuiUserAction::RotatePassword),
                    "disconnect" => pending_actions.push(GuiUserAction::DisconnectSession),
                    "quit" => {
                        pending_actions.push(GuiUserAction::Quit);
                        destroy_wnd = Some(state.main_hwnd);
                    }
                    _ => {}
                }
            }
        }

        if !pending_cmds.is_empty() {
            for cmd in pending_cmds {
                match cmd {
                    TrayUiCommand::UpdateDisplayCode(id) => state.device_id = id,
                    TrayUiCommand::UpdatePassword(pwd) => state.password = pwd,
                    TrayUiCommand::UpdateStatusText(st) => {
                        state.link_active = st.contains("待命") || st.contains("已连接");
                        if !st.contains("已连接") {
                            state.active_stream_screen = None;
                        }
                        state.status_text = st;
                        state.buttons = rebuild_buttons(state);
                    }
                    TrayUiCommand::UpdateActiveStreamScreen(screen) => {
                        state.active_stream_screen = screen;
                        state.buttons = rebuild_buttons(state);
                    }
                    TrayUiCommand::NotifyToast(title, body) => {
                        let err = title.contains("拒绝") || title.contains("锁定") || title.contains("失败");
                        state.toast = Some(ToastBanner {
                            text: format!("{title}：{body}"),
                            is_error: err,
                            expires_at: Instant::now() + Duration::from_millis(4200),
                        });
                    }
                    TrayUiCommand::UpdateTailscaleStatus {
                        enabled,
                        state: ts_state,
                        auth_url,
                        ip4,
                        ws_url,
                        error,
                    } => {
                        state.tailscale = TailscaleUiModel {
                            enabled,
                            state: ts_state,
                            auth_url,
                            ip4,
                            ws_url,
                            error,
                        };
                        state.buttons = rebuild_buttons(state);
                    }
                    TrayUiCommand::UpdateVddStatus {
                        summary,
                        installed,
                        disabled,
                        restart_required,
                        attached,
                        count,
                        privacy_mode,
                        auto_vdd,
                        width,
                        height,
                        fps,
                    } => {
                        state.vdd = VddUiModel {
                            summary,
                            installed,
                            disabled,
                            restart_required,
                            attached,
                            count,
                            privacy_mode,
                            auto_vdd,
                            width,
                            height,
                            fps,
                        };
                        state.buttons = rebuild_buttons(state);
                    }
                    TrayUiCommand::UpdateTooltip(_) => {}
                }
            }
            let _ = unsafe { InvalidateRect(state.main_hwnd, None, false) };
        }
    });

    if let Some((msg, err)) = lan_toast {
        set_inline_toast(&msg, err);
    }
    if let Some(invite) = copy_invite_payload {
        if StandaloneTrayBridge::copy_to_clipboard(&invite).is_ok() {
            set_inline_toast("已从托盘复制手机连接口令", false);
        }
    }
    for act in pending_actions {
        dispatch_gui_action(act);
    }
    if let Some(hwnd) = show_wnd {
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
        }
    }
    if let Some(hwnd) = destroy_wnd {
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }
}

unsafe fn paint_window(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let cw = (client.right - client.left).max(1);
    let ch = (client.bottom - client.top).max(1);

    let mem_dc = CreateCompatibleDC(hdc);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: cw,
            biHeight: -ch, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mem_bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
        .unwrap_or_default();
    let old_bmp = SelectObject(mem_dc, mem_bmp);

    if !bits_ptr.is_null() {
        PAINT_DIB.with(|c| {
            c.set(Some(ActiveDib {
                ptr: bits_ptr as *mut u32,
                w: cw,
                h: ch,
            }))
        });
        let bg_px = colorref_to_dib(COL_BG);
        let slice = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (cw * ch) as usize);
        slice.fill(bg_px);
        paint_liquid_ambient_backdrop(slice, cw, ch);
    } else {
        let bg_brush = CreateSolidBrush(COLORREF(COL_BG));
        FillRect(mem_dc, &client, bg_brush);
        let _ = DeleteObject(bg_brush);
    }
    SetBkMode(mem_dc, TRANSPARENT);

    UI_STATE.with(|cell| {
        let borrow = cell.borrow();
        let Some(state) = borrow.as_ref() else {
            return;
        };
        let dpi = state.dpi;
        let sc = |v: i32| scale_px(v, dpi);
        let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

        // 1. 左侧悬浮液态玻璃侧栏（22px 大圆角 GlassCard，浮于柔和环境折射底盘之上）
        draw_glass_card(
            mem_dc,
            r(12, 12, 232, LOGICAL_H - 24),
            sc(22),
            COL_SIDEBAR,
            0.74,
            COL_BORDER,
            0.90,
            0.05,
        );

        // 左上角品牌标识（方案 5 图标 + BlinkDesk + GLASS 胶囊）
        if !state.brand_icon.is_invalid() {
            let sz = sc(24);
            let _ = DrawIconEx(
                mem_dc,
                sc(24),
                sc(24),
                state.brand_icon,
                sz,
                sz,
                0,
                HBRUSH::default(),
                DI_NORMAL,
            );
        } else {
            draw_brand_mark(mem_dc, sc(24), sc(24), sc(24));
        }
        draw_text_rect(
            mem_dc,
            state.fonts.section,
            "BlinkDesk",
            r(56, 23, 148, 24),
            COL_TEXT_1,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // 左侧「局域网设备」标题行（右侧放置胶囊「扫描刷新」按钮）
        let dev_header = if state.lan_devices.is_empty() {
            "局域网设备".to_string()
        } else {
            format!("我的设备 ({})", state.lan_devices.len())
        };
        draw_text_rect(
            mem_dc,
            state.fonts.small,
            &dev_header,
            r(24, 61, 132, 22),
            COL_TEXT_2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        // 左侧设备列表（仅展示其他局域网设备 + 手动连接）
        let total_entries = sidebar_entries_count(state);
        for slot in 0..SIDEBAR_VISIBLE_ROWS {
            let v_idx = state.lan_scroll + slot;
            if v_idx >= total_entries {
                break;
            }
            let row = sidebar_row_rect(dpi, slot);
            let entry_id = sidebar_entry_id(state, v_idx);
            let is_selected = state.rail_tab == 0
                && match entry_id {
                    BtnId::LanRow(i) => state.lan_selected == Some(i),
                    BtnId::SelectManualConnect => state.lan_selected.is_none(),
                    _ => false,
                };
            let is_hovered = state.hovered == Some(entry_id);

            if is_selected {
                draw_round_card(mem_dc, row, sc(12), COL_SIDEBAR_ACTIVE, COL_ACCENT_BORDER);
                let ind = RECT {
                    left: row.left + sc(4),
                    top: row.top + sc(8),
                    right: row.left + sc(7),
                    bottom: row.bottom - sc(8),
                };
                draw_round_card(mem_dc, ind, sc(2), COL_ACCENT, COL_ACCENT);
            } else if is_hovered {
                draw_round_card(mem_dc, row, sc(12), COL_SIDEBAR_HOVER, COL_SIDEBAR_HOVER);
            }

            let cy = (row.top + row.bottom) / 2;
            match entry_id {
                BtnId::LanRow(idx) => {
                    let host = &state.lan_devices[idx];
                    let is_phone = host.phone_serial.is_some() || host.is_android;
                    draw_device_circle_badge(
                        mem_dc,
                        row.left + sc(20),
                        cy,
                        sc(12),
                        is_selected,
                        is_phone,
                        dpi,
                    );
                    let title = lan_device_title(host);
                    draw_text_rect(
                        mem_dc,
                        if is_selected { state.fonts.body_bold } else { state.fonts.body },
                        &title,
                        RECT {
                            left: row.left + sc(38),
                            top: row.top,
                            right: row.right - sc(46),
                            bottom: row.bottom,
                        },
                        if is_selected { COL_ACCENT } else { COL_TEXT_1 },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                    );
                    let dev_prefs = get_device_prefs(state, &host.device_id);
                    let dev_pwless = !is_phone && effective_device_passwordless(host, &dev_prefs);
                    let badge_txt = if host.phone_serial.is_some() {
                        "极速"
                    } else if is_phone {
                        "手机"
                    } else if dev_pwless {
                        "免密"
                    } else {
                        "LAN"
                    };
                    let badge_rect = RECT {
                        left: row.right - sc(42),
                        top: cy - sc(9),
                        right: row.right - sc(8),
                        bottom: cy + sc(9),
                    };
                    let (b_bg, b_bd, b_fg) = if is_phone {
                        (COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
                    } else if dev_pwless {
                        (COL_GREEN_SOFT, COL_GREEN_BORDER, COL_GREEN)
                    } else {
                        (COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
                    };
                    draw_round_card(mem_dc, badge_rect, sc(9), b_bg, b_bd);
                    draw_text_rect(
                        mem_dc,
                        state.fonts.small,
                        badge_txt,
                        badge_rect,
                        b_fg,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                BtnId::SelectManualConnect => {
                    draw_dot(
                        mem_dc,
                        row.left + sc(20),
                        cy,
                        sc(11),
                        if is_selected { COL_ACCENT } else { COL_SURFACE_2 },
                    );
                    draw_text_rect(
                        mem_dc,
                        state.fonts.body_bold,
                        "+",
                        RECT {
                            left: row.left + sc(9),
                            top: cy - sc(11),
                            right: row.left + sc(31),
                            bottom: cy + sc(10),
                        },
                        if is_selected { 0x00FFFFFF } else { COL_ACCENT },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                    draw_text_rect(
                        mem_dc,
                        if is_selected { state.fonts.body_bold } else { state.fonts.body },
                        "手动连接电脑",
                        RECT {
                            left: row.left + sc(38),
                            top: row.top,
                            right: row.right - sc(8),
                            bottom: row.bottom,
                        },
                        if is_selected { COL_ACCENT } else { COL_TEXT_2 },
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
                _ => {}
            }
        }

        // 左侧底部工作区：LiquidGlass 冰晶悬浮坞 + 图标徽章 + 实时状态微胶囊
        draw_glass_card(
            mem_dc,
            r(18, 448, 220, 210),
            sc(18),
            COL_SURFACE,
            0.46,
            COL_BORDER,
            0.88,
            0.03,
        );
        draw_dot(mem_dc, sc(31), sc(466), sc(3), COL_ACCENT);
        draw_text_rect(
            mem_dc,
            state.fonts.small,
            "工作区",
            r(40, 456, 86, 20),
            COL_TEXT_2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        draw_round_card(mem_dc, r(170, 457, 60, 18), sc(9), COL_SURFACE_2, COL_BORDER);
        draw_text_rect(
            mem_dc,
            state.fonts.small,
            "控制中心",
            r(170, 456, 60, 19),
            COL_TEXT_3,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );

        let vdd_mounted = state.vdd.attached && state.vdd.installed && !state.vdd.disabled;
        let ts_ready = !state.tailscale.ip4.is_empty();
        let nav_items: [(usize, usize, &str); 4] = [
            (1, 0, "本机被控"),
            (2, 1, "虚拟显示器"),
            (3, 2, "网络与中继"),
            (4, 3, "设置"),
        ];
        for (idx, (tab_id, icon_kind, label)) in nav_items.iter().enumerate() {
            let nr = sidebar_nav_rect(dpi, idx);
            let active = state.rail_tab == *tab_id;
            let hovered = state.rail_hover == Some(*tab_id);
            let cy = (nr.top + nr.bottom) / 2;

            if active {
                draw_glass_card(mem_dc, nr, sc(14), COL_ACCENT, 0.17, COL_ACCENT, 0.62, 0.04);
                let ind = RECT {
                    left: nr.left + sc(4),
                    top: nr.top + sc(9),
                    right: nr.left + sc(7),
                    bottom: nr.bottom - sc(9),
                };
                draw_round_card(mem_dc, ind, sc(2), COL_ACCENT, COL_ACCENT);
            } else if hovered {
                draw_glass_card(mem_dc, nr, sc(14), COL_SURFACE, 0.88, COL_ACCENT_BORDER, 0.88, 0.03);
            } else {
                draw_glass_card(mem_dc, nr, sc(14), COL_SURFACE, 0.72, COL_BORDER, 0.76, 0.02);
            }

            // 左侧圆角晶透图标徽章 (22x22)
            let icon_box = RECT {
                left: nr.left + sc(12),
                top: cy - sc(11),
                right: nr.left + sc(34),
                bottom: cy + sc(11),
            };
            let (chip_bg, chip_bd, icon_col) = if active {
                (COL_ACCENT, COL_ACCENT, 0x00FFFFFF)
            } else if hovered {
                (COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
            } else {
                match *icon_kind {
                    0 => (COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT),
                    1 => (COL_GREEN_SOFT, COL_GREEN_BORDER, COL_GREEN),
                    2 => (0x00FFF0F3, 0x00FFC9D1, 0x00FF6478), // 柔和晴空靛紫芯片 + 亮紫蓝图标
                    _ => (COL_SURFACE_2, COL_BORDER, COL_TEXT_2),
                }
            };
            draw_round_card(mem_dc, icon_box, sc(8), chip_bg, chip_bd);
            draw_rail_icon(mem_dc, *icon_kind, icon_box, icon_col, dpi);

            draw_text_rect(
                mem_dc,
                if active || hovered { state.fonts.body_bold } else { state.fonts.body },
                label,
                RECT {
                    left: nr.left + sc(42),
                    top: nr.top,
                    right: nr.right - sc(54),
                    bottom: nr.bottom,
                },
                if active { COL_HERO_INK } else { COL_TEXT_1 },
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );

            // 右侧状态微胶囊 / 轻箭头
            let pill_rect = RECT {
                left: nr.right - sc(50),
                top: cy - sc(9),
                right: nr.right - sc(9),
                bottom: cy + sc(9),
            };
            match *tab_id {
                1 => {
                    let (pt, pbg, pbd, pfg) = if state.active_stream_screen.is_some() {
                        ("被控中", COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
                    } else if state.link_active {
                        ("就绪", COL_GREEN_SOFT, COL_GREEN_BORDER, COL_GREEN)
                    } else {
                        ("待命", COL_SURFACE_2, COL_BORDER, COL_TEXT_3)
                    };
                    draw_round_card(mem_dc, pill_rect, sc(9), pbg, pbd);
                    draw_text_rect(mem_dc, state.fonts.small, pt, pill_rect, pfg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                2 => {
                    let (pt, pbg, pbd, pfg) = if vdd_mounted {
                        ("已挂载", COL_GREEN_SOFT, COL_GREEN_BORDER, COL_GREEN)
                    } else {
                        ("VDD", COL_SURFACE_2, COL_BORDER, COL_TEXT_3)
                    };
                    draw_round_card(mem_dc, pill_rect, sc(9), pbg, pbd);
                    draw_text_rect(mem_dc, state.fonts.small, pt, pill_rect, pfg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                3 => {
                    let (pt, pbg, pbd, pfg) = if ts_ready {
                        ("已组网", COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
                    } else {
                        ("通道", COL_SURFACE_2, COL_BORDER, COL_TEXT_3)
                    };
                    draw_round_card(mem_dc, pill_rect, sc(9), pbg, pbd);
                    draw_text_rect(mem_dc, state.fonts.small, pt, pill_rect, pfg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                }
                _ => {
                    draw_text_rect(
                        mem_dc,
                        state.fonts.body_bold,
                        "›",
                        RECT {
                            left: nr.right - sc(26),
                            top: nr.top - sc(1),
                            right: nr.right - sc(10),
                            bottom: nr.bottom,
                        },
                        if active || hovered { COL_ACCENT } else { COL_TEXT_3 },
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        }

        // 2. 右侧悬浮胶囊玻璃状态顶栏（x=258..944, y=12..54, 彻底摆脱生硬直边分割线）
        draw_glass_card(
            mem_dc,
            r(CONTENT_X, 12, CONTENT_W, 42),
            sc(21),
            COL_SURFACE,
            0.76,
            COL_BORDER,
            0.90,
            0.05,
        );
        draw_dot(mem_dc, sc(CONTENT_X + 18), sc(33), sc(4), COL_GREEN);
        let top_status = if let Some(scr) = state.active_stream_screen.as_deref() {
            format!("正在被控 · {scr}")
        } else {
            state.status_text.clone()
        };
        draw_text_rect(
            mem_dc,
            state.fonts.small,
            &top_status,
            r(CONTENT_X + 30, 21, 418, 24),
            COL_TEXT_2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
        );

        // 3. 右侧主内容区
        let page = state.rail_tab;
        if page == 0 {
            if let Some(sel_idx) = state.lan_selected {
                if let Some(host) = state.lan_devices.get(sel_idx) {
                    paint_lan_device_view(mem_dc, state, host, dpi);
                }
            } else {
                paint_manual_connect_view(mem_dc, state, dpi);
            }
        } else if page == 1 {
            paint_local_host_view(mem_dc, state, dpi);
        } else if page == 2 {
            paint_vdd_page(mem_dc, state, dpi);
        } else if page == 3 {
            paint_network_page(mem_dc, state, dpi);
        } else {
            paint_settings_page(mem_dc, state, dpi);
        }

        // 底部轻提示条（Toast）
        if let Some(toast) = state.toast.as_ref() {
            let (t_bg, t_bd, t_fg) = if toast.is_error {
                (COL_DANGER_SOFT, COL_DANGER_BORDER, COL_DANGER)
            } else {
                (COL_ACCENT_SOFT, COL_ACCENT_BORDER, COL_ACCENT)
            };
            draw_round_card(mem_dc, r(CONTENT_X, 624, CONTENT_W, 32), sc(8), t_bg, t_bd);
            draw_text_rect(
                mem_dc,
                state.fonts.small,
                &toast.text,
                r(CONTENT_X + 14, 624, CONTENT_W - 28, 32),
                t_fg,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        // 绘制所有交互按钮
        for b in &state.buttons {
            let is_pressed = state.pressed == Some(b.id);
            let is_hovered = state.hovered == Some(b.id);
            let font = if (b.rect.bottom - b.rect.top) < scale_px(32, dpi) {
                state.fonts.small
            } else {
                state.fonts.body_bold
            };
            draw_button(mem_dc, font, b, is_hovered, is_pressed, dpi);
        }
    });

    let _ = GdiFlush();
    PAINT_DIB.with(|c| c.set(None));
    let _ = BitBlt(hdc, 0, 0, cw, ch, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old_bmp);
    let _ = DeleteObject(mem_bmp);
    let _ = DeleteDC(mem_dc);
    let _ = EndPaint(hwnd, &ps);
}

unsafe fn paint_mint_pill(hdc: HDC, font: HFONT, x: i32, y: i32, w: i32, label: &str, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let pill = mk_rect(x, y, w, 24, dpi);
    draw_round_card(hdc, pill, sc(12), COL_GREEN_SOFT, COL_GREEN_BORDER);
    draw_dot(hdc, pill.left + sc(11), (pill.top + pill.bottom) / 2, sc(3), COL_GREEN);
    draw_text_rect(
        hdc,
        font,
        label,
        RECT {
            left: pill.left + sc(19),
            top: pill.top,
            right: pill.right - sc(6),
            bottom: pill.bottom,
        },
        COL_GREEN,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
}

unsafe fn paint_bento_kpi_tile(
    hdc: HDC,
    state: &WindowHandles,
    id: BtnId,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    eyebrow: &str,
    big_value: &str,
    pill_txt: &str,
    pill_active: bool,
    dpi: i32,
) {
    let sc = |v: i32| scale_px(v, dpi);
    let rect = mk_rect(x, y, w, h, dpi);
    let hovered = state.hovered == Some(id);
    let radius = sc(20);
    let fill = if hovered { COL_SURFACE_2 } else { COL_SURFACE };
    let border = if hovered { COL_ACCENT_BORDER } else { COL_BORDER };
    draw_round_card(hdc, rect, radius, fill, border);

    draw_text_rect(
        hdc,
        state.fonts.small,
        eyebrow,
        RECT {
            left: rect.left + sc(14),
            top: rect.top + sc(10),
            right: rect.right - sc(14),
            bottom: rect.top + sc(26),
        },
        COL_TEXT_3,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );
    draw_text_rect(
        hdc,
        state.fonts.title,
        big_value,
        RECT {
            left: rect.left + sc(14),
            top: rect.top + sc(28),
            right: rect.right - sc(14),
            bottom: rect.top + sc(56),
        },
        if pill_active { COL_ACCENT } else { COL_TEXT_1 },
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let pill_rect = RECT {
        left: rect.left + sc(14),
        top: rect.bottom - sc(28),
        right: rect.left + sc(92),
        bottom: rect.bottom - sc(10),
    };
    let (p_bg, p_bd, p_fg) = if pill_active {
        (COL_GREEN_SOFT, COL_GREEN_BORDER, COL_GREEN)
    } else {
        (COL_SURFACE_2, COL_BORDER, COL_TEXT_3)
    };
    draw_round_card(hdc, pill_rect, sc(9), p_bg, p_bd);
    draw_text_rect(
        hdc,
        state.fonts.small,
        pill_txt,
        pill_rect,
        p_fg,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    draw_text_rect(
        hdc,
        state.fonts.body_bold,
        "›",
        RECT {
            left: rect.right - sc(26),
            top: rect.top + sc(8),
            right: rect.right - sc(10),
            bottom: rect.top + sc(28),
        },
        if hovered { COL_ACCENT } else { COL_TEXT_3 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

/// 右侧视图 A：LiquidGlass-Vue 4 列液态玻璃网格（2×2 Hero + 1×1 冰晶格 + 2×1 通道卡 + 4×1 输入格）
unsafe fn paint_lan_device_view(
    hdc: HDC,
    state: &WindowHandles,
    host: &lan_discovery::LanHost,
    dpi: i32,
) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    // 1. Tile A (2×2 Glass Hero Stage): x=258, y=66, w=338, h=192
    draw_gradient_round_card(
        hdc,
        r(CONTENT_X, 66, 338, 192),
        sc(22),
        COL_HERO_START,
        COL_HERO_END,
    );

    let online_pill = r(CONTENT_X + 20, 84, 68, 22);
    draw_round_card(hdc, online_pill, sc(11), COL_GREEN_SOFT, COL_GREEN_BORDER);
    draw_dot(
        hdc,
        online_pill.left + sc(11),
        (online_pill.top + online_pill.bottom) / 2,
        sc(3),
        COL_GREEN,
    );
    draw_text_rect(
        hdc,
        state.fonts.small,
        "LIVE",
        RECT {
            left: online_pill.left + sc(18),
            top: online_pill.top,
            right: online_pill.right - sc(6),
            bottom: online_pill.bottom,
        },
        COL_GREEN,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
    );

    let dev_prefs = get_device_prefs(state, &host.device_id);
    let dev_pwless = effective_device_passwordless(host, &dev_prefs);
    let (_, _, _, quality_short) = dev_prefs.quality_dims();

    let mode_tag = if host.phone_serial.is_some() {
        "ADB 极速"
    } else if dev_pwless {
        "免密直连"
    } else {
        "独立鉴权"
    };
    let mode_pill = r(CONTENT_X + 96, 84, 92, 22);
    draw_round_card(hdc, mode_pill, sc(11), COL_HERO_GLASS, COL_HERO_GLASS_BORDER);
    draw_text_rect(
        hdc,
        state.fonts.small,
        mode_tag,
        mode_pill,
        0x00FFFFFF,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );

    let title = lan_device_title(host);
    draw_text_rect(
        hdc,
        state.fonts.h1,
        &title,
        r(CONTENT_X + 20, 118, 298, 36),
        0x00FFFFFF,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    let sub_info = if host.phone_serial.is_some() {
        format!("{} · MediaCodec 直编 + shell 真触摸", host.ip)
    } else {
        format!("{} · 独立画面与解码配置", host.ip)
    };
    draw_text_rect(
        hdc,
        state.fonts.small,
        &sub_info,
        r(CONTENT_X + 20, 156, 298, 22),
        COL_HERO_SUB,
        DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );

    // 2. 右上 4 格 1×1 指标玻璃格 (col2=606, col3=780, w=164, h=91)
    let fps_big = if dev_prefs.target_fps == 0 {
        "AUTO".to_string()
    } else {
        format!("{} Hz", dev_prefs.target_fps)
    };
    paint_bento_kpi_tile(
        hdc,
        state,
        BtnId::CycleDeviceFps,
        606,
        66,
        164,
        91,
        "TARGET FPS",
        &fps_big,
        if dev_prefs.target_fps >= 120 { "高刷开启" } else { "点击切换" },
        dev_prefs.target_fps >= 120,
        dpi,
    );

    let q_big = match dev_prefs.quality_preset {
        0 => "1080P",
        2 => "4K",
        _ => "2K",
    };
    paint_bento_kpi_tile(
        hdc,
        state,
        BtnId::CycleDeviceQuality,
        780,
        66,
        164,
        91,
        "QUALITY",
        q_big,
        quality_short,
        dev_prefs.quality_preset != 1,
        dpi,
    );

    let auth_big = if dev_prefs.passwordless_enabled {
        "免密"
    } else {
        "验证码"
    };
    let auth_pill = if host.passwordless || !dev_prefs.saved_password.is_empty() {
        "已就绪"
    } else if dev_prefs.passwordless_enabled {
        "待记密码"
    } else {
        "需校验"
    };
    paint_bento_kpi_tile(
        hdc,
        state,
        BtnId::ToggleDevicePasswordless,
        606,
        167,
        164,
        91,
        "AUTH MODE",
        auth_big,
        auth_pill,
        dev_prefs.passwordless_enabled,
        dpi,
    );

    paint_bento_kpi_tile(
        hdc,
        state,
        BtnId::ToggleDeviceAudio,
        780,
        167,
        164,
        91,
        "AUDIO SYNC",
        if dev_prefs.audio_enabled { "开启" } else { "静音" },
        if dev_prefs.audio_enabled { "声道同步" } else { "已静音" },
        dev_prefs.audio_enabled,
        dpi,
    );

    // 3. Row 3: 两张 2×1 宽格 (258 w=338, 606 w=338, y=268, h=86)
    let gpu_choice = resolve_local_decode_gpu(&state.local_decode_gpus, &dev_prefs.decode_gpu);
    let gpu_hovered = state.hovered == Some(BtnId::CycleDeviceDecodeGpu);
    draw_round_card(
        hdc,
        r(CONTENT_X, 268, 338, 86),
        sc(20),
        if gpu_hovered { COL_SURFACE_2 } else { COL_SURFACE },
        if gpu_hovered { COL_ACCENT_BORDER } else { COL_BORDER },
    );
    draw_text_rect(hdc, state.fonts.small, "DECODE ENGINE", r(278, 278, 160, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let gpu_hw = !gpu_choice.key.eq_ignore_ascii_case("cpu");
    draw_round_card(
        hdc,
        r(512, 276, 68, 20),
        sc(10),
        if gpu_hw { COL_GREEN_SOFT } else { COL_SURFACE_2 },
        if gpu_hw { COL_GREEN_BORDER } else { COL_BORDER },
    );
    draw_text_rect(
        hdc,
        state.fonts.small,
        if gpu_hw { "GPU" } else { "CPU" },
        r(512, 276, 68, 20),
        if gpu_hw { COL_GREEN } else { COL_TEXT_3 },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    draw_text_rect(hdc, state.fonts.body_bold, &gpu_choice.label, r(278, 300, 296, 24), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "点击切换控制端硬解显卡 ›", r(278, 326, 296, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // 右侧 2×1 冰晶蓝透光进度格
    draw_round_card(hdc, r(606, 268, 338, 86), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TRANSPORT · B1 UDP", r(626, 278, 180, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "AES-GCM + FEC", r(814, 278, 110, 16), COL_TEXT_2, DT_RIGHT | DT_VCENTER | DT_SINGLELINE);
    let link_desc = if host.phone_serial.is_some() {
        "USB/无线直连通道已就绪"
    } else {
        "低延迟直连通道已加密"
    };
    draw_text_rect(hdc, state.fonts.body_bold, link_desc, r(626, 298, 298, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_round_card(hdc, r(626, 330, 298, 8), sc(4), COL_ACCENT_SOFT, COL_ACCENT_SOFT);
    draw_gradient_round_card(hdc, r(626, 330, 236, 8), sc(4), COL_ACCENT, COL_ACCENT_END);

    // 4. Row 4: 鉴权输入 4×1 格 或 免密双 2×1 格 (y=364, h=148)
    if !dev_pwless {
        draw_round_card(hdc, r(CONTENT_X, 364, CONTENT_W, 148), sc(20), COL_SURFACE, COL_BORDER);
        draw_text_rect(hdc, state.fonts.small, "VERIFY & CONNECT", r(278, 378, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let pwd_heading = format!("输入「{}」的连接验证码", title);
        draw_text_rect(hdc, state.fonts.section, &pwd_heading, r(278, 398, 480, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let pwd_hint = if host.passwordless {
            "当前设备尚未单独开启免密，请输入验证码或在上方 AUTH MODE 格开启免密"
        } else if dev_prefs.passwordless_enabled {
            "已开启本设备免密：输入一次对方验证码并连接，后续自动免密直连"
        } else {
            "请输入对方界面显示的临时密码后连接（每台设备配置互不干扰）"
        };
        draw_text_rect(hdc, state.fonts.small, pwd_hint, r(278, 422, 620, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        draw_round_card(hdc, r(278, 450, 504, 40), sc(20), COL_SURFACE_2, COL_BORDER_DASH);
    } else {
        draw_round_card(hdc, r(CONTENT_X, 364, 338, 148), sc(20), COL_SURFACE, COL_BORDER);
        draw_text_rect(hdc, state.fonts.small, "QUICK SHARE · 本机短码", r(278, 378, 260, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let mut code_fmt = String::new();
        for (i, c) in state.pair_code.chars().take(6).enumerate() {
            if i == 3 {
                code_fmt.push(' ');
            }
            code_fmt.push(c);
        }
        draw_text_rect(hdc, state.fonts.h1, &code_fmt, r(278, 404, 280, 40), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        draw_round_card(hdc, r(606, 364, 338, 148), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
        draw_text_rect(hdc, state.fonts.small, "MOBILE LINK · 手机口令", r(626, 378, 280, 18), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text_rect(hdc, state.fonts.body_bold, "一键复制完整接入参数", r(626, 404, 298, 24), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text_rect(hdc, state.fonts.small, "粘贴到手机 App 即可免输入配对", r(626, 430, 298, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    }

    // 5. Row 5: 底部双 2×1 遥测与提示格 (y=522, h=86)
    draw_round_card(hdc, r(CONTENT_X, 522, 338, 86), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "NODE IDENTITY", r(278, 534, 160, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.mono, &host.device_id, r(278, 554, 298, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, &format!("局域网地址：{}", host.ip), r(278, 578, 298, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 522, 338, 86), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "CAPABILITY", r(626, 534, 160, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.body_bold, "最高 240Hz · 独立窗口", r(626, 554, 298, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "支持硬解热切换与跨网段手动连接", r(626, 578, 298, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
}

/// 右侧视图 B：本机被控页（LiquidGlass-Vue 7 格玻璃拼盘）
unsafe fn paint_local_host_view(hdc: HDC, state: &WindowHandles, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    // 1. Tile A (2×2 Hero Pair Code): x=258, y=66, w=338, h=204
    draw_gradient_round_card(
        hdc,
        r(CONTENT_X, 66, 338, 204),
        sc(22),
        COL_HERO_START,
        COL_HERO_END,
    );
    let host_label = format!("{} · PAIR CODE", state.local_hostname);
    draw_text_rect(hdc, state.fonts.small, &host_label, r(278, 84, 298, 18), COL_HERO_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    let mut code_text = String::new();
    for (i, c) in state.pair_code.chars().take(6).enumerate() {
        if i == 3 {
            code_text.push(' ');
        }
        code_text.push(c);
    }
    if code_text.is_empty() {
        code_text.push_str("--- ---");
    }
    draw_text_rect(hdc, state.fonts.hero_code, &code_text, r(278, 112, 298, 56), 0x00FFFFFF, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "24 小时有效 · 输入短码即可直连", r(278, 174, 298, 20), COL_HERO_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // 2. Tile B (2×1 Temp Password): x=606, y=66, w=338, h=112
    draw_round_card(hdc, r(606, 66, 338, 112), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TEMP PASSWORD · ARGON2ID", r(626, 78, 298, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let pwd_display = if state.show_password {
        state.password.clone()
    } else {
        "•".repeat(state.password.chars().count().clamp(8, 12))
    };
    draw_text_rect(hdc, state.fonts.mono_lg, &pwd_display, r(626, 98, 298, 28), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    // 3. Tile C (1×1 Session Pill): x=606, y=188, w=164, h=82
    draw_round_card(hdc, r(606, 188, 164, 82), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SESSION", r(622, 198, 128, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let pill_label = if state.active_stream_screen.is_some() {
        "被控中"
    } else {
        "待命中"
    };
    paint_mint_pill(hdc, state.fonts.small, 622, 226, 78, pill_label, dpi);

    // 4. Tile D (1×1 LAN Passwordless Toggle): x=780, y=188, w=164, h=82
    draw_round_card(
        hdc,
        r(780, 188, 164, 82),
        sc(20),
        if state.lan_passwordless { COL_PROMPT_BG } else { COL_SURFACE },
        if state.lan_passwordless { COL_ACCENT_BORDER } else { COL_BORDER },
    );
    draw_text_rect(hdc, state.fonts.small, "LAN DIRECT", r(798, 198, 128, 16), if state.lan_passwordless { COL_HERO_INK } else { COL_TEXT_3 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // 5. Row 3 (4×1 Live Status Bar): x=258, y=280, w=686, h=86
    draw_round_card(hdc, r(CONTENT_X, 280, CONTENT_W, 86), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "LIVE STATUS", r(278, 294, 150, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.body_bold, &state.status_text, r(278, 316, 510, 30), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    // 6. Row 4: 双 2×1 接入信息玻璃格 (y=376, h=222)
    draw_round_card(hdc, r(CONTENT_X, 376, 338, 222), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "MOBILE ENDPOINT", r(278, 394, 220, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "手机接入地址", r(278, 414, 260, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 452, 298, 42), sc(16), COL_SURFACE_2, COL_BORDER);
    draw_text_rect(hdc, state.fonts.mono, &state.phone_ws_url, r(290, 452, 274, 42), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "用于手机端手动/扫码挂载本机服务", r(278, 504, 298, 20), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 376, 338, 222), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "HOST IDENTITY", r(626, 394, 220, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "本机设备 ID", r(626, 414, 260, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(626, 452, 298, 42), sc(16), COL_SURFACE, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.mono, &state.device_id, r(638, 452, 274, 42), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "唯一持久化设备指纹（DPAPI 加密保护）", r(626, 504, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
}

/// 右侧视图 C：手动连接其他电脑
unsafe fn paint_manual_connect_view(hdc: HDC, state: &WindowHandles, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    // Row 1: 3×1 Title + 1×1 Engine
    draw_round_card(hdc, r(CONTENT_X, 66, 512, 76), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "CONNECT ANYWHERE", r(278, 76, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.h1, "手动连接电脑", r(278, 96, 300, 34), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 66, 164, 76), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "ENGINE", r(796, 78, 128, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "B1 UDP", r(796, 100, 128, 26), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // Row 2+3: Left 3×2 Form Tile (w=512)
    draw_round_card(hdc, r(CONTENT_X, 152, 512, 272), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TARGET & AUTH", r(278, 164, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "伙伴设备 ID / 短码", r(278, 184, 300, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 206, 472, 38), sc(19), COL_SURFACE_2, COL_BORDER_DASH);

    draw_text_rect(hdc, state.fonts.small, "连接验证码", r(278, 254, 300, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 276, 472, 38), sc(19), COL_SURFACE_2, COL_BORDER_DASH);

    let gpu_hovered = state.hovered == Some(BtnId::CycleDeviceDecodeGpu);
    let manual_gpu_key = state
        .device_prefs
        .get("__manual__")
        .map(|p| p.decode_gpu.as_str())
        .unwrap_or("");
    let manual_gpu = resolve_local_decode_gpu(&state.local_decode_gpus, manual_gpu_key);
    draw_round_card(
        hdc,
        r(278, 326, 472, 36),
        sc(18),
        if gpu_hovered { COL_SURFACE_3 } else { COL_SURFACE_2 },
        if gpu_hovered { COL_ACCENT_BORDER } else { COL_BORDER },
    );
    draw_text_rect(hdc, state.fonts.small, "本机解码显卡", r(294, 326, 106, 36), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(
        hdc,
        r(464, 333, 256, 22),
        sc(11),
        if manual_gpu.key.eq_ignore_ascii_case("cpu") { COL_SURFACE } else { COL_GREEN_SOFT },
        if manual_gpu.key.eq_ignore_ascii_case("cpu") { COL_BORDER } else { COL_GREEN_BORDER },
    );
    draw_text_rect(
        hdc,
        state.fonts.small,
        &manual_gpu.label,
        r(472, 333, 240, 22),
        if manual_gpu.key.eq_ignore_ascii_case("cpu") { COL_TEXT_3 } else { COL_GREEN },
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    draw_text_rect(hdc, state.fonts.body_bold, "›", r(726, 326, 20, 36), if gpu_hovered { COL_ACCENT } else { COL_TEXT_3 }, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

    // Right 1×1 Stacked Hero & Hotkey Glass Tiles
    draw_gradient_round_card(hdc, r(780, 152, 164, 131), sc(20), COL_HERO_START, COL_HERO_END);
    draw_text_rect(hdc, state.fonts.small, "LATENCY", r(796, 166, 132, 16), COL_HERO_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.hero_code, "2-5", r(796, 188, 132, 46), 0x00FFFFFF, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "ms 局域网 UDP 直连", r(796, 246, 132, 18), COL_HERO_SUB, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 293, 164, 131), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "HOTKEY", r(796, 307, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "热键隔离", r(796, 332, 132, 28), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "接管 Win/Alt+Tab", r(796, 366, 132, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "不干扰本机切换", r(796, 386, 132, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // Row 4: 双 2×1 特性格
    draw_round_card(hdc, r(CONTENT_X, 434, 338, 164), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SMART ROUTING", r(278, 450, 200, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "自动探测最优直连线路", r(278, 474, 298, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 同网段建议点左侧「扫描刷新」一键直连", r(278, 512, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 跨网段自动切换 P2P / Tailscale / TURN 中继", r(278, 538, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 434, 338, 164), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "MULTI-SESSION", r(626, 450, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "多窗口独立并发控制", r(626, 474, 298, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 每台远端设备独立保存显卡解码器与画质偏好", r(626, 512, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 支持同时控制多台桌面主机与无线调试手机", r(626, 538, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
}

/// 虚拟显示器：4 个 1×1 参数玻璃格 + 4×1 操作格 + 双 2×1 会话格
unsafe fn paint_vdd_page(hdc: HDC, state: &WindowHandles, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    draw_round_card(hdc, r(CONTENT_X, 66, 512, 78), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "VIRTUAL DISPLAY", r(278, 76, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.h1, "虚拟显示器", r(278, 96, 240, 32), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, &state.vdd.summary, r(460, 102, 296, 22), COL_TEXT_2, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    let vdd_active = state.vdd.attached && state.vdd.installed && !state.vdd.disabled;
    draw_round_card(
        hdc,
        r(780, 66, 164, 78),
        sc(20),
        if vdd_active { COL_GREEN_SOFT } else { COL_PROMPT_BG },
        if vdd_active { COL_GREEN_BORDER } else { COL_ACCENT_BORDER },
    );
    draw_text_rect(hdc, state.fonts.small, "ACTIVE COUNT", r(796, 76, 132, 16), if vdd_active { COL_GREEN } else { COL_HERO_INK }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &format!("{} 块已挂载", state.vdd.count), r(796, 100, 132, 28), if vdd_active { COL_GREEN } else { COL_TEXT_1 }, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    // Row 2: 4 × 1×1 参数玻璃格 (col0=258, col1=432, col2=606, col3=780, w=164, h=132)
    draw_round_card(hdc, r(258, 154, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "RESOLUTION", r(274, 168, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &format!("{}×{}", state.vdd.width, state.vdd.height), r(274, 192, 132, 28), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(432, 154, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "REFRESH RATE", r(448, 168, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &format!("{} Hz", state.vdd.fps), r(448, 192, 132, 28), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 154, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "PRIVACY", r(622, 168, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, if state.vdd.privacy_mode { "仅虚拟屏" } else { "扩展/镜像" }, r(622, 192, 132, 28), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 154, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "AUTO ATTACH", r(796, 168, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, if state.vdd.auto_vdd { "随远控" } else { "手动控制" }, r(796, 192, 132, 28), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(CONTENT_X, 296, CONTENT_W, 116), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "DISPLAY ACTIONS · 虚拟屏幕与隐私控制", r(278, 312, 420, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(CONTENT_X, 422, 338, 176), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SESSION STATUS", r(278, 440, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &state.status_text, r(278, 468, 298, 30), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "可随时从本机强制终止当前远控连接", r(278, 504, 298, 20), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 422, 338, 176), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "ACTIVE OUTPUT", r(626, 440, 200, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let screen_text = state.active_stream_screen.as_deref().unwrap_or("未开始串流");
    draw_text_rect(hdc, state.fonts.title, screen_text, r(626, 468, 298, 30), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "支持无物理显示器时由软件虚拟桌面驱动输出", r(626, 504, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
}

/// 网络与中继：Liquid Glass 节点矩阵
unsafe fn paint_network_page(hdc: HDC, state: &WindowHandles, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    draw_round_card(hdc, r(CONTENT_X, 66, 512, 78), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "NETWORK & RELAY", r(278, 76, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.h1, "网络与中继", r(278, 96, 300, 32), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 66, 164, 78), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "PRIORITY", r(796, 76, 132, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "LAN → P2P", r(796, 100, 132, 28), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(CONTENT_X, 154, 338, 160), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "MOBILE ACCESS", r(278, 168, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "手机接入地址", r(278, 188, 240, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 218, 298, 34), sc(17), COL_SURFACE_2, COL_BORDER);
    draw_text_rect(hdc, state.fonts.mono, &state.phone_ws_url, r(290, 218, 274, 34), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    draw_round_card(hdc, r(606, 154, 338, 160), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TAILSCALE MESH", r(626, 168, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "异地虚拟组网", r(626, 188, 240, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let (ts_text, ts_fg) = if !state.tailscale.enabled {
        ("本地未启用".to_string(), COL_TEXT_3)
    } else if state.tailscale.state == "Running" && !state.tailscale.ip4.is_empty() {
        (format!("在线 · {}", state.tailscale.ip4), COL_GREEN)
    } else if !state.tailscale.auth_url.is_empty() || state.tailscale.state == "NeedsLogin" {
        ("需浏览器登录".to_string(), COL_WARN)
    } else if !state.tailscale.error.is_empty() {
        (state.tailscale.error.clone(), COL_WARN)
    } else if state.tailscale.state.is_empty() {
        ("初始化中…".to_string(), COL_INFO)
    } else {
        (state.tailscale.state.clone(), COL_TEXT_2)
    };
    draw_round_card(hdc, r(626, 218, 298, 34), sc(17), COL_SURFACE_2, COL_BORDER);
    draw_dot(hdc, sc(642), sc(235), sc(4), ts_fg);
    draw_text_rect(hdc, state.fonts.body_bold, &ts_text, r(654, 218, 258, 34), ts_fg, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

    draw_round_card(hdc, r(CONTENT_X, 324, CONTENT_W, 110), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SIGNALING SERVER", r(278, 336, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "信令服务器地址", r(278, 354, 240, 18), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 376, 504, 38), sc(19), COL_SURFACE_2, COL_BORDER_DASH);

    draw_round_card(hdc, r(CONTENT_X, 444, 338, 154), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TRANSPORT", r(278, 460, 160, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "B1 加密 UDP + FEC", r(278, 484, 298, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 局域网直连含 AES-GCM 与 RS 前向纠错", r(278, 520, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 失败自动降级 P2P / Tailscale / TURN 中继", r(278, 544, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 444, 338, 154), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "HOSTING & AUTO-BITRATE", r(626, 460, 220, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "8443 端口自动托管", r(626, 484, 298, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 免单独部署服务器，开机自动起信令", r(626, 520, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "· 手机与电脑端按网络波动自适应码率", r(626, 544, 298, 20), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
}

/// 偏好与系统：Liquid Glass 6 格工具盒
unsafe fn paint_settings_page(hdc: HDC, state: &WindowHandles, dpi: i32) {
    let sc = |v: i32| scale_px(v, dpi);
    let r = |x: i32, y: i32, w: i32, h: i32| mk_rect(x, y, w, h, dpi);

    draw_round_card(hdc, r(CONTENT_X, 66, 512, 78), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "PREFERENCES", r(278, 76, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.h1, "偏好与系统", r(278, 96, 300, 32), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 66, 164, 78), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "VERSION", r(796, 76, 132, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &format!("v{}", env!("CARGO_PKG_VERSION")), r(796, 100, 132, 28), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(CONTENT_X, 154, 338, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SECURITY", r(278, 168, 160, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "局域网免密直连", r(278, 188, 260, 24), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    let lan_text = if state.lan_passwordless { "同网段设备免输验证码直连" } else { "所有外部连接均需验证密码" };
    draw_text_rect(hdc, state.fonts.small, lan_text, r(278, 214, 298, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 154, 338, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "SESSION", r(626, 168, 160, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, &state.status_text, r(626, 188, 298, 26), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "当前本机被控信令与连接状态", r(626, 214, 298, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(258, 296, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "AUTOSTART", r(274, 310, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "开机自启", r(274, 332, 132, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "登录后自动待命", r(274, 354, 132, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(432, 296, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "TRAY", r(448, 310, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "后台运行", r(448, 332, 132, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "收起到系统托盘", r(448, 354, 132, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 296, 164, 132), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "POWER", r(622, 310, 132, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "退出程序", r(622, 332, 132, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.small, "停止被控与信令", r(622, 354, 132, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(780, 296, 164, 132), sc(20), COL_PROMPT_BG, COL_ACCENT_BORDER);
    draw_text_rect(hdc, state.fonts.small, "LOGS & CONFIG", r(796, 310, 132, 16), COL_HERO_INK, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.section, "运行目录", r(796, 334, 132, 22), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.mono, "agent.toml", r(796, 364, 132, 18), COL_ACCENT, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.mono, "logs/", r(796, 384, 132, 18), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    let hw_short = state
        .hw_summary
        .split('|')
        .next()
        .unwrap_or("")
        .split(',')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    draw_round_card(hdc, r(CONTENT_X, 438, 338, 160), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "HARDWARE", r(278, 454, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "本机显卡与硬件", r(278, 474, 260, 24), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(278, 508, 298, 40), sc(16), COL_SURFACE_2, COL_BORDER);
    draw_text_rect(hdc, state.fonts.body, &hw_short, r(290, 508, 274, 40), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    draw_text_rect(hdc, state.fonts.small, "支持 WDDM 多显卡自适应编码", r(278, 558, 298, 18), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

    draw_round_card(hdc, r(606, 438, 338, 160), sc(20), COL_SURFACE, COL_BORDER);
    draw_text_rect(hdc, state.fonts.small, "DEVICE IDENTITY", r(626, 454, 200, 16), COL_TEXT_3, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_text_rect(hdc, state.fonts.title, "本机设备 ID", r(626, 474, 260, 24), COL_TEXT_1, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
    draw_round_card(hdc, r(626, 504, 298, 34), sc(17), COL_SURFACE_2, COL_BORDER);
    draw_text_rect(hdc, state.fonts.mono, &state.device_id, r(638, 504, 274, 34), COL_TEXT_2, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
}

unsafe fn draw_button(
    hdc: HDC,
    font: HFONT,
    btn: &BtnItem,
    hovered: bool,
    pressed: bool,
    _dpi: i32,
) {
    if matches!(btn.kind, BtnKind::HitOnly) {
        return;
    }
    let mut r = btn.rect;
    if pressed {
        let dy = 1;
        r.top += dy;
        r.bottom += dy;
    }
    let radius = ((r.bottom - r.top) / 2).max(8);

    // 冰晶高透（Frosted Crystal）全胶囊玻璃按钮：透光磨砂填充 + 镜面高光内环 + 零塑料顶部亮弧
    let (tint, tint_a, border, border_a, fg) = match btn.kind {
        BtnKind::Primary => (
            COL_ACCENT,
            if pressed { 0.28 } else if hovered { 0.44 } else { 0.34 },
            COL_ACCENT,
            0.64,
            COL_HERO_INK,
        ),
        BtnKind::AccentSoft => (
            COL_ACCENT_SOFT,
            if pressed { 0.56 } else if hovered { 0.84 } else { 0.68 },
            COL_ACCENT_BORDER,
            0.88,
            COL_HERO_INK,
        ),
        BtnKind::Secondary => (
            0x00FFFFFF,
            if pressed { 0.40 } else if hovered { 0.78 } else { 0.54 },
            COL_BORDER_DASH,
            if hovered { 0.92 } else { 0.78 },
            COL_TEXT_1,
        ),
        BtnKind::Danger => (
            COL_DANGER_SOFT,
            if pressed { 0.54 } else if hovered { 0.84 } else { 0.66 },
            COL_DANGER_BORDER,
            0.88,
            COL_DANGER,
        ),
        BtnKind::Link => (
            0x00FFFFFF,
            if hovered { 0.70 } else { 0.45 },
            COL_BORDER,
            0.60,
            COL_ACCENT,
        ),
        BtnKind::HeroWhite => (
            0x00FFFFFF,
            if pressed { 0.74 } else if hovered { 0.94 } else { 0.82 },
            0x00FFFFFF,
            0.95,
            COL_HERO_INK,
        ),
        BtnKind::HeroGlass => (
            0x00FFFFFF,
            if pressed { 0.20 } else if hovered { 0.38 } else { 0.26 },
            0x00FFFFFF,
            0.65,
            0x00FFFFFF,
        ),
        BtnKind::HitOnly => (COL_SURFACE, 0.0, COL_SURFACE, 0.0, COL_TEXT_1),
    };

    draw_glass_card(hdc, r, radius, tint, tint_a, border, border_a, if hovered { 0.06 } else { 0.03 });
    draw_text_rect(
        hdc,
        font,
        &btn.label,
        r,
        fg,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
}

#[inline]
fn colorref_to_rgb(c: u32) -> (f32, f32, f32) {
    ((c & 0xFF) as f32, ((c >> 8) & 0xFF) as f32, ((c >> 16) & 0xFF) as f32)
}

#[inline]
fn colorref_to_dib(c: u32) -> u32 {
    let r = c & 0xFF;
    let g = (c >> 8) & 0xFF;
    let b = (c >> 16) & 0xFF;
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

#[inline]
fn blend_dib_pixel(dst: &mut u32, sr: f32, sg: f32, sb: f32, a: f32) {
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

/// LiquidGlass-Vue 柔和环境折射背景（#EDF0F5 底上叠加柔和晴空蓝/樱粉/暖阳径向光晕）
fn paint_liquid_ambient_backdrop(slice: &mut [u32], cw: i32, ch: i32) {
    let wf = (cw as f32).max(1.0);
    let hf = (ch as f32).max(1.0);
    // 顶部 y=0 起始处保持接近 COL_CAPTION (#EEF2F8)，向下逐渐透出柔和环境光晕
    for py in 0..ch {
        let v = py as f32 / hf;
        let top_fade = (v * 3.2).clamp(0.0, 1.0);
        let row_off = (py * cw) as usize;
        for px in 0..cw {
            let u = px as f32 / wf;
            let d1 = ((u - 0.14).powi(2) * 1.4 + (v - 0.18).powi(2) * 1.6);
            let w1 = (1.0 - d1 * 2.2).max(0.0).powi(2) * 0.60 * top_fade;

            let d2 = ((u - 0.84).powi(2) * 1.3 + (v - 0.24).powi(2) * 1.5);
            let w2 = (1.0 - d2 * 2.0).max(0.0).powi(2) * 0.45 * top_fade;

            let d3 = ((u - 0.52).powi(2) * 1.2 + (v - 0.88).powi(2) * 1.8);
            let w3 = (1.0 - d3 * 1.9).max(0.0).powi(2) * 0.50 * top_fade;

            // 基色 #EEF2F8 -> 融合 #95C9FF (蓝), #F2ACE2 (粉), #FFE29D (金)
            let mut r = 238.0_f32;
            let mut g = 242.0_f32;
            let mut b = 248.0_f32;
            r += (149.0 - r) * w1 + (242.0 - r) * w2 + (255.0 - r) * w3;
            g += (201.0 - g) * w1 + (172.0 - g) * w2 + (226.0 - g) * w3;
            b += (255.0 - b) * w1 + (226.0 - b) * w2 + (157.0 - b) * w3;

            let ru = r.clamp(0.0, 255.0) as u32;
            let gu = g.clamp(0.0, 255.0) as u32;
            let bu = b.clamp(0.0, 255.0) as u32;
            slice[row_off + px as usize] = 0xFF00_0000 | (ru << 16) | (gu << 8) | bu;
        }
    }
}

/// LiquidGlass-Vue 冰晶高透圆角卡片（半透明叠加底层折射色彩 + 柔和扩散投影 + 顶部镜面白色高光边）
unsafe fn draw_glass_card(
    _hdc: HDC,
    rect: RECT,
    radius: i32,
    tint: u32,
    tint_alpha: f32,
    border: u32,
    border_alpha: f32,
    shadow_alpha: f32,
) {
    let Some(dib) = PAINT_DIB.with(|c| c.get()) else {
        return;
    };
    let _ = GdiFlush();

    let x0 = rect.left as f32;
    let y0 = rect.top as f32;
    let x1 = rect.right as f32;
    let y1 = rect.bottom as f32;
    let h_total = (y1 - y0).max(1.0);
    let hx = (x1 - x0).max(1.0) * 0.5;
    let hy = h_total * 0.5;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let rad = (radius as f32).min(hx).min(hy).max(0.0);

    let (fr, fg, fb) = colorref_to_rgb(tint);
    let (br, bg, bb) = colorref_to_rgb(border);
    let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);

    let pad = if shadow_alpha > 0.002 { 6 } else { 1 };
    let px_min = (rect.left - pad).max(0);
    let px_max = (rect.right + pad).min(dib.w);
    let py_min = (rect.top - 2).max(0);
    let py_max = (rect.bottom + pad).min(dib.h);

    for py in py_min..py_max {
        let row_off = (py * dib.w) as usize;
        let pyf = py as f32 + 0.5;
        let qy = (pyf - cy).abs() - (hy - rad);
        let qy_pos = qy.max(0.0);
        // 顶部朝向高光权重（上缘更亮，体现玻璃顶边镜面折射）
        let top_bias = (1.0 - ((pyf - y0) / h_total).clamp(0.0, 1.0)).powi(2);

        for px in px_min..px_max {
            let pxf = px as f32 + 0.5;
            let qx = (pxf - cx).abs() - (hx - rad);
            let d = qx.max(0.0).hypot(qy_pos) + qx.max(qy).min(0.0) - rad;

            // 外侧柔和扩散阴影
            if d > 0.5 {
                if shadow_alpha > 0.002 && d < 6.0 && pyf > y0 + 2.0 {
                    let sa = ((1.0 - d / 6.0).powi(2)) * shadow_alpha;
                    blend_dib_pixel(&mut buf[row_off + px as usize], 15.0, 23.0, 42.0, sa);
                }
                continue;
            }

            let outer_a = (0.5 - d).clamp(0.0, 1.0);
            if outer_a <= 0.002 {
                continue;
            }

            let cell = &mut buf[row_off + px as usize];
            // 1. 玻璃体半透明混合
            if tint_alpha > 0.002 {
                blend_dib_pixel(cell, fr, fg, fb, tint_alpha * outer_a);
            }
            // 2. 外框 1px 冰晶描边 + 顶部白色镜面高光增强
            if d > -1.35 && border_alpha > 0.002 {
                let rim_mask = ((1.35 + d) / 1.35).clamp(0.0, 1.0) * outer_a;
                let spec_r = br + (255.0 - br) * (0.55 * top_bias);
                let spec_g = bg + (255.0 - bg) * (0.55 * top_bias);
                let spec_b = bb + (255.0 - bb) * (0.55 * top_bias);
                blend_dib_pixel(cell, spec_r, spec_g, spec_b, border_alpha * rim_mask);
            }
        }
    }
}

/// 解析级 SDF 抗锯齿渐变圆角卡片（对 Hero 舞台自动启用透光水晶玻璃质感）
unsafe fn draw_gradient_round_card(
    _hdc: HDC,
    rect: RECT,
    radius: i32,
    col_left: u32,
    col_right: u32,
) {
    let Some(dib) = PAINT_DIB.with(|c| c.get()) else {
        return;
    };
    let _ = GdiFlush();

    let is_hero = col_left == COL_HERO_START;
    let body_alpha = if is_hero { 0.84 } else { 1.0 };

    let x0 = rect.left as f32;
    let y0 = rect.top as f32;
    let x1 = rect.right as f32;
    let y1 = rect.bottom as f32;
    let w_f = (x1 - x0).max(1.0);
    let h_f = (y1 - y0).max(1.0);
    let hx = w_f * 0.5;
    let hy = h_f * 0.5;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let rad = (radius as f32).min(hx).min(hy).max(0.0);

    let (r0, g0, b0) = colorref_to_rgb(col_left);
    let (r1, g1, b1) = colorref_to_rgb(col_right);

    let pad = if is_hero { 5 } else { 1 };
    let px_min = (rect.left - pad).max(0);
    let px_max = (rect.right + pad).min(dib.w);
    let py_min = (rect.top - 1).max(0);
    let py_max = (rect.bottom + pad).min(dib.h);
    let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);

    for py in py_min..py_max {
        let row_off = (py * dib.w) as usize;
        let pyf = py as f32 + 0.5;
        let qy = (pyf - cy).abs() - (hy - rad);
        let qy_pos = qy.max(0.0);
        let top_bias = (1.0 - ((pyf - y0) / h_f).clamp(0.0, 1.0)).powi(2);
        for px in px_min..px_max {
            let pxf = px as f32 + 0.5;
            let qx = (pxf - cx).abs() - (hx - rad);
            let d = qx.max(0.0).hypot(qy_pos) + qx.max(qy).min(0.0) - rad;
            if is_hero && d > 0.5 && d < 5.0 && pyf > y0 + 2.0 {
                let sa = ((1.0 - d / 5.0).powi(2)) * 0.08;
                blend_dib_pixel(&mut buf[row_off + px as usize], 20.0, 45.0, 110.0, sa);
                continue;
            }
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a > 0.002 {
                let t = ((pxf - x0) / w_f).clamp(0.0, 1.0);
                let sr = r0 + (r1 - r0) * t;
                let sg = g0 + (g1 - g0) * t;
                let sb = b0 + (b1 - b0) * t;
                let cell = &mut buf[row_off + px as usize];
                blend_dib_pixel(cell, sr, sg, sb, a * body_alpha);
                if is_hero && d > -1.3 {
                    let rim = ((1.3 + d) / 1.3).clamp(0.0, 1.0) * a * (0.28 + 0.45 * top_bias);
                    blend_dib_pixel(cell, 255.0, 255.0, 255.0, rim);
                }
            }
        }
    }
}

/// 解析级 SDF 抗锯齿圆角卡片与胶囊（对主表面与高亮格自动套用 LiquidGlass 冰晶半透明效果）
unsafe fn draw_round_card(hdc: HDC, rect: RECT, radius: i32, fill: u32, border: u32) {
    if fill == COL_SURFACE && border == COL_BORDER {
        draw_glass_card(hdc, rect, radius, COL_SURFACE, 0.68, COL_BORDER, 0.90, 0.05);
        return;
    }
    if fill == COL_SURFACE && border == COL_ACCENT_BORDER {
        draw_glass_card(hdc, rect, radius, COL_SURFACE, 0.78, COL_ACCENT_BORDER, 0.92, 0.05);
        return;
    }
    if fill == COL_PROMPT_BG {
        draw_glass_card(hdc, rect, radius, COL_PROMPT_BG, 0.66, border, 0.90, 0.04);
        return;
    }
    if fill == COL_SIDEBAR_ACTIVE || fill == COL_SIDEBAR_HOVER {
        let a = if fill == COL_SIDEBAR_ACTIVE { 0.72 } else { 0.56 };
        draw_glass_card(hdc, rect, radius, fill, a, border, 0.85, 0.0);
        return;
    }

    let Some(dib) = PAINT_DIB.with(|c| c.get()) else {
        return;
    };
    let _ = GdiFlush();

    let x0 = rect.left as f32;
    let y0 = rect.top as f32;
    let x1 = rect.right as f32;
    let y1 = rect.bottom as f32;
    let hx = (x1 - x0).max(1.0) * 0.5;
    let hy = (y1 - y0).max(1.0) * 0.5;
    let cx = (x0 + x1) * 0.5;
    let cy = (y0 + y1) * 0.5;
    let rad = (radius as f32).min(hx).min(hy).max(0.0);

    let (fr, fg, fb) = colorref_to_rgb(fill);
    let (br, bg, bb) = colorref_to_rgb(border);
    let has_border = fill != border;
    let fill_dib = colorref_to_dib(fill);

    let px_min = (rect.left - 1).max(0);
    let px_max = (rect.right + 1).min(dib.w);
    let py_min = (rect.top - 1).max(0);
    let py_max = (rect.bottom + 1).min(dib.h);
    let core_x0 = (x0 + rad + 2.0).ceil() as i32;
    let core_x1 = (x1 - rad - 2.0).floor() as i32;
    let core_y0 = (y0 + 2.0).ceil() as i32;
    let core_y1 = (y1 - 2.0).floor() as i32;

    let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);

    for py in py_min..py_max {
        let row_off = (py * dib.w) as usize;
        let qy = (py as f32 + 0.5 - cy).abs() - (hy - rad);
        let qy_pos = qy.max(0.0);
        let in_core_y = py >= core_y0 && py < core_y1 && core_x1 > core_x0;

        for px in px_min..px_max {
            if in_core_y && px >= core_x0 && px < core_x1 {
                buf[row_off + px as usize] = fill_dib;
                continue;
            }
            let qx = (px as f32 + 0.5 - cx).abs() - (hx - rad);
            let d = qx.max(0.0).hypot(qy_pos) + qx.max(qy).min(0.0) - rad;
            let outer_a = (0.5 - d).clamp(0.0, 1.0);
            if outer_a <= 0.002 {
                continue;
            }
            if !has_border {
                blend_dib_pixel(&mut buf[row_off + px as usize], fr, fg, fb, outer_a);
            } else {
                let inner_a = (0.5 - (d + 1.0)).clamp(0.0, 1.0);
                let t = (inner_a / outer_a).clamp(0.0, 1.0);
                let sr = br + (fr - br) * t;
                let sg = bg + (fg - bg) * t;
                let sb = bb + (fb - bb) * t;
                blend_dib_pixel(&mut buf[row_off + px as usize], sr, sg, sb, outer_a);
            }
        }
    }
}

/// 解析级 SDF 抗锯齿实心圆（在线绿点、设备圆标、Bento 图标底圆全部丝滑无毛刺）
unsafe fn draw_dot(_hdc: HDC, cx: i32, cy: i32, r: i32, color: u32) {
    let Some(dib) = PAINT_DIB.with(|c| c.get()) else {
        return;
    };
    let _ = GdiFlush();

    let cxf = cx as f32 + 0.5;
    let cyf = cy as f32 + 0.5;
    let rf = (r as f32) + 0.25;
    let (sr, sg, sb) = colorref_to_rgb(color);

    let px_min = ((cxf - rf - 1.5).floor() as i32).max(0);
    let px_max = ((cxf + rf + 1.5).ceil() as i32).min(dib.w);
    let py_min = ((cyf - rf - 1.5).floor() as i32).max(0);
    let py_max = ((cyf + rf + 1.5).ceil() as i32).min(dib.h);
    let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);

    for py in py_min..py_max {
        let row_off = (py * dib.w) as usize;
        let dy = py as f32 + 0.5 - cyf;
        for px in px_min..px_max {
            let dx = px as f32 + 0.5 - cxf;
            let d = dx.hypot(dy) - rf;
            let a = (0.5 - d).clamp(0.0, 1.0);
            if a > 0.002 {
                blend_dib_pixel(&mut buf[row_off + px as usize], sr, sg, sb, a);
            }
        }
    }
}

unsafe fn fill_solid(hdc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    if let Some(dib) = PAINT_DIB.with(|c| c.get()) {
        let _ = GdiFlush();
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(dib.w);
        let y1 = (y + h).min(dib.h);
        if x1 > x0 && y1 > y0 {
            let px_val = colorref_to_dib(color);
            let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);
            for py in y0..y1 {
                let start = (py * dib.w + x0) as usize;
                let end = (py * dib.w + x1) as usize;
                buf[start..end].fill(px_val);
            }
        }
        return;
    }
    let brush = CreateSolidBrush(COLORREF(color));
    let rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let _ = FillRect(hdc, &rect, brush);
    let _ = DeleteObject(brush);
}

/// 品牌矢量徽标（蓝白屏幕风格兜底）
unsafe fn draw_brand_mark(hdc: HDC, x: i32, y: i32, size: i32) {
    let tile = RECT {
        left: x,
        top: y,
        right: x + size,
        bottom: y + size,
    };
    draw_round_card(hdc, tile, (size * 26 / 100).max(4), COL_ACCENT, COL_ACCENT);
    let pts = [
        POINT { x: x + size * 24 / 100, y: y + size * 26 / 100 },
        POINT { x: x + size * 76 / 100, y: y + size * 26 / 100 },
        POINT { x: x + size * 76 / 100, y: y + size * 64 / 100 },
        POINT { x: x + size * 24 / 100, y: y + size * 64 / 100 },
    ];
    let pen = CreatePen(PS_SOLID, (size / 12).max(1), COLORREF(0x00FFFFFF));
    let brush = CreateSolidBrush(COLORREF(COL_ACCENT));
    let op = SelectObject(hdc, pen);
    let ob = SelectObject(hdc, brush);
    let _ = Polygon(hdc, &pts);
    SelectObject(hdc, ob);
    SelectObject(hdc, op);
    let _ = DeleteObject(brush);
    let _ = DeleteObject(pen);
    fill_solid(hdc, x + size * 36 / 100, y + size * 72 / 100, size * 28 / 100, (size / 11).max(2), 0x00FFFFFF);
}

/// 原创侧栏设备圆形徽标（抗锯齿圆标 + 电脑显示器 / 智能手机专属矢量图标）
unsafe fn draw_device_circle_badge(
    hdc: HDC,
    cx: i32,
    cy: i32,
    r: i32,
    selected: bool,
    is_phone: bool,
    dpi: i32,
) {
    let sc = |v: i32| scale_px(v, dpi);
    let bg = if selected { COL_ACCENT } else { COL_SURFACE_2 };
    let fg = if selected { 0x00FFFFFF } else { COL_TEXT_2 };
    draw_dot(hdc, cx, cy, r, bg);
    if is_phone {
        // 智能手机轮廓：竖向圆角全面屏机身 + 顶部听筒短条 + 底部手势横条
        draw_round_card(
            hdc,
            RECT {
                left: cx - sc(4),
                top: cy - sc(7),
                right: cx + sc(5),
                bottom: cy + sc(7),
            },
            sc(2),
            bg,
            fg,
        );
        // 顶部听筒/灵动岛微点
        fill_solid(hdc, cx - sc(1), cy - sc(5), sc(3), sc(1).max(1), fg);
        // 底部全面屏手势指示条
        fill_solid(hdc, cx - sc(2), cy + sc(4), sc(5), sc(1).max(1), fg);
    } else {
        // 电脑显示器轮廓：横向圆角屏幕 + 底部支架
        draw_round_card(
            hdc,
            RECT {
                left: cx - sc(6),
                top: cy - sc(5),
                right: cx + sc(7),
                bottom: cy + sc(4),
            },
            sc(2),
            bg,
            fg,
        );
        fill_solid(hdc, cx - sc(3), cy + sc(5), sc(7), sc(1).max(1), fg);
    }
}

#[inline]
fn icon_sd_round_box(px: f32, py: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = px.abs() - (hx - r);
    let qy = py.abs() - (hy - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

#[inline]
fn icon_sd_seg(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    (pax - bax * h).hypot(pay - bay * h)
}

/// 纯解析级 SDF 抗锯齿工作区图标（彻底消除 GDI 锯齿与边缘不对称，与冰晶徽章丝滑融合）
unsafe fn draw_rail_icon(_hdc: HDC, idx: usize, box_rect: RECT, color: u32, dpi: i32) {
    let Some(dib) = PAINT_DIB.with(|c| c.get()) else {
        return;
    };
    let _ = GdiFlush();

    let s = (dpi as f32 / 96.0).max(1.0);
    let cxf = (box_rect.left + box_rect.right) as f32 * 0.5;
    let cyf = (box_rect.top + box_rect.bottom) as f32 * 0.5;
    let (sr, sg, sb) = colorref_to_rgb(color);
    let half_extent = (9.5 * s).ceil() as i32;

    let px_min = (cxf.floor() as i32 - half_extent).max(0);
    let px_max = (cxf.ceil() as i32 + half_extent + 1).min(dib.w);
    let py_min = (cyf.floor() as i32 - half_extent).max(0);
    let py_max = (cyf.ceil() as i32 + half_extent + 1).min(dib.h);
    let buf = std::slice::from_raw_parts_mut(dib.ptr, (dib.w * dib.h) as usize);

    let stroke = 0.66 * s;

    for py in py_min..py_max {
        let row_off = (py * dib.w) as usize;
        let ly = py as f32 + 0.5 - cyf;
        for px in px_min..px_max {
            let lx = px as f32 + 0.5 - cxf;
            let d = match idx {
                0 => {
                    // 本机被控：对称护盾轮廓 + 中心实心安全核
                    let d_top_l = icon_sd_seg(lx, ly, 0.0, -5.2 * s, -4.4 * s, -3.7 * s);
                    let d_top_r = icon_sd_seg(lx, ly, 0.0, -5.2 * s, 4.4 * s, -3.7 * s);
                    let d_side_l = icon_sd_seg(lx, ly, -4.4 * s, -3.7 * s, -4.4 * s, 0.3 * s);
                    let d_side_r = icon_sd_seg(lx, ly, 4.4 * s, -3.7 * s, 4.4 * s, 0.3 * s);
                    let d_mid_l = icon_sd_seg(lx, ly, -4.4 * s, 0.3 * s, -2.5 * s, 3.2 * s);
                    let d_mid_r = icon_sd_seg(lx, ly, 4.4 * s, 0.3 * s, 2.5 * s, 3.2 * s);
                    let d_bot_l = icon_sd_seg(lx, ly, -2.5 * s, 3.2 * s, 0.0, 5.2 * s);
                    let d_bot_r = icon_sd_seg(lx, ly, 2.5 * s, 3.2 * s, 0.0, 5.2 * s);
                    let outline = d_top_l
                        .min(d_top_r)
                        .min(d_side_l)
                        .min(d_side_r)
                        .min(d_mid_l)
                        .min(d_mid_r)
                        .min(d_bot_l)
                        .min(d_bot_r)
                        - stroke;
                    let core = lx.hypot(ly + 0.15 * s) - 1.75 * s;
                    outline.min(core)
                }
                1 => {
                    // 虚拟显示器：对称宽屏圆角机身 + 支架立柱与底座
                    let screen = icon_sd_round_box(lx, ly + 1.15 * s, 5.3 * s, 3.5 * s, 1.45 * s).abs() - stroke;
                    let neck = icon_sd_seg(lx, ly, 0.0, 2.4 * s, 0.0, 4.5 * s) - 0.62 * s;
                    let base = icon_sd_seg(lx, ly, -2.7 * s, 4.65 * s, 2.7 * s, 4.65 * s) - 0.62 * s;
                    screen.min(neck).min(base)
                }
                2 => {
                    // 网络与中继：三枚空心环形节点 + 精确截断的连接拓扑线
                    let n1 = lx.hypot(ly + 3.9 * s);
                    let n2 = (lx + 4.3 * s).hypot(ly - 3.2 * s);
                    let n3 = (lx - 4.3 * s).hypot(ly - 3.2 * s);
                    let min_center = n1.min(n2).min(n3);
                    let ring_nodes = (min_center - 1.75 * s).abs() - 0.62 * s;

                    let s12 = icon_sd_seg(lx, ly, 0.0, -3.9 * s, -4.3 * s, 3.2 * s);
                    let s13 = icon_sd_seg(lx, ly, 0.0, -3.9 * s, 4.3 * s, 3.2 * s);
                    let s23 = icon_sd_seg(lx, ly, -4.3 * s, 3.2 * s, 4.3 * s, 3.2 * s);
                    let segs = s12.min(s13).min(s23) - 0.56 * s;
                    // 仅在环形节点外围绘制连线，保持圆环内部通透
                    let clipped_segs = segs.max(1.75 * s - min_center);
                    ring_nodes.min(clipped_segs)
                }
                _ => {
                    // 设置：双行极简滑块轨道 + 空心圆环拨钮（彻底解决三行拥挤粘连）
                    let k1 = (lx + 2.0 * s).hypot(ly + 2.55 * s);
                    let k2 = (lx - 2.0 * s).hypot(ly - 2.55 * s);
                    let min_k = k1.min(k2);
                    let rings = (min_k - 1.70 * s).abs() - 0.62 * s;

                    let t1 = icon_sd_seg(lx, ly, -5.1 * s, -2.55 * s, 5.1 * s, -2.55 * s);
                    let t2 = icon_sd_seg(lx, ly, -5.1 * s, 2.55 * s, 5.1 * s, 2.55 * s);
                    let tracks = (t1.min(t2) - 0.58 * s).max(1.95 * s - min_k);
                    rings.min(tracks)
                }
            };
            let a = (0.55 - d).clamp(0.0, 1.0);
            if a > 0.002 {
                blend_dib_pixel(&mut buf[row_off + px as usize], sr, sg, sb, a);
            }
        }
    }
}

unsafe fn draw_text_rect(
    hdc: HDC,
    font: HFONT,
    text: &str,
    mut rect: RECT,
    color: u32,
    flags: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
) {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let old_font = SelectObject(hdc, font);
    SetTextColor(hdc, COLORREF(color));
    let _ = DrawTextW(hdc, &mut wide, &mut rect, flags | DT_NOPREFIX);
    SelectObject(hdc, old_font);
}

unsafe fn create_font(height: i32, bold: bool, mono: bool) -> HFONT {
    let face = if mono {
        w!("Consolas")
    } else {
        w!("Microsoft YaHei UI")
    };
    CreateFontW(
        -height,
        0,
        0,
        0,
        if bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        face,
    )
}

fn launch_service_install_uac(hwnd: HWND) {
    let mut svc_path = std::env::current_exe().unwrap_or_default();
    svc_path.set_file_name("pc-service.exe");
    if !svc_path.exists() {
        set_inline_toast("未在同级目录找到 pc-service.exe", true);
        return;
    }
    let path_w: Vec<u16> = format!("{}\0", svc_path.display()).encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            hwnd,
            w!("runas"),
            PCWSTR(path_w.as_ptr()),
            w!("--install"),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
    set_inline_toast("已请求管理员权限注册开机自启服务", false);
}

fn get_hwnd_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; (len + 1) as usize];
        let copied = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..copied as usize])
    }
}

fn set_hwnd_text(hwnd: HWND, text: &str) {
    let w: Vec<u16> = format!("{text}\0").encode_utf16().collect();
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(w.as_ptr()));
    }
}

pub fn open_browser_url(url: &str) {
    let url_w: Vec<u16> = format!("{url}\0").encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(url_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
}
