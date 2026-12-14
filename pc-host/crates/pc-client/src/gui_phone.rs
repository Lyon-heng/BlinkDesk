//! 手机专属控制窗口（与 PC 远控窗口彻底区分）：
//!
//! 1. **只显示手机屏幕大小**：首帧到达与横竖屏旋转时自动精准贴合手机原始宽高比，拖拽缩放（WM_SIZING）
//!    始终锁定画面比例，彻底消除左右/上下大面积留白；
//! 2. **手机原生形态**：34px 无边框极简顶栏（设备名 + 实时 FPS + 声音开关 + 最小化/关闭）+
//!    46px 右侧手机侧键条（音量+/音量-/声音/旋转/粘贴/截图/息屏或锁屏/更多）+
//!    40px 底部安卓三大金刚导航栏（返回 / 主页 / 最近），整体窗口尺寸贴紧手机机身；
//! 3. **全链路统一**：同时服务 WebRTC App（同局域网/异地跨网）、Scrcpy（USB/无线极速）与 NectarLink。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use pc_core::protocol::{BinaryKeyFrame, MouseButton, PointerAction, PointerFrame};
use tokio::sync::mpsc::UnboundedSender;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, FillRect, GdiFlush, GetMonitorInfoW,
    InvalidateRect, MonitorFromWindow, ScreenToClient, SelectObject, SetBkMode, SetBrushOrgEx,
    SetStretchBltMode, SetTextColor, StretchDIBits, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_SWISS,
    HALFTONE, HBITMAP, HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, MapVirtualKeyW, SetFocus, TrackMouseEvent, MAPVK_VK_TO_VSC, TME_LEAVE,
    TRACKMOUSEEVENT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetClientRect, GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
    LoadCursorW, LoadIconW, LoadImageW, PostQuitMessage, RegisterClassExW, SendMessageW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, GWL_STYLE, HICON, HMENU,
    HTCAPTION, HTCLIENT, HTTOP, HTTOPLEFT, HTTOPRIGHT, HWND_NOTOPMOST, HWND_TOPMOST, ICON_BIG,
    ICON_SMALL, IDC_ARROW, IDC_HAND, IMAGE_ICON, LR_DEFAULTCOLOR, MSG, NCCALCSIZE_PARAMS,
    SM_CXICON, SM_CXSCREEN, SM_CXSMICON, SM_CYICON, SM_CYSCREEN, SM_CYSMICON, SWP_FRAMECHANGED,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_MINIMIZE, SW_SHOW, WINDOW_EX_STYLE,
    WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_NCCALCSIZE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETFOCUS, WM_SETICON, WM_SIZING, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WNDCLASSEXW,
    WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_POPUP, WS_SYSMENU,
    WS_THICKFRAME, WS_VISIBLE,
};

#[link(name = "imm32")]
extern "system" {
    fn ImmAssociateContext(hwnd: isize, himc: isize) -> isize;
}

use crate::gui::InputEvent;
use crate::scrcpy::{PhoneCommand, PhoneShared};
use crate::video::{Frame, FrameStore};

const WM_MOUSELEAVE_MSG: u32 = 0x02A3;
const WM_MOUSEHWHEEL_MSG: u32 = 0x020E;
const WM_APP_NEW_FRAME_PHONE: u32 = WM_APP + 1;

// LiquidGlass-Vue 冰晶高透零黑色手机壳视觉体系（与 DESIGN.md 完全同步）
const COL_BG: u32 = 0x00F5F0ED; // #EDF0F5 无画面占位柔和折射雾底
const COL_CHROME: u32 = 0x00FFFFFF; // #FFFFFF 纯白机身顶栏/侧键条/底栏
const COL_BORDER: u32 = 0x00F2E5DC; // #DCE5F2 1px 冰晶细描边
const COL_BORDER_STRONG: u32 = 0x00E8D3C3; // #C3D3E8 浮层描边
const COL_SURFACE_2: u32 = 0x00FCF8F6; // #F6F8FC 内凹晶面按键底
const COL_HOVER: u32 = 0x00FFEEDC; // #DCEEFF 冰晶悬停底
const COL_TEXT: u32 = 0x001F1714; // #14171F 深曜石主字
const COL_DIM: u32 = 0x0068554B; // #4B5568 次字
const COL_MUTED: u32 = 0x0099857A; // #7A8599 弱字
const COL_ACCENT: u32 = 0x00FF9132; // #3291FF LiquidGlass-Vue 晶蓝主色
const COL_ACCENT_SOFT: u32 = 0x00FFEEDC; // #DCEEFF 冰晶淡蓝胶囊底
const COL_ACCENT_BORDER: u32 = 0x00FFC28E; // #8EC2FF 冰晶蓝描边
const COL_GREEN: u32 = 0x004A8A0E; // #0E8A4A LIVE 翠绿字
const COL_GREEN_SOFT: u32 = 0x00E7F5DC; // #DCF5E7 LIVE 胶囊底
const COL_GREEN_BORDER: u32 = 0x00A7E3C2; // #A7E3C2 LIVE 胶囊边
const COL_DANGER: u32 = 0x001C1CB9; // #B91C1C 录制红/关闭红
const COL_DANGER_SOFT: u32 = 0x00E2E2FE; // #FEE2E2 柔红底
const COL_CLOSE_HOVER: u32 = 0x002311E8; // #E81123 标准关闭悬停红

// 极简紧凑手机框架尺寸：画面区严格等于手机屏幕比例，零多余空白
const TOP_H: i32 = 34;
const RAIL_W: i32 = 46;
const BOTTOM_H: i32 = 40;
const WIN_BTN_W: i32 = 36;
const AUDIO_PILL_W: i32 = 54;

const HIT_WIN_MIN: usize = 1;
const HIT_WIN_CLOSE: usize = 2;
const HIT_TOP_AUDIO: usize = 3;
const HIT_NAV_BACK: usize = 10;
const HIT_NAV_HOME: usize = 11;
const HIT_NAV_RECENTS: usize = 12;
const HIT_RAIL_BASE: usize = 20;
const HIT_MORE_BASE: usize = 40;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RailAct {
    VolUp,
    VolDown,
    PhoneMuteOnly,
    Rotate,
    Paste,
    Screenshot,
    ScreenOrLock,
    MoreMenu,
}

const RAIL_ITEMS: [(RailAct, &str); 8] = [
    (RailAct::VolUp, "音+"),
    (RailAct::VolDown, "音-"),
    (RailAct::PhoneMuteOnly, "机静音"),
    (RailAct::Rotate, "旋转"),
    (RailAct::Paste, "粘贴"),
    (RailAct::Screenshot, "截图"),
    (RailAct::ScreenOrLock, "息屏"),
    (RailAct::MoreMenu, "更多"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum MoreAct {
    PhoneMuteOnly,
    Notifications,
    Power,
    Fullscreen,
    ToggleRecord,
    CycleQuality,
    CycleFps,
}

/// 画质档位（仅 Scrcpy 模式显示）：max_size 传 0 表示原画。
const QUALITY_OPTIONS: [(&str, u32); 4] = [
    ("原画", 0),
    ("1080p", 1080),
    ("900p", 900),
    ("720p", 720),
];
const FPS_CHOICES: [u32; 5] = [30, 60, 90, 120, 144];

struct PhoneGuiState {
    store: Arc<FrameStore>,
    input_tx: UnboundedSender<InputEvent>,
    cmd_tx: UnboundedSender<PhoneCommand>,
    shared: PhoneShared,
    stop_flag: Arc<AtomicBool>,
    tracking_mouse: bool,
    seq: u32,
    video_rect: RECT,
    last_seq: u64,
    mem_dc: HDC,
    mem_bitmap: HBITMAP,
    mem_bits: *mut u32,
    mem_old_bitmap: HGDIOBJ,
    mem_w: i32,
    mem_h: i32,
    fullscreen: bool,
    saved_style: isize,
    saved_rect: RECT,
    font_ui: HFONT,
    font_ui_bold: HFONT,
    font_small: HFONT,
    font_micro: HFONT,
    quality_idx: usize,
    fps_idx: usize,
    left_down: bool,
    hover: Option<usize>,
    show_more: bool,
    /// 已自动适配过的手机源画面尺寸（用于首帧贴合与横竖屏旋转自动调窗）。
    fitted_src: (i32, i32),
    stats_frames: u64,
    stats_instant: Instant,
    stats_fps: f32,
}

impl PhoneGuiState {
    fn more_items(&self) -> Vec<(MoreAct, &'static str)> {
        let mut out = vec![
            (MoreAct::PhoneMuteOnly, "手机静音 · 仅电脑播"),
            (MoreAct::Notifications, "下拉通知栏"),
            (MoreAct::Power, "电源 / 锁屏"),
            (MoreAct::Fullscreen, "全屏切换 (F11)"),
        ];
        if !self.shared.is_webrtc {
            out.push((MoreAct::ToggleRecord, "录制手机画面"));
            out.push((MoreAct::CycleQuality, "投屏画质"));
            out.push((MoreAct::CycleFps, "目标帧率"));
        }
        out
    }

    fn is_muted(&self) -> bool {
        self.shared
            .audio_mute
            .as_ref()
            .map(|f| f.load(Ordering::Relaxed))
            .unwrap_or(true)
    }

    fn toggle_mute(&self) {
        if let Some(flag) = self.shared.audio_mute.as_ref() {
            let next = !flag.load(Ordering::Relaxed);
            flag.store(next, Ordering::Relaxed);
            self.shared.push_notice(if next {
                "已静音手机声音"
            } else {
                "已开启手机声音播放"
            });
        } else {
            self.shared.push_notice("当前连接暂未启用音频通道");
        }
    }
}

pub fn run(
    store: Arc<FrameStore>,
    title: String,
    input_tx: UnboundedSender<InputEvent>,
    cmd_tx: UnboundedSender<PhoneCommand>,
    shared: PhoneShared,
    stop_flag: Arc<AtomicBool>,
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
        .or_else(|_| LoadIconW(hinstance, PCWSTR(1usize as *const u16)))
        .unwrap_or(icon_big);

        let class_name = w!("BlinkDeskPhoneWindowV2");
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
            -13, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Microsoft YaHei UI"),
        );
        let font_ui_bold = CreateFontW(
            -13, 0, 0, 0, 600, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Microsoft YaHei UI"),
        );
        let font_small = CreateFontW(
            -12, 0, 0, 0, 500, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Microsoft YaHei UI"),
        );
        let font_micro = CreateFontW(
            -11, 0, 0, 0, 500, 0, 0, 0, DEFAULT_CHARSET.0 as u32, OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32, CLEARTYPE_QUALITY.0 as u32,
            (DEFAULT_PITCH.0 | FF_SWISS.0) as u32, w!("Microsoft YaHei UI"),
        );

        let cfg = *shared.config.lock().unwrap();
        let quality_idx = QUALITY_OPTIONS
            .iter()
            .position(|(_, max)| *max == cfg.max_size)
            .unwrap_or(1);
        let fps_idx = FPS_CHOICES
            .iter()
            .position(|&f| f == cfg.target_fps)
            .unwrap_or(1);

        let title_w: Vec<u16> = format!("{title}\0").encode_utf16().collect();
        let state = Box::new(PhoneGuiState {
            store,
            input_tx,
            cmd_tx,
            shared,
            stop_flag,
            tracking_mouse: false,
            seq: 1,
            video_rect: RECT::default(),
            last_seq: u64::MAX,
            mem_dc: HDC::default(),
            mem_bitmap: HBITMAP::default(),
            mem_bits: std::ptr::null_mut(),
            mem_old_bitmap: HGDIOBJ::default(),
            mem_w: 0,
            mem_h: 0,
            fullscreen: false,
            saved_style: 0,
            saved_rect: RECT::default(),
            font_ui,
            font_ui_bold,
            font_small,
            font_micro,
            quality_idx,
            fps_idx,
            left_down: false,
            hover: None,
            show_more: false,
            fitted_src: (0, 0),
            stats_frames: 0,
            stats_instant: Instant::now(),
            stats_fps: 0.0,
        });
        let state_ptr = Box::into_raw(state);

        // 初始窗口直接按常见竖屏手机 9:19.5 比例精准贴合（首帧到达后立刻按真实手机分辨率二次微调）
        let win_style = WS_OVERLAPPED
            | WS_CAPTION
            | WS_SYSMENU
            | WS_MINIMIZEBOX
            | WS_MAXIMIZEBOX
            | WS_THICKFRAME
            | WS_VISIBLE;
        let scr_w = GetSystemMetrics(SM_CXSCREEN).max(1024);
        let scr_h = GetSystemMetrics(SM_CYSCREEN).max(720);
        let (init_cw, init_ch) = calc_phone_client_size(468, 1024, scr_w, scr_h);
        let (outer_w, outer_h) = client_to_outer_size(init_cw, init_ch, win_style);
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

        // 立刻触发 WM_NCCALCSIZE 生效无边框一体化顶栏，同时保留 Windows 11 原生圆角与阴影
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

        let _ = ImmAssociateContext(hwnd.0 as isize, 0);

        if let Some(st) = state_from(hwnd) {
            st.store.set_notify_hwnd(hwnd.0 as isize);
        }
        SetTimer(hwnd, 1, 200, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

/// 根据手机实际画面尺寸与电脑屏幕分辨率，计算恰好贴合手机屏幕的客户区尺寸（含顶栏、底栏与 46px 侧键条）。
fn calc_phone_client_size(src_w: i32, src_h: i32, scr_w: i32, scr_h: i32) -> (i32, i32) {
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let max_vid_h = (scr_h - TOP_H - BOTTOM_H - 96).max(420);
    let max_vid_w = (scr_w - RAIL_W - 96).max(320);

    let (vid_w, vid_h) = if src_h >= src_w {
        // 竖屏手机：默认高度占桌面 ~78%，宽度严格跟随手机比例，绝不留黑边/白边
        let target_h = ((scr_h as f32 * 0.78).round() as i32).clamp(520, max_vid_h.min(820));
        let mut w = (target_h as f32 * sw / sh).round() as i32;
        let mut h = target_h;
        if w > max_vid_w {
            w = max_vid_w;
            h = (w as f32 * sh / sw).round() as i32;
        }
        (w.max(280), h.max(420))
    } else {
        // 横屏手机（看视频/玩游戏自动旋转）：宽度占桌面 ~62%，高度严格跟随比例
        let target_w = ((scr_w as f32 * 0.62).round() as i32).clamp(640, max_vid_w.min(1080));
        let mut h = (target_w as f32 * sh / sw).round() as i32;
        let mut w = target_w;
        if h > max_vid_h {
            h = max_vid_h;
            w = (h as f32 * sw / sh).round() as i32;
        }
        (w.max(480), h.max(280))
    };

    (vid_w + RAIL_W, TOP_H + vid_h + BOTTOM_H)
}

unsafe fn client_to_outer_size(cw: i32, ch: i32, style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE) -> (i32, i32) {
    let mut adj = RECT {
        left: 0,
        top: 0,
        right: cw,
        bottom: ch,
    };
    let _ = AdjustWindowRectEx(&mut adj, style, false, WINDOW_EX_STYLE::default());
    // 顶部标题栏由 WM_NCCALCSIZE 回收，仅保留左右与底部缩放边
    let border_lr = (adj.right - adj.left) - cw;
    let border_b = (adj.bottom - ch).max(0);
    (cw + border_lr, ch + border_b)
}

/// 当首帧到达或手机横竖屏切换时，自动把窗口精准贴合到手机真实屏幕尺寸（保持窗口中心不动）。
unsafe fn snap_window_to_phone_aspect(hwnd: HWND, state: &mut PhoneGuiState, src_w: i32, src_h: i32) {
    if state.fullscreen || src_w <= 0 || src_h <= 0 {
        return;
    }
    let (prev_w, prev_h) = state.fitted_src;
    if prev_w > 0 && prev_h > 0 {
        let prev_ratio = prev_w as f32 / prev_h as f32;
        let cur_ratio = src_w as f32 / src_h as f32;
        if (prev_ratio - cur_ratio).abs() < 0.03 {
            return;
        }
        let prev_land = prev_w > prev_h;
        let cur_land = src_w > src_h;
        if prev_land != cur_land {
            state.shared.push_notice(if cur_land {
                "检测到手机横屏 · 已自动切换为横屏显示"
            } else {
                "检测到手机竖屏 · 已自动切换为竖屏显示"
            });
        }
    }
    state.fitted_src = (src_w, src_h);

    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (work_left, work_top, work_w, work_h) = if GetMonitorInfoW(monitor, &mut info).as_bool() {
        (
            info.rcWork.left,
            info.rcWork.top,
            (info.rcWork.right - info.rcWork.left).max(800),
            (info.rcWork.bottom - info.rcWork.top).max(600),
        )
    } else {
        (
            0,
            0,
            GetSystemMetrics(SM_CXSCREEN).max(1024),
            GetSystemMetrics(SM_CYSCREEN).max(720),
        )
    };

    let (cw, ch) = calc_phone_client_size(src_w, src_h, work_w, work_h);
    let style = windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
        GetWindowLongPtrW(hwnd, GWL_STYLE) as u32,
    );
    let (outer_w, outer_h) = client_to_outer_size(cw, ch, style);

    let mut cur = RECT::default();
    let _ = GetWindowRect(hwnd, &mut cur);
    let cx = (cur.left + cur.right) / 2;
    let cy = (cur.top + cur.bottom) / 2;
    let new_x = (cx - outer_w / 2).clamp(work_left + 8, (work_left + work_w - outer_w - 8).max(work_left + 8));
    let new_y = (cy - outer_h / 2).clamp(work_top + 8, (work_top + work_h - outer_h - 8).max(work_top + 8));

    let _ = SetWindowPos(
        hwnd,
        HWND::default(),
        new_x,
        new_y,
        outer_w,
        outer_h,
        SWP_NOZORDER | SWP_SHOWWINDOW,
    );
}

unsafe fn state_from(hwnd: HWND) -> Option<&'static mut PhoneGuiState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PhoneGuiState;
    ptr.as_mut()
}

fn win_close_rect(cw: i32) -> RECT {
    RECT { left: cw - WIN_BTN_W, top: 0, right: cw, bottom: TOP_H }
}

fn win_min_rect(cw: i32) -> RECT {
    RECT { left: cw - WIN_BTN_W * 2, top: 0, right: cw - WIN_BTN_W, bottom: TOP_H }
}

fn top_audio_rect(cw: i32) -> RECT {
    let right = cw - WIN_BTN_W * 2 - 6;
    RECT { left: right - AUDIO_PILL_W, top: 5, right, bottom: TOP_H - 5 }
}

fn rail_btn_rect(cw: i32, ch: i32, idx: usize) -> RECT {
    let left = cw - RAIL_W + 4;
    let count = RAIL_ITEMS.len() as i32;
    let avail = (ch - TOP_H - 12).max(200);
    // 竖屏保持宽裕 44px 步距 / 38px 高度；横屏窗口变矮时自动压缩步距，确保全部 8 个按钮（含「更多」）完整可见
    let step = (avail / count).clamp(26, 44);
    let btn_h = (step - 5).clamp(22, 38);
    let top_pad = if step >= 42 { 10 } else { 6 };
    let top = TOP_H + top_pad + (idx as i32) * step;
    RECT {
        left,
        top,
        right: cw - 4,
        bottom: top + btn_h,
    }
}

fn nav_btn_rect(cw: i32, ch: i32, idx: usize) -> RECT {
    let vid_w = (cw - RAIL_W).max(180);
    let btn_w = (vid_w / 3).clamp(64, 118);
    let total_w = btn_w * 3;
    let start_x = (vid_w - total_w) / 2;
    let y0 = ch - BOTTOM_H + 5;
    RECT {
        left: start_x + (idx as i32) * btn_w + 4,
        top: y0,
        right: start_x + ((idx as i32) + 1) * btn_w - 4,
        bottom: ch - 5,
    }
}

fn more_panel_rect(cw: i32, ch: i32, count: usize) -> RECT {
    let w = 186;
    let item_h = 32;
    let h = 12 + item_h * (count as i32);
    let right = cw - RAIL_W - 8;
    let left = (right - w).max(8);
    let bottom = (ch - BOTTOM_H - 8).min(rail_btn_rect(cw, ch, RAIL_ITEMS.len() - 1).bottom);
    let top = (bottom - h).max(TOP_H + 6);
    RECT { left, top, right, bottom: top + h }
}

fn more_item_rect(panel: RECT, idx: usize) -> RECT {
    let y = panel.top + 6 + (idx as i32) * 32;
    RECT {
        left: panel.left + 6,
        top: y,
        right: panel.right - 6,
        bottom: y + 30,
    }
}

fn point_in_rect(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn hit_test(state: &PhoneGuiState, cw: i32, ch: i32, x: i32, y: i32) -> Option<usize> {
    if state.fullscreen {
        return None;
    }
    if point_in_rect(win_close_rect(cw), x, y) {
        return Some(HIT_WIN_CLOSE);
    }
    if point_in_rect(win_min_rect(cw), x, y) {
        return Some(HIT_WIN_MIN);
    }
    if point_in_rect(top_audio_rect(cw), x, y) {
        return Some(HIT_TOP_AUDIO);
    }
    if state.show_more {
        let items = state.more_items();
        let panel = more_panel_rect(cw, ch, items.len());
        for i in 0..items.len() {
            if point_in_rect(more_item_rect(panel, i), x, y) {
                return Some(HIT_MORE_BASE + i);
            }
        }
        if point_in_rect(panel, x, y) {
            return Some(usize::MAX);
        }
    }
    for i in 0..RAIL_ITEMS.len() {
        let r = rail_btn_rect(cw, ch, i);
        if r.bottom <= ch - 2 && point_in_rect(r, x, y) {
            return Some(HIT_RAIL_BASE + i);
        }
    }
    if point_in_rect(nav_btn_rect(cw, ch, 0), x, y) {
        return Some(HIT_NAV_BACK);
    }
    if point_in_rect(nav_btn_rect(cw, ch, 1), x, y) {
        return Some(HIT_NAV_HOME);
    }
    if point_in_rect(nav_btn_rect(cw, ch, 2), x, y) {
        return Some(HIT_NAV_RECENTS);
    }
    None
}

fn content_size(shared: &PhoneShared, frame: &Frame) -> (i32, i32) {
    if frame.src_width > 0 && frame.src_height > 0 {
        return (frame.src_width, frame.src_height);
    }
    let w = shared.width.load(Ordering::Relaxed);
    let h = shared.height.load(Ordering::Relaxed);
    if w > 0 && h > 0 {
        return (w as i32, h as i32);
    }
    (468, 1024)
}

fn normalize(state: &PhoneGuiState, x: i32, y: i32) -> Option<(f32, f32)> {
    let r = state.video_rect;
    if !point_in_rect(r, x, y) {
        return None;
    }
    let w = (r.right - r.left).max(1);
    let h = (r.bottom - r.top).max(1);
    Some(((x - r.left) as f32 / w as f32, (y - r.top) as f32 / h as f32))
}

fn send_pointer(
    state: &mut PhoneGuiState,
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

fn send_key(state: &mut PhoneGuiState, is_down: bool, vk: u16, scan: u16, is_extended: bool) {
    let mut modifiers = 0u8;
    unsafe {
        if (GetKeyState(0x11) as u16 & 0x8000) != 0 {
            modifiers |= 0b0001;
        }
        if (GetKeyState(0x10) as u16 & 0x8000) != 0 {
            modifiers |= 0b0010;
        }
        if (GetKeyState(0x12) as u16 & 0x8000) != 0 {
            modifiers |= 0b0100;
        }
    }
    let _ = state.input_tx.send(InputEvent::Key(BinaryKeyFrame {
        is_down,
        is_extended,
        modifiers_mask: modifiers,
        vk_code: vk,
        scan_code: scan,
    }));
}

fn quality_label(max_size: u32) -> &'static str {
    QUALITY_OPTIONS
        .iter()
        .find(|(_, v)| *v == max_size)
        .map(|(n, _)| *n)
        .unwrap_or("原画")
}

unsafe fn handle_rail(hwnd: HWND, state: &mut PhoneGuiState, idx: usize) {
    let (act, lbl) = RAIL_ITEMS[idx];
    tracing::info!(idx, lbl, "点击手机侧栏按钮");
    if act != RailAct::MoreMenu {
        state.show_more = false;
    }
    match act {
        RailAct::VolUp => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("vol_up"));
        }
        RailAct::VolDown => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("vol_down"));
        }
        RailAct::PhoneMuteOnly => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("toggle_phone_mute"));
        }
        RailAct::Rotate => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("rotate"));
        }
        RailAct::Paste => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("paste_clipboard"));
        }
        RailAct::Screenshot => match save_screenshot(&state.store.latest()) {
            Ok(path) => state.shared.push_notice(format!("截图已保存：{path}")),
            Err(err) => state.shared.push_notice(format!("截图失败：{err}")),
        },
        RailAct::ScreenOrLock => {
            if state.shared.is_webrtc {
                let _ = state.cmd_tx.send(PhoneCommand::Action("power"));
            } else {
                let _ = state.cmd_tx.send(PhoneCommand::Action("toggle_screen_power"));
            }
        }
        RailAct::MoreMenu => {
            state.show_more = !state.show_more;
        }
    }
    let _ = InvalidateRect(hwnd, None, false);
}

unsafe fn handle_more(hwnd: HWND, state: &mut PhoneGuiState, idx: usize) {
    let items = state.more_items();
    let Some((act, _)) = items.get(idx).copied() else {
        return;
    };
    state.show_more = false;
    match act {
        MoreAct::PhoneMuteOnly => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("toggle_phone_mute"));
        }
        MoreAct::Notifications => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("notifications"));
        }
        MoreAct::Power => {
            let _ = state.cmd_tx.send(PhoneCommand::Action("power"));
        }
        MoreAct::Fullscreen => toggle_fullscreen(hwnd, state),
        MoreAct::ToggleRecord => {
            let _ = state.cmd_tx.send(PhoneCommand::ToggleRecord);
        }
        MoreAct::CycleQuality => {
            state.quality_idx = (state.quality_idx + 1) % QUALITY_OPTIONS.len();
            let max_size = QUALITY_OPTIONS[state.quality_idx].1;
            let fps = FPS_CHOICES[state.fps_idx];
            let _ = state.cmd_tx.send(PhoneCommand::Restart { max_size, target_fps: fps });
            state.shared.push_notice(format!("切换画质：{} / {}fps", quality_label(max_size), fps));
        }
        MoreAct::CycleFps => {
            state.fps_idx = (state.fps_idx + 1) % FPS_CHOICES.len();
            let max_size = QUALITY_OPTIONS[state.quality_idx].1;
            let fps = FPS_CHOICES[state.fps_idx];
            let _ = state.cmd_tx.send(PhoneCommand::Restart { max_size, target_fps: fps });
            state.shared.push_notice(format!("切换帧率：{} / {}fps", quality_label(max_size), fps));
        }
    }
    let _ = InvalidateRect(hwnd, None, false);
}

fn toggle_fullscreen(hwnd: HWND, state: &mut PhoneGuiState) {
    unsafe {
        if !state.fullscreen {
            state.saved_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
            let _ = GetWindowRect(hwnd, &mut state.saved_rect);
            SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP.0 | WS_VISIBLE.0) as isize);
            let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let (mut left, mut top, mut width, mut height) = (0, 0, 1280, 800);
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
            let is_fs = state_from(hwnd).map(|s| s.fullscreen).unwrap_or(false);
            if wparam.0 != 0 && !is_fs {
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let frame_x = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSIZEFRAME)
                    + GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXPADDEDBORDER);
                let frame_y = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSIZEFRAME)
                    + GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXPADDEDBORDER);
                params.rgrc[0].left += frame_x;
                params.rgrc[0].right -= frame_x;
                params.rgrc[0].bottom -= frame_y;
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_NCHITTEST => {
            if let Some(state) = state_from(hwnd) {
                if !state.fullscreen {
                    let mut pt = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let _ = ScreenToClient(hwnd, &mut pt);
                    let mut client = RECT::default();
                    let _ = GetClientRect(hwnd, &mut client);
                    let cw = client.right.max(1);
                    let ch = client.bottom.max(1);
                    if pt.y >= 0 && pt.y < 5 {
                        if pt.x < 8 {
                            return LRESULT(HTTOPLEFT as isize);
                        }
                        if pt.x > cw - 8 {
                            return LRESULT(HTTOPRIGHT as isize);
                        }
                        return LRESULT(HTTOP as isize);
                    }
                    if pt.y >= 0 && pt.y < TOP_H && pt.x >= 0 && pt.x < cw {
                        if hit_test(state, cw, ch, pt.x, pt.y).is_some() {
                            return LRESULT(HTCLIENT as isize);
                        }
                        return LRESULT(HTCAPTION as isize);
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SIZING => {
            // 拖拽缩放窗口时始终严格锁定手机屏幕宽高比，彻底避免拉出难看空白边
            if let Some(state) = state_from(hwnd) {
                if !state.fullscreen {
                    let frame = state.store.latest();
                    let (src_w, src_h) = content_size(&state.shared, &frame);
                    let ratio = src_w.max(1) as f32 / src_h.max(1) as f32;
                    let rect = &mut *(lparam.0 as *mut RECT);
                    let mut wr = RECT::default();
                    let mut cr = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut wr);
                    let _ = GetClientRect(hwnd, &mut cr);
                    let extra_w = ((wr.right - wr.left) - (cr.right - cr.left)).max(0) + RAIL_W;
                    let extra_h = ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0) + TOP_H + BOTTOM_H;

                    let edge = wparam.0 as u32;
                    let drag_vertical = edge == 3 || edge == 6; // WMSZ_TOP / WMSZ_BOTTOM
                    if drag_vertical {
                        let vid_h = ((rect.bottom - rect.top) - extra_h).max(260);
                        let vid_w = (vid_h as f32 * ratio).round() as i32;
                        rect.right = rect.left + vid_w + extra_w;
                    } else {
                        let vid_w = ((rect.right - rect.left) - extra_w).max(220);
                        let vid_h = (vid_w as f32 / ratio).round() as i32;
                        if edge == 4 || edge == 5 {
                            rect.top = rect.bottom - (vid_h + extra_h);
                        } else {
                            rect.bottom = rect.top + vid_h + extra_h;
                        }
                    }
                    return LRESULT(1);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                if let Some(state) = state_from(hwnd) {
                    if state.hover.is_some() {
                        if let Ok(hand) = LoadCursorW(HINSTANCE::default(), IDC_HAND) {
                            let _ = SetCursor(hand);
                            return LRESULT(1);
                        }
                    }
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_APP_NEW_FRAME_PHONE => {
            if let Some(state) = state_from(hwnd) {
                state.store.clear_notify_pending();
                let frame = state.store.latest();
                if frame.src_width > 0 && frame.src_height > 0 {
                    snap_window_to_phone_aspect(hwnd, state, frame.src_width, frame.src_height);
                }
            }
            let _ = InvalidateRect(hwnd, None, false);
            LRESULT(0)
        }
        WM_MOUSELEAVE_MSG => {
            if let Some(state) = state_from(hwnd) {
                state.tracking_mouse = false;
                state.left_down = false;
                if state.hover.take().is_some() {
                    let _ = InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if let Some(state) = state_from(hwnd) {
                let frame = state.store.latest();
                if frame.src_width > 0 && frame.src_height > 0 {
                    snap_window_to_phone_aspect(hwnd, state, frame.src_width, frame.src_height);
                }
                let now = Instant::now();
                let frames = state.store.decoded_frames.load(Ordering::Relaxed);
                let dt = now.duration_since(state.stats_instant).as_secs_f32();
                if dt >= 0.5 {
                    state.stats_fps = frames.saturating_sub(state.stats_frames) as f32 / dt;
                    state.stats_frames = frames;
                    state.stats_instant = now;
                }
                let device = state.shared.device_name.lock().unwrap().clone();
                let title = format!("BlinkDesk 手机 · {device}");
                let wide: Vec<u16> = format!("{title}\0").encode_utf16().collect();
                let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
                let _ = InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(state) = state_from(hwnd) {
                if !state.tracking_mouse {
                    state.tracking_mouse = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                }
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let (cw, ch) = client_size(hwnd);
                let new_hover = hit_test(state, cw, ch, x, y);
                if new_hover != state.hover {
                    state.hover = new_hover;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                if state.left_down {
                    if let Some((nx, ny)) = normalize(state, x, y) {
                        send_pointer(state, PointerAction::Move, MouseButton::Left, nx, ny, 0);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let _ = SetFocus(hwnd);
            if let Some(state) = state_from(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let (cw, ch) = client_size(hwnd);
                match hit_test(state, cw, ch, x, y) {
                    Some(HIT_WIN_MIN) => {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    Some(HIT_WIN_CLOSE) => {
                        state.stop_flag.store(true, Ordering::Relaxed);
                        let _ = state.cmd_tx.send(PhoneCommand::Stop);
                        let _ = DestroyWindow(hwnd);
                    }
                    Some(HIT_TOP_AUDIO) => {
                        state.toggle_mute();
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    Some(HIT_NAV_BACK) => {
                        state.show_more = false;
                        let _ = state.cmd_tx.send(PhoneCommand::Action("back"));
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    Some(HIT_NAV_HOME) => {
                        state.show_more = false;
                        let _ = state.cmd_tx.send(PhoneCommand::Action("home"));
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    Some(HIT_NAV_RECENTS) => {
                        state.show_more = false;
                        let _ = state.cmd_tx.send(PhoneCommand::Action("recents"));
                        let _ = InvalidateRect(hwnd, None, false);
                    }
                    Some(id) if id >= HIT_RAIL_BASE && id < HIT_RAIL_BASE + RAIL_ITEMS.len() => {
                        handle_rail(hwnd, state, id - HIT_RAIL_BASE);
                    }
                    Some(id) if id >= HIT_MORE_BASE && id < HIT_MORE_BASE + 16 => {
                        handle_more(hwnd, state, id - HIT_MORE_BASE);
                    }
                    Some(_) => {}
                    None => {
                        if state.show_more {
                            state.show_more = false;
                            let _ = InvalidateRect(hwnd, None, false);
                        } else if let Some((nx, ny)) = normalize(state, x, y) {
                            state.left_down = true;
                            send_pointer(state, PointerAction::Down, MouseButton::Left, nx, ny, 0);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(state) = state_from(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if state.left_down {
                    let (nx, ny) = normalize(state, x, y).unwrap_or_else(|| {
                        let r = state.video_rect;
                        let cx = x.clamp(r.left, r.right.saturating_sub(1));
                        let cy = y.clamp(r.top, r.bottom.saturating_sub(1));
                        normalize(state, cx, cy).unwrap_or((0.5, 0.5))
                    });
                    send_pointer(state, PointerAction::Up, MouseButton::Left, nx, ny, 0);
                    state.left_down = false;
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(state) = state_from(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if point_in_rect(state.video_rect, x, y) {
                    let _ = state.cmd_tx.send(PhoneCommand::Action("back"));
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONDOWN => LRESULT(0),
        WM_MBUTTONUP => {
            if let Some(state) = state_from(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if point_in_rect(state.video_rect, x, y) {
                    let _ = state.cmd_tx.send(PhoneCommand::Action("home"));
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(state) = state_from(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                if let Some((nx, ny)) = normalize(state, pt.x, pt.y) {
                    send_pointer(state, PointerAction::Wheel, MouseButton::None, nx, ny, delta);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEHWHEEL_MSG => {
            if let Some(state) = state_from(hwnd) {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                if let Some((nx, ny)) = normalize(state, pt.x, pt.y) {
                    send_pointer(state, PointerAction::HWheel, MouseButton::None, nx, ny, delta);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(state) = state_from(hwnd) {
                let vk = (wparam.0 & 0xFFFF) as u16;
                let extended = (lparam.0 & (1 << 24)) != 0;
                if vk == 0x7A {
                    toggle_fullscreen(hwnd, state);
                    return LRESULT(0);
                }
                if vk == 0x1B && state.fullscreen {
                    toggle_fullscreen(hwnd, state);
                    return LRESULT(0);
                }
                let scan = if ((lparam.0 >> 16) & 0xFF) != 0 {
                    ((lparam.0 >> 16) & 0xFF) as u16
                } else {
                    MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16
                };
                send_key(state, true, vk, scan, extended);
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if let Some(state) = state_from(hwnd) {
                let vk = (wparam.0 & 0xFFFF) as u16;
                if vk == 0x7A || (vk == 0x1B && state.fullscreen) {
                    return LRESULT(0);
                }
                let extended = (lparam.0 & (1 << 24)) != 0;
                let scan = if ((lparam.0 >> 16) & 0xFF) != 0 {
                    ((lparam.0 >> 16) & 0xFF) as u16
                } else {
                    MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) as u16
                };
                send_key(state, false, vk, scan, extended);
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(state) = state_from(hwnd) {
                state.left_down = false;
            }
            LRESULT(0)
        }
        WM_SETFOCUS => LRESULT(0),
        WM_CLOSE => {
            if let Some(state) = state_from(hwnd) {
                state.stop_flag.store(true, Ordering::Relaxed);
                let _ = state.cmd_tx.send(PhoneCommand::Stop);
            }
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PhoneGuiState;
            if !ptr.is_null() {
                if let Some(state) = ptr.as_ref() {
                    state.store.set_notify_hwnd(0);
                    for font in [state.font_ui, state.font_ui_bold, state.font_small, state.font_micro] {
                        if !font.0.is_null() {
                            let _ = DeleteObject(font);
                        }
                    }
                    if !state.mem_dc.is_invalid() {
                        if !state.mem_bitmap.is_invalid() {
                            let _ = SelectObject(state.mem_dc, state.mem_old_bitmap);
                            let _ = DeleteObject(state.mem_bitmap);
                        }
                        let _ = DeleteDC(state.mem_dc);
                    }
                }
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn client_size(hwnd: HWND) -> (i32, i32) {
    unsafe {
        let mut client = RECT::default();
        let _ = GetClientRect(hwnd, &mut client);
        ((client.right - client.left).max(1), (client.bottom - client.top).max(1))
    }
}

unsafe fn ensure_back_buffer(state: &mut PhoneGuiState, hdc: HDC, w: i32, h: i32) {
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

/// SDF 抗锯齿圆角卡片/胶囊
unsafe fn aa_round_rect(
    state: &PhoneGuiState,
    rect: RECT,
    radius: f32,
    fill: u32,
    border: Option<u32>,
    opacity: f32,
    shadow: bool,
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

    let pad = if shadow { 6 } else { 1 };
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
            let qx_pos = qx.max(0.0);
            let dist = (qx_pos * qx_pos + qy_pos * qy_pos).sqrt() + qx.max(qy).min(0.0) - rad;
            let cov = (0.5 - dist).clamp(0.0, 1.0);

            if shadow && cov < 0.999 {
                let qx_s = (pxf - cx).abs() - (hx - rad);
                let qx_s_pos = qx_s.max(0.0);
                let ds = (qx_s_pos * qx_s_pos + qy_s_pos * qy_s_pos).sqrt()
                    + qx_s.max(qy_s).min(0.0)
                    - rad;
                if ds > 0.0 && ds < 6.5 {
                    let t = 1.0 - ds / 6.5;
                    blend_px(&mut buf[row_off + px as usize], 24.0, 56.0, 110.0, t * t * 0.14);
                }
            }
            if cov > 0.001 {
                if has_border && dist > -1.2 {
                    let bt = (dist + 1.2).clamp(0.0, 1.0);
                    let r = fr * (1.0 - bt) + br * bt;
                    let g = fg * (1.0 - bt) + bg * bt;
                    let b = fb * (1.0 - bt) + bb * bt;
                    blend_px(&mut buf[row_off + px as usize], r, g, b, cov * opacity);
                } else {
                    blend_px(&mut buf[row_off + px as usize], fr, fg, fb, cov * opacity);
                }
            }
        }
    }
}

unsafe fn aa_dot(state: &PhoneGuiState, cx: f32, cy: f32, rad: f32, fill: u32) {
    if state.mem_bits.is_null() || state.mem_w <= 0 || state.mem_h <= 0 {
        return;
    }
    let _ = GdiFlush();
    let w = state.mem_w;
    let h = state.mem_h;
    let buf = std::slice::from_raw_parts_mut(state.mem_bits, (w * h) as usize);
    let (fr, fg, fb) = colorref_to_rgb(fill);
    let x0 = ((cx - rad - 1.5).floor() as i32).max(0);
    let x1 = ((cx + rad + 1.5).ceil() as i32).min(w);
    let y0 = ((cy - rad - 1.5).floor() as i32).max(0);
    let y1 = ((cy + rad + 1.5).ceil() as i32).min(h);
    for py in y0..y1 {
        let dy = (py as f32 + 0.5) - cy;
        let row_off = (py * w) as usize;
        for px in x0..x1 {
            let dx = (px as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt() - rad;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.001 {
                blend_px(&mut buf[row_off + px as usize], fr, fg, fb, cov);
            }
        }
    }
}

unsafe fn fill_solid(hdc: HDC, rect: RECT, color: u32) {
    let br = CreateSolidBrush(COLORREF(color));
    FillRect(hdc, &rect, br);
    let _ = DeleteObject(br);
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    rect: RECT,
    color: u32,
    flags: DRAW_TEXT_FORMAT,
) {
    let old = SelectObject(hdc, font);
    SetBkMode(hdc, TRANSPARENT);
    SetTextColor(hdc, COLORREF(color));
    let mut r = rect;
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut wide, &mut r, flags);
    SelectObject(hdc, old);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let (cw, ch) = client_size(hwnd);

    if let Some(state) = state_from(hwnd) {
        let frame = state.store.latest();
        state.last_seq = frame.seq;

        ensure_back_buffer(state, hdc, cw, ch);
        let target = if !state.mem_dc.is_invalid() && !state.mem_bitmap.is_invalid() {
            state.mem_dc
        } else {
            hdc
        };

        fill_solid(target, RECT { left: 0, top: 0, right: cw, bottom: ch }, COL_BG);

        let content_top = if state.fullscreen { 0 } else { TOP_H };
        let content_right = if state.fullscreen { cw } else { (cw - RAIL_W).max(1) };
        let content_bottom = if state.fullscreen { ch } else { (ch - BOTTOM_H).max(content_top + 1) };
        let avail_w = (content_right).max(1);
        let avail_h = (content_bottom - content_top).max(1);

        // 1. 手机屏幕视频直贴区（严格按手机实际比例缩放，通常 100% 铺满零留边）
        if frame.width > 0 && frame.height > 0 && !frame.bgra.is_empty() {
            let (src_w, src_h) = content_size(&state.shared, &frame);
            let scale = (avail_w as f32 / src_w as f32).min(avail_h as f32 / src_h as f32);
            let dw = ((src_w as f32 * scale).round() as i32).max(2);
            let dh = ((src_h as f32 * scale).round() as i32).max(2);
            let dx = (avail_w - dw) / 2;
            let dy = content_top + (avail_h - dh) / 2;

            state.store.set_target_size(dw as u32, dh as u32);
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
            state.video_rect = RECT {
                left: 0,
                top: content_top,
                right: content_right,
                bottom: content_bottom,
            };
            let status = state.shared.status.lock().unwrap().clone();
            let card_w = (avail_w - 40).clamp(200, 310);
            let card_h = 84;
            let cx = (avail_w - card_w) / 2;
            let cy = content_top + (avail_h - card_h) / 2;
            let card = RECT { left: cx, top: cy, right: cx + card_w, bottom: cy + card_h };
            aa_round_rect(state, card, 14.0, COL_CHROME, Some(COL_BORDER_STRONG), 0.96, true);
            draw_text(
                target,
                state.font_ui_bold,
                "正在连接手机屏幕…",
                RECT { left: card.left + 12, top: card.top + 16, right: card.right - 12, bottom: card.top + 42 },
                COL_TEXT,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
            draw_text(
                target,
                state.font_small,
                if status.is_empty() { "等待画面首帧到达" } else { &status },
                RECT { left: card.left + 12, top: card.top + 44, right: card.right - 12, bottom: card.bottom - 12 },
                COL_DIM,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        if !state.fullscreen {
            // 2. 顶部极简手机标题栏（34px 纯白，可拖动）
            fill_solid(target, RECT { left: 0, top: 0, right: cw, bottom: TOP_H }, COL_CHROME);
            fill_solid(target, RECT { left: 0, top: TOP_H - 1, right: cw, bottom: TOP_H }, COL_BORDER);

            // 左侧小手机图标徽章 + 设备名 + 实时 FPS 胶囊
            let badge = RECT { left: 10, top: 7, right: 26, bottom: TOP_H - 7 };
            aa_round_rect(state, badge, 5.0, COL_ACCENT_SOFT, Some(COL_ACCENT_BORDER), 1.0, false);
            draw_text(target, state.font_micro, "机", badge, COL_ACCENT, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            let device = state.shared.device_name.lock().unwrap().clone();
            let fps_val = state.stats_fps.round() as u32;
            let fps_w = 54;
            let audio_r = top_audio_rect(cw);
            let name_right = (audio_r.left - fps_w - 10).max(96);
            draw_text(
                target,
                state.font_ui_bold,
                &device,
                RECT { left: 32, top: 0, right: name_right, bottom: TOP_H },
                COL_TEXT,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );

            // 紧凑实时 FPS 胶囊
            let fps_rect = RECT {
                left: name_right + 4,
                top: 7,
                right: audio_r.left - 6,
                bottom: TOP_H - 7,
            };
            if fps_rect.right - fps_rect.left >= 42 {
                let active = fps_val > 0;
                aa_round_rect(
                    state,
                    fps_rect,
                    9.0,
                    if active { COL_GREEN_SOFT } else { COL_SURFACE_2 },
                    Some(if active { COL_GREEN_BORDER } else { COL_BORDER }),
                    1.0,
                    false,
                );
                aa_dot(
                    state,
                    (fps_rect.left + 9) as f32,
                    ((fps_rect.top + fps_rect.bottom) as f32) * 0.5,
                    2.6,
                    if active { COL_GREEN } else { COL_MUTED },
                );
                let fps_txt = format!("{fps_val}fps");
                draw_text(
                    target,
                    state.font_micro,
                    &fps_txt,
                    RECT { left: fps_rect.left + 13, top: fps_rect.top, right: fps_rect.right - 3, bottom: fps_rect.bottom },
                    if active { COL_GREEN } else { COL_DIM },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }

            // 顶部声音快捷开关胶囊
            let muted = state.is_muted();
            let audio_hover = state.hover == Some(HIT_TOP_AUDIO);
            let (a_bg, a_bd, a_fg, a_lbl) = if !muted {
                (
                    if audio_hover { COL_GREEN_BORDER } else { COL_GREEN_SOFT },
                    COL_GREEN_BORDER,
                    COL_GREEN,
                    "声音开",
                )
            } else {
                (
                    if audio_hover { COL_HOVER } else { COL_SURFACE_2 },
                    COL_BORDER,
                    COL_DIM,
                    "已静音",
                )
            };
            aa_round_rect(state, audio_r, 11.0, a_bg, Some(a_bd), 1.0, false);
            draw_text(target, state.font_micro, a_lbl, audio_r, a_fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            // 最小化 / 关闭按钮
            let min_r = win_min_rect(cw);
            if state.hover == Some(HIT_WIN_MIN) {
                fill_solid(target, min_r, COL_HOVER);
            }
            draw_text(target, state.font_ui, "−", min_r, COL_TEXT, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

            let close_r = win_close_rect(cw);
            let close_hot = state.hover == Some(HIT_WIN_CLOSE);
            if close_hot {
                fill_solid(target, close_r, COL_CLOSE_HOVER);
            }
            draw_text(
                target,
                state.font_ui,
                "×",
                close_r,
                if close_hot { 0x00FFFFFF } else { COL_TEXT },
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );

            // 3. 右侧 46px 手机侧键条（音量/声音/旋转/粘贴/截图/息屏或锁屏/更多）
            fill_solid(
                target,
                RECT { left: content_right, top: TOP_H, right: cw, bottom: ch },
                COL_CHROME,
            );
            fill_solid(
                target,
                RECT { left: content_right, top: TOP_H, right: content_right + 1, bottom: ch },
                COL_BORDER,
            );

            let screen_off = state.shared.screen_off.load(Ordering::Relaxed);
            let phone_muted = state.shared.phone_muted.load(Ordering::Relaxed);
            for (i, (act, default_lbl)) in RAIL_ITEMS.iter().enumerate() {
                let r = rail_btn_rect(cw, ch, i);
                if r.bottom > ch - 2 {
                    break;
                }
                let hot = state.hover == Some(HIT_RAIL_BASE + i);
                let (lbl, active_green, active_blue) = match act {
                    RailAct::PhoneMuteOnly => (
                        if phone_muted { "仅电脑" } else { "机静音" },
                        false,
                        phone_muted,
                    ),
                    RailAct::ScreenOrLock => {
                        if state.shared.is_webrtc {
                            ("锁屏", false, false)
                        } else if screen_off {
                            ("亮屏", false, true)
                        } else {
                            ("息屏", false, false)
                        }
                    }
                    RailAct::MoreMenu => (*default_lbl, false, state.show_more),
                    _ => (*default_lbl, false, false),
                };
                let (bg, bd, fg) = if active_green {
                    (COL_GREEN_SOFT, Some(COL_GREEN_BORDER), COL_GREEN)
                } else if active_blue {
                    (COL_ACCENT_SOFT, Some(COL_ACCENT_BORDER), COL_ACCENT)
                } else if hot {
                    (COL_HOVER, Some(COL_ACCENT_BORDER), COL_ACCENT)
                } else {
                    (COL_SURFACE_2, None, COL_TEXT)
                };
                aa_round_rect(state, r, 9.0, bg, bd, 1.0, false);
                let btn_font = if lbl.chars().count() >= 3 { state.font_micro } else { state.font_small };
                draw_text(target, btn_font, lbl, r, fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            }

            // 4. 底部 40px 安卓三大金刚导航栏（返回 / 主页 / 最近）
            fill_solid(
                target,
                RECT { left: 0, top: content_bottom, right: content_right, bottom: ch },
                COL_CHROME,
            );
            fill_solid(
                target,
                RECT { left: 0, top: content_bottom, right: content_right, bottom: content_bottom + 1 },
                COL_BORDER,
            );

            let navs = [
                (HIT_NAV_BACK, "◁ 返回"),
                (HIT_NAV_HOME, "○ 主页"),
                (HIT_NAV_RECENTS, "▢ 最近"),
            ];
            for (idx, (hit_id, lbl)) in navs.iter().enumerate() {
                let nr = nav_btn_rect(cw, ch, idx);
                let hot = state.hover == Some(*hit_id);
                if hot {
                    aa_round_rect(state, nr, 10.0, COL_HOVER, Some(COL_ACCENT_BORDER), 1.0, false);
                } else {
                    aa_round_rect(state, nr, 10.0, COL_SURFACE_2, None, 1.0, false);
                }
                draw_text(
                    target,
                    state.font_small,
                    lbl,
                    nr,
                    if hot { COL_ACCENT } else { COL_TEXT },
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
            }

            // 5. 「更多」毛玻璃弹出浮层
            if state.show_more {
                let items = state.more_items();
                let panel = more_panel_rect(cw, ch, items.len());
                aa_round_rect(state, panel, 12.0, COL_CHROME, Some(COL_BORDER_STRONG), 0.97, true);
                let recording = state.shared.recording.load(Ordering::Relaxed);
                let phone_muted_more = state.shared.phone_muted.load(Ordering::Relaxed);
                let cfg = *state.shared.config.lock().unwrap();
                for (i, (act, base_lbl)) in items.iter().enumerate() {
                    let ir = more_item_rect(panel, i);
                    let hot = state.hover == Some(HIT_MORE_BASE + i);
                    let text_owned: String = match act {
                        MoreAct::PhoneMuteOnly => if phone_muted_more {
                            "手机静音·仅电脑播：开".to_string()
                        } else {
                            "手机静音·仅电脑播：关".to_string()
                        },
                        MoreAct::ToggleRecord if recording => "停止录制 ●".to_string(),
                        MoreAct::CycleQuality => format!("画质：{}", quality_label(cfg.max_size)),
                        MoreAct::CycleFps => format!("帧率：{} FPS", cfg.target_fps),
                        _ => (*base_lbl).to_string(),
                    };
                    let fg = if *act == MoreAct::ToggleRecord && recording {
                        COL_DANGER
                    } else if *act == MoreAct::PhoneMuteOnly && phone_muted_more {
                        COL_ACCENT
                    } else if hot {
                        COL_ACCENT
                    } else {
                        COL_TEXT
                    };
                    if hot {
                        aa_round_rect(state, ir, 8.0, COL_HOVER, None, 1.0, false);
                    } else if *act == MoreAct::ToggleRecord && recording {
                        aa_round_rect(state, ir, 8.0, COL_DANGER_SOFT, None, 1.0, false);
                    } else if *act == MoreAct::PhoneMuteOnly && phone_muted_more {
                        aa_round_rect(state, ir, 8.0, COL_ACCENT_SOFT, None, 1.0, false);
                    }
                    draw_text(
                        target,
                        state.font_small,
                        &text_owned,
                        RECT { left: ir.left + 10, top: ir.top, right: ir.right - 8, bottom: ir.bottom },
                        fg,
                        DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        }

        // 6. 底部短暂 Toast 提示胶囊（2.5 秒自动消失）
        let (notice_txt, notice_at) = state.shared.notice.lock().unwrap().clone();
        if !notice_txt.is_empty() && notice_at.elapsed() < Duration::from_millis(2500) {
            let tw = (avail_w - 28).clamp(160, 320);
            let tx = (avail_w - tw) / 2;
            let ty = content_bottom - 40;
            let nr = RECT { left: tx, top: ty, right: tx + tw, bottom: ty + 28 };
            aa_round_rect(state, nr, 14.0, COL_CHROME, Some(COL_ACCENT_BORDER), 0.95, true);
            draw_text(
                target,
                state.font_small,
                &notice_txt,
                RECT { left: nr.left + 10, top: nr.top, right: nr.right - 10, bottom: nr.bottom },
                COL_TEXT,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
        }

        if target != hdc {
            let _ = BitBlt(hdc, 0, 0, cw, ch, target, 0, 0, SRCCOPY);
        }
    }

    let _ = EndPaint(hwnd, &ps);
}

/// 把当前手机画面保存为 32bpp BMP 到 `图片\BlinkDesk`。
fn save_screenshot(frame: &Frame) -> Result<String, String> {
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
    let path = dir.join(format!("phone_{stamp}.bmp"));

    let width = frame.width as u32;
    let height = frame.height as u32;
    let row_bytes = width * 4;
    let image_size = row_bytes * height;
    let file_size = 14 + 40 + image_size;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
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

    for y in (0..height as usize).rev() {
        let start = y * width as usize * 4;
        out.extend_from_slice(&frame.bgra[start..start + row_bytes as usize]);
    }

    std::fs::write(&path, out).map_err(|e| e.to_string())?;
    Ok(path.display().to_string())
}
