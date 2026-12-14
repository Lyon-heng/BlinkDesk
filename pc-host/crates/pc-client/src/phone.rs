//! 「我的手机」连接窗口：ADB 设备列表、无线调试配对、无线连接与画质/帧率选择。
//!
//! 连接成功后为每台手机单独拉起一个 `gui_phone` 控制窗口，支持多台并行。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    GetStockObject, InvalidateRect, SelectObject, SetBkColor, SetBkMode, SetTextColor,
    CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DRAW_TEXT_FORMAT, DT_LEFT, DT_SINGLELINE,
    DT_VCENTER, DT_WORDBREAK, FF_SWISS, HDC, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
    WHITE_BRUSH,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    LoadCursorW, LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SendMessageW, SetWindowLongPtrW, SetWindowTextW, SetWindowPos, ShowWindow, TranslateMessage,
    BS_PUSHBUTTON, CBS_DROPDOWNLIST, CS_HREDRAW, CS_VREDRAW, ES_AUTOHSCROLL, ES_PASSWORD,
    GWLP_USERDATA, HICON, HMENU, IDC_ARROW, IMAGE_ICON, LB_ADDSTRING, LB_GETCURSEL,
    LB_RESETCONTENT, LBS_NOTIFY, LR_DEFAULTCOLOR, MSG, SM_CXICON, SM_CXSCREEN, SM_CXSMICON,
    SM_CYICON, SM_CYSCREEN, SM_CYSMICON, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW, WM_CLOSE,
    WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_NCCREATE, WM_NCDESTROY, WM_PAINT,
    WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE,
    WS_VSCROLL, CB_ADDSTRING, CB_GETCURSEL, CB_SETCURSEL,
};

use crate::scrcpy::{self, AdbDevice, PhoneConfig};

const ID_LIST: usize = 1001;
const ID_REFRESH: usize = 1002;
const ID_PAIR_ADDR: usize = 1003;
const ID_PAIR_CODE: usize = 1004;
const ID_PAIR: usize = 1005;
const ID_CONN_ADDR: usize = 1006;
const ID_CONN: usize = 1007;
const ID_QUALITY: usize = 1008;
const ID_FPS: usize = 1009;
const ID_START: usize = 1010;

const WM_PHONE_INFO: u32 = 0x8011;
const LBN_DBLCLK_CODE: u32 = 2;

const HEADER: u32 = 0x00FF6B2F;
const TEXT: u32 = 0x00101010;
const TEXT2: u32 = 0x00665F5C;

const QUALITY_OPTIONS: [(&str, u32); 4] = [
    ("原画（不缩放）", 0),
    ("1080p", 1080),
    ("900p", 900),
    ("720p", 720),
];
const FPS_OPTIONS: [u32; 5] = [30, 60, 90, 120, 144];

struct PhoneConnectState {
    list: HWND,
    pair_addr: HWND,
    pair_code: HWND,
    conn_addr: HWND,
    quality: HWND,
    fps: HWND,
    font: HFONT,
    title_font: HFONT,
    devices: Vec<AdbDevice>,
    status: String,
    busy_flag: Arc<AtomicBool>,
    auto_scan: Arc<AtomicBool>,
}

/// 在独立线程打开「我的手机」窗口，避免阻塞主连接窗口的消息循环。
pub fn open() {
    std::thread::spawn(|| {
        if let Err(err) = run() {
            tracing::error!("手机连接窗口启动失败: {err:#}");
        }
    });
}

fn run() -> Result<()> {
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
        let class_name = w!("PcPhoneConnectWindow");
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

        let state = Box::new(PhoneConnectState {
            list: HWND::default(),
            pair_addr: HWND::default(),
            pair_code: HWND::default(),
            conn_addr: HWND::default(),
            quality: HWND::default(),
            fps: HWND::default(),
            font: HFONT::default(),
            title_font: HFONT::default(),
            devices: Vec::new(),
            status: "正在扫描 adb 设备…".to_string(),
            busy_flag: Arc::new(AtomicBool::new(false)),
            auto_scan: Arc::new(AtomicBool::new(false)),
        });
        let state_ptr = Box::into_raw(state);

        let mut adj = RECT { left: 0, top: 0, right: 660, bottom: 700 };
        let win_style = WS_CAPTION | WS_SYSMENU;
        let _ = windows::Win32::UI::WindowsAndMessaging::AdjustWindowRectEx(
            &mut adj,
            win_style,
            false,
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
        );

        let hwnd = CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
            class_name,
            w!("BlinkDesk · 电脑控制手机"),
            win_style,
            0,
            0,
            adj.right - adj.left,
            adj.bottom - adj.top,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(state_ptr as *const _),
        )?;
        center_window(hwnd, adj.right - adj.left, adj.bottom - adj.top);
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe fn center_window(hwnd: HWND, w: i32, h: i32) {
    let sw = GetSystemMetrics(SM_CXSCREEN);
    let sh = GetSystemMetrics(SM_CYSCREEN);
    let _ = SetWindowPos(
        hwnd,
        HWND::default(),
        ((sw - w) / 2).max(0),
        ((sh - h) / 2).max(0),
        0,
        0,
        SWP_NOSIZE | SWP_NOZORDER,
    );
}

unsafe fn state_from(hwnd: HWND) -> Option<&'static mut PhoneConnectState> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PhoneConnectState;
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
        WM_CREATE => {
            if let Some(state) = state_from(hwnd) {
                state.font = create_font(-16, 400);
                state.title_font = create_font(-24, 600);

                state.list = CreateWindowExW(
                    windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
                    w!("LISTBOX"),
                    w!(""),
                    windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                        WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0 | WS_VSCROLL.0
                            | LBS_NOTIFY as u32,
                    ),
                    24,
                    120,
                    596,
                    150,
                    hwnd,
                    HMENU(ID_LIST as *mut _),
                    GetModuleHandleW(PCWSTR::null()).unwrap_or_default(),
                    None,
                )
                .unwrap_or_default();
                apply_font(state.list, state.font);

                let _refresh = create_button(hwnd, ID_REFRESH, 518, 276, 102, 28, "刷新设备", state.font);

                state.pair_addr = create_edit(hwnd, ID_PAIR_ADDR, 24, 326, 300, 30, false, state.font);
                state.pair_code = create_edit(hwnd, ID_PAIR_CODE, 336, 326, 120, 30, true, state.font);
                let _pair = create_button(hwnd, ID_PAIR, 468, 326, 152, 30, "配对无线调试", state.font);

                state.conn_addr = create_edit(hwnd, ID_CONN_ADDR, 24, 386, 400, 30, false, state.font);
                let _conn = create_button(hwnd, ID_CONN, 436, 386, 184, 30, "无线连接", state.font);

                state.quality = create_combo(hwnd, ID_QUALITY, 24, 446, 180);
                for (label, _) in QUALITY_OPTIONS {
                    combo_add(state.quality, label);
                }
                let _ = SendMessageW(state.quality, CB_SETCURSEL, WPARAM(1), LPARAM(0));

                state.fps = create_combo(hwnd, ID_FPS, 220, 446, 140);
                for fps in FPS_OPTIONS {
                    combo_add(state.fps, &format!("{fps} fps"));
                }
                let _ = SendMessageW(state.fps, CB_SETCURSEL, WPARAM(1), LPARAM(0));

                let _start = create_button(hwnd, ID_START, 24, 486, 596, 46, "开始投屏控制", state.font);

                let _ = SetWindowTextW(
                    state.pair_addr,
                    PCWSTR(hint_wide("192.168.1.5:37231").as_ptr()),
                );
                let _ = SetWindowTextW(
                    state.conn_addr,
                    PCWSTR(hint_wide("192.168.1.5:37233").as_ptr()),
                );

                refresh_devices(hwnd, true);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if let Some(state) = state_from(hwnd) {
                match id {
                    ID_REFRESH => refresh_devices(hwnd, true),
                    ID_PAIR => {
                        let addr = get_text(state.pair_addr);
                        let code_txt = get_text(state.pair_code);
                        if addr.trim().is_empty() || code_txt.trim().is_empty() {
                            state.status = "请填写配对地址和 6 位配对码".to_string();
                            let _ = InvalidateRect(hwnd, None, false);
                        } else {
                            state.status = format!("正在配对 {addr}…");
                            let hwnd_raw = hwnd.0 as isize;
                            std::thread::spawn(move || {
                                let text = match scrcpy::adb_pair(addr.trim(), code_txt.trim()) {
                                    Ok(_) => "配对成功，可点「刷新设备」后连接（配对端口与连接端口不同）"
                                        .to_string(),
                                    Err(err) => format!("配对失败：{err}"),
                                };
                                post_info(hwnd_raw, text);
                            });
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    ID_CONN => {
                        let addr = get_text(state.conn_addr);
                        if addr.trim().is_empty() {
                            state.status = "请填写无线调试连接地址".to_string();
                            let _ = InvalidateRect(hwnd, None, false);
                        } else {
                            state.status = format!("正在无线连接 {addr}…");
                            let hwnd_raw = hwnd.0 as isize;
                            std::thread::spawn(move || {
                                let text = match scrcpy::adb_connect(addr.trim()) {
                                    Ok(_) => "无线连接成功，设备已加入列表".to_string(),
                                    Err(err) => format!("无线连接失败：{err}"),
                                };
                                post_info(hwnd_raw, text);
                            });
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    ID_START => start_selected(hwnd, state),
                    ID_LIST if code == LBN_DBLCLK_CODE => start_selected(hwnd, state),
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_PHONE_INFO => {
            if let Some(state) = state_from(hwnd) {
                let text = Box::from_raw(lparam.0 as *mut String);
                state.status = (*text).clone();
                let _ = InvalidateRect(hwnd, None, false);
                refresh_devices(hwnd, false);
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(hdc, COLORREF(TEXT));
            SetBkColor(hdc, COLORREF(0x00FFFFFF));
            LRESULT(GetStockObject(WHITE_BRUSH).0 as isize)
        }
        WM_PAINT => {
            paint(hwnd);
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
        WM_NCDESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut PhoneConnectState;
            if !ptr.is_null() {
                if let Some(state) = ptr.as_ref() {
                    if !state.font.0.is_null() {
                        let _ = DeleteObject(state.font);
                    }
                    if !state.title_font.0.is_null() {
                        let _ = DeleteObject(state.title_font);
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

fn post_info(hwnd_raw: isize, message: String) {
    unsafe {
        let boxed = Box::into_raw(Box::new(message));
        let hwnd = HWND(hwnd_raw as *mut _);
        let _ = PostMessageW(hwnd, WM_PHONE_INFO, WPARAM(0), LPARAM(boxed as isize));
    }
}

fn refresh_devices(hwnd: HWND, allow_scan: bool) {
    unsafe {
        let Some(state) = state_from(hwnd) else { return };
        let _ = SendMessageW(state.list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
        state.devices.clear();

        let mut has_wireless = false;
        let mut listed = 0usize;
        match scrcpy::list_devices() {
            Ok(mut devices) => {
                // 追加 mDNS 发现的可连接无线调试地址（尚未连接）
                for (addr, kind) in scrcpy::mdns_services() {
                    if kind != "connect" {
                        continue;
                    }
                    if !devices.iter().any(|d| d.serial == addr) {
                        devices.push(AdbDevice {
                            serial: addr,
                            state: "mdns".to_string(),
                            model: "无线调试".to_string(),
                        });
                    }
                }
                has_wireless = devices.iter().any(|d| d.serial.contains(':'));
                // 记住已连上的无线地址，下次刷新先直连它（避免手机休眠导致扫描抖动）
                for d in &devices {
                    if d.serial.contains(':') {
                        scrcpy::remember_wireless(&d.serial);
                    }
                }
                for d in &devices {
                    let label = if d.state == "mdns" {
                        format!("{} · {}（可无线连接）", d.model, d.serial)
                    } else {
                        d.label()
                    };
                    let wide: Vec<u16> = label.encode_utf16().chain(std::iter::once(0)).collect();
                    let _ = SendMessageW(
                        state.list,
                        LB_ADDSTRING,
                        WPARAM(0),
                        LPARAM(wide.as_ptr() as isize),
                    );
                }
                listed = devices.len();
                state.devices = devices;
                state.status = if state.devices.is_empty() {
                    "未发现手机：插线开启 USB 调试即可；拔线后想无线用，可点「刷新设备」扫描局域网"
                        .to_string()
                } else {
                    format!("发现 {} 台设备，选中后点击「开始投屏控制」", state.devices.len())
                };
            }
            Err(err) => {
                state.status = format!("adb 不可用：{err}（请确认安装目录下存在 android\\adb.exe）");
            }
        }

        // 列表里没有无线设备时，后台扫描局域网开放 5555 的手机（需手机之前执行过 adb tcpip）。
        if allow_scan && !has_wireless && !state.auto_scan.swap(true, Ordering::SeqCst) {
            if listed == 0 {
                state.status = "正在扫描局域网中的手机（ADB 5555）…".to_string();
            }
            let hwnd_raw = hwnd.0 as isize;
            let scanning = state.auto_scan.clone();
            std::thread::spawn(move || {
                // 手机息屏省电时端口可能短暂不可达：扫不到就稍等再扫一次。
                let mut found = scrcpy::scan_lan_adb(5555);
                if found.is_empty() {
                    std::thread::sleep(std::time::Duration::from_millis(900));
                    found = scrcpy::scan_lan_adb(5555);
                }
                let mut candidates = scrcpy::load_saved_wireless();
                for addr in &found {
                    if !candidates.contains(addr) {
                        candidates.push(addr.clone());
                    }
                }
                let mut connected = 0usize;
                for addr in &candidates {
                    if scrcpy::adb_connect(addr).is_ok() {
                        scrcpy::remember_wireless(addr);
                        connected += 1;
                    }
                }
                let message = if connected > 0 {
                    format!("局域网扫描完成：已自动连接 {connected} 台无线设备")
                } else if !found.is_empty() {
                    format!(
                        "扫描到 {} 个 ADB 端口但连接失败（可能未授权本机），请在手机上点「允许调试」后重试",
                        found.len()
                    )
                } else {
                    "局域网里没有可直连的手机：请插一次数据线并确认已执行过 adb tcpip，或用「配对无线调试」"
                        .to_string()
                };
                post_info(hwnd_raw, message);
                scanning.store(false, Ordering::SeqCst);
            });
        }
        let _ = InvalidateRect(hwnd, None, false);
    }
}

fn start_selected(hwnd: HWND, state: &mut PhoneConnectState) {
    unsafe {
        let sel = SendMessageW(state.list, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0;
        let Some(device) = usize::try_from(sel)
            .ok()
            .and_then(|i| state.devices.get(i))
            .cloned()
        else {
            state.status = "请先在列表中选择一台手机（可点「刷新设备」）".to_string();
            let _ = InvalidateRect(hwnd, None, false);
            return;
        };

        let quality_idx = SendMessageW(state.quality, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0.max(0)
            as usize;
        let fps_idx = SendMessageW(state.fps, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0.max(0) as usize;
        let max_size = QUALITY_OPTIONS
            .get(quality_idx)
            .map(|(_, v)| *v)
            .unwrap_or(1080);
        let fps = FPS_OPTIONS.get(fps_idx).copied().unwrap_or(60);
        let cfg = PhoneConfig {
            max_size,
            target_fps: fps,
            bitrate_bps: 0,
        };

        if state.busy_flag.swap(true, Ordering::SeqCst) {
            return;
        }
        let name = if device.model.is_empty() {
            device.serial.clone()
        } else {
            device.model.clone()
        };
        state.status = format!(
            "正在启动「{name}」投屏：{} / {fps}fps（可再次选择其他手机并行控制）",
            QUALITY_OPTIONS[quality_idx].0
        );
        let _ = InvalidateRect(hwnd, None, false);

        let busy = state.busy_flag.clone();
        crate::start_phone_session(device.serial, cfg, name, Some(busy));
    }
}

unsafe fn create_font(height: i32, weight: i32) -> HFONT {
    CreateFontW(
        height,
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        5,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        w!("Microsoft YaHei UI"),
    )
}

unsafe fn apply_font(hwnd: HWND, font: HFONT) {
    let _ = SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
}

unsafe fn create_edit(
    parent: HWND,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    password: bool,
    font: HFONT,
) -> HWND {
    let mut style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_BORDER.0 | ES_AUTOHSCROLL as u32;
    if password {
        style |= ES_PASSWORD as u32;
    }
    let hwnd = CreateWindowExW(
        windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
        w!("EDIT"),
        w!(""),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut _),
        GetModuleHandleW(PCWSTR::null()).unwrap_or_default(),
        None,
    )
    .unwrap_or_default();
    apply_font(hwnd, font);
    hwnd
}

unsafe fn create_button(
    parent: HWND,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &str,
    font: HFONT,
) -> HWND {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let hwnd = CreateWindowExW(
        windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
        w!("BUTTON"),
        PCWSTR(wide.as_ptr()),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | BS_PUSHBUTTON as u32,
        ),
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut _),
        GetModuleHandleW(PCWSTR::null()).unwrap_or_default(),
        None,
    )
    .unwrap_or_default();
    apply_font(hwnd, font);
    hwnd
}

unsafe fn create_combo(parent: HWND, id: usize, x: i32, y: i32, w: i32) -> HWND {
    CreateWindowExW(
        windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE::default(),
        w!("COMBOBOX"),
        w!(""),
        windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32,
        ),
        x,
        y,
        w,
        220,
        parent,
        HMENU(id as *mut _),
        GetModuleHandleW(PCWSTR::null()).unwrap_or_default(),
        None,
    )
    .unwrap_or_default()
}

unsafe fn combo_add(combo: HWND, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(wide.as_ptr() as isize));
}

fn hint_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let hdc = BeginPaint(hwnd, &mut ps);
    let mut client = RECT::default();
    let _ = GetClientRect(hwnd, &mut client);
    let width = client.right - client.left;

    let white = CreateSolidBrush(COLORREF(0x00FFFFFF));
    FillRect(hdc, &client, white);
    let _ = DeleteObject(white);

    let header = RECT { left: 0, top: 0, right: width, bottom: 88 };
    let brush = CreateSolidBrush(COLORREF(HEADER));
    FillRect(hdc, &header, brush);
    let _ = DeleteObject(brush);

    SetBkMode(hdc, TRANSPARENT);
    if let Some(state) = state_from(hwnd) {
        draw_text(hdc, state.title_font, "控制我的手机", 24, 18, 400, 32, 0x00FFFFFF, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(
            hdc,
            state.font,
            "scrcpy 原生投屏 · USB / 无线调试 · 支持多台手机并行",
            26,
            52,
            560,
            22,
            0x00D9E2FF,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        draw_text(hdc, state.font, "我的手机（ADB 设备）", 24, 94, 400, 22, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(
            hdc,
            state.font,
            "USB：插线并允许 USB 调试即可。无线：先配对（配对端口），再连接（连接端口）。",
            24,
            278,
            486,
            26,
            TEXT2,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );

        draw_text(hdc, state.font, "配对地址", 24, 302, 300, 20, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(hdc, state.font, "6 位配对码", 336, 302, 120, 20, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(hdc, state.font, "无线调试连接地址", 24, 364, 400, 20, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(hdc, state.font, "画质（长边）", 24, 422, 180, 20, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        draw_text(hdc, state.font, "帧率", 220, 422, 140, 20, TEXT2, DT_LEFT | DT_VCENTER | DT_SINGLELINE);

        draw_text(hdc, state.font, &state.status, 24, 544, 596, 96, TEXT2, DT_LEFT | DT_WORDBREAK);
    }

    let _ = EndPaint(hwnd, &ps);
}

unsafe fn draw_text(
    hdc: HDC,
    font: HFONT,
    text: &str,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    color: u32,
    flags: DRAW_TEXT_FORMAT,
) {
    let old = SelectObject(hdc, font);
    SetTextColor(hdc, COLORREF(color));
    let mut rect = RECT { left: x, top: y, right: x + w, bottom: y + h };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut wide, &mut rect, flags);
    SelectObject(hdc, old);
}

fn get_text(hwnd: HWND) -> String {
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
