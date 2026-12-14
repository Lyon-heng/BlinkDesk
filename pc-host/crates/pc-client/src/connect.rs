use anyhow::Result;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    SelectObject, SetBkColor, SetBkMode, SetTextColor, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, HDC, HFONT,
    OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW,
    LoadCursorW, LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, BS_PUSHBUTTON, CS_HREDRAW,
    CS_VREDRAW, ES_AUTOHSCROLL, ES_PASSWORD, GWLP_USERDATA, HICON, HMENU, IDC_ARROW, IMAGE_ICON,
    LR_DEFAULTCOLOR, MSG, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_HIDE, SW_SHOW,
    WINDOW_EX_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLOREDIT, WM_DESTROY, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WNDCLASSEXW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_SYSMENU, WS_TABSTOP,
    WS_VISIBLE,
};

pub type OnConnect = fn(String, String, String, HWND);

const ID_TARGET: usize = 101;
const ID_PASSWORD: usize = 102;
const ID_WS: usize = 103;
const ID_LINK: usize = 104;
const ID_CONNECT: usize = 201;
const ID_PHONE: usize = 202;
const ID_NECTAR: usize = 203;
const WM_CONNECT_FAILED: u32 = 0x8002;
const WM_CONNECT_STARTED: u32 = 0x8003;
const WM_SESSION_ENDED: u32 = 0x8004;

pub fn notify_started(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, WM_CONNECT_STARTED, WPARAM(0), LPARAM(0));
    }
}

pub fn notify_failed(hwnd: HWND, message: String) {
    unsafe {
        let boxed = Box::into_raw(Box::new(message));
        let _ = PostMessageW(hwnd, WM_CONNECT_FAILED, WPARAM(0), LPARAM(boxed as isize));
    }
}

pub fn notify_ended(hwnd: HWND) {
    unsafe {
        let _ = PostMessageW(hwnd, WM_SESSION_ENDED, WPARAM(0), LPARAM(0));
    }
}

const HEADER: u32 = 0x00FF8228; // #2882FF LiquidGlass-Vue 蓝宝石顶部
const CORAL: u32 = 0x00FF9132; // #3291FF 晶蓝主色
const TEXT: u32 = 0x001F1714; // #14171F 深曜石
const TEXT2: u32 = 0x0068554B; // #4B5568 次字

struct ConnectState {
    edit_target: HWND,
    edit_password: HWND,
    edit_ws: HWND,
    edit_link: HWND,
    button: HWND,
    font: HFONT,
    title_font: HFONT,
    status: String,
    connecting: bool,
    on_connect: OnConnect,
}

pub fn run(on_connect: OnConnect) -> Result<()> {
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
        let class_name = w!("PcClientConnectWindow");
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

        let state = Box::new(ConnectState {
            edit_target: HWND::default(),
            edit_password: HWND::default(),
            edit_ws: HWND::default(),
            edit_link: HWND::default(),
            button: HWND::default(),
            font: HFONT::default(),
            title_font: HFONT::default(),
            status: "输入短码或设备 ID，以及被控端显示的连接密码".to_string(),
            connecting: false,
            on_connect,
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("BlinkDesk · 电脑控制电脑 / 手机"),
            WS_CAPTION | WS_SYSMENU,
            420,
            160,
            540,
            660,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(state_ptr as *const _),
        )?;
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe fn state_from(hwnd: HWND) -> Option<&'static mut ConnectState> {
    let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
        as *mut ConnectState;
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
                state.font = CreateFontW(
                    -16,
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
                    5,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    w!("Microsoft YaHei UI"),
                );
                state.title_font = CreateFontW(
                    -24,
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
                    5,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    w!("Microsoft YaHei UI"),
                );
                state.edit_target = create_edit(hwnd, ID_TARGET, 32, 150, 456, 30, false, state.font);
                state.edit_password =
                    create_edit(hwnd, ID_PASSWORD, 32, 214, 456, 30, true, state.font);
                state.edit_ws = create_edit(hwnd, ID_WS, 32, 278, 456, 30, false, state.font);
                let default_ws: Vec<u16> = "ws://127.0.0.1:8443/ws\0".encode_utf16().collect();
                let _ = SetWindowTextW(state.edit_ws, PCWSTR(default_ws.as_ptr()));
                state.button = create_button(hwnd, ID_CONNECT, 32, 338, 456, 44, state.font);
                let _ = create_button_text(
                    hwnd,
                    ID_PHONE,
                    32,
                    390,
                    456,
                    40,
                    "控制我的手机（USB / 无线调试投屏）",
                    state.font,
                );
                // NectarLink：同一 core + 新协议的手机被控会话。
                state.edit_link = create_edit(hwnd, ID_LINK, 32, 468, 456, 30, false, state.font);
                let _ = create_button_text(
                    hwnd,
                    ID_NECTAR,
                    32,
                    506,
                    456,
                    40,
                    "NectarLink 投屏（手机被控 · 新内核）",
                    state.font,
                );
            }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut _);
            SetTextColor(hdc, COLORREF(TEXT));
            SetBkColor(hdc, COLORREF(0x00FFFFFF));
            LRESULT(
                windows::Win32::Graphics::Gdi::GetStockObject(
                    windows::Win32::Graphics::Gdi::WHITE_BRUSH,
                )
                .0 as isize,
            )
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            if id == ID_PHONE {
                crate::phone::open();
                return LRESULT(0);
            }
            if id == ID_NECTAR {
                if let Some(state) = state_from(hwnd) {
                    if state.connecting {
                        return LRESULT(0);
                    }
                    let link = get_text(state.edit_link).trim().to_string();
                    state.connecting = true;
                    state.status = if link.is_empty() {
                        "正在用已配对的手机启动 NectarLink…".to_string()
                    } else {
                        "正在配对并启动 NectarLink…".to_string()
                    };
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let hwnd_raw = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let link = if link.is_empty() { None } else { Some(link) };
                        let cfg = crate::scrcpy::PhoneConfig {
                            max_size: 1024,
                            target_fps: 60,
                            bitrate_bps: 0,
                        };
                        crate::nectar::run_nectar_window(link, cfg, "手机".to_string());
                        let _ = PostMessageW(
                            HWND(hwnd_raw as *mut _),
                            WM_SESSION_ENDED,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    });
                }
                return LRESULT(0);
            }
            if id == ID_CONNECT {
                if let Some(state) = state_from(hwnd) {
                    if state.connecting {
                        return LRESULT(0);
                    }
                    let target = get_text(state.edit_target);
                    let password = get_text(state.edit_password);
                    let ws = get_text(state.edit_ws);
                    if target.trim().is_empty() || password.is_empty() || ws.trim().is_empty() {
                        state.status = "请填写短码/设备 ID、密码和信令地址".to_string();
                        let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
                        return LRESULT(0);
                    }
                    state.connecting = true;
                    state.status = "正在连接被控端…".to_string();
                    let on_connect = state.on_connect;
                    let hwnd_raw = hwnd.0 as isize;
                    std::thread::spawn(move || {
                        let hwnd_send = HWND(hwnd_raw as *mut _);
                        on_connect(ws.trim().to_string(), target.trim().to_string(), password, hwnd_send);
                    });
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_CONNECT_FAILED => {
            if let Some(state) = state_from(hwnd) {
                let text = Box::from_raw(lparam.0 as *mut String);
                state.status = format!("连接失败：{text}");
                state.connecting = false;
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
            }
            LRESULT(0)
        }
        WM_CONNECT_STARTED => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        WM_SESSION_ENDED => {
            if let Some(state) = state_from(hwnd) {
                state.connecting = false;
                state.status = "会话已结束，可重新连接".to_string();
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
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
        WM_NCDESTROY => {
            let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
            ) as *mut ConnectState;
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
        WINDOW_EX_STYLE::default(),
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
    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
        hwnd,
        windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
        WPARAM(font.0 as usize),
        LPARAM(1),
    );
    hwnd
}

unsafe fn create_button(
    parent: HWND,
    id: usize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    font: HFONT,
) -> HWND {
    create_button_text(parent, id, x, y, w, h, "连接这台电脑", font)
}

unsafe fn create_button_text(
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
        WINDOW_EX_STYLE::default(),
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
    let _ = windows::Win32::UI::WindowsAndMessaging::SendMessageW(
        hwnd,
        windows::Win32::UI::WindowsAndMessaging::WM_SETFONT,
        WPARAM(font.0 as usize),
        LPARAM(1),
    );
    hwnd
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

    let header = RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: 104,
    };
    let brush = CreateSolidBrush(COLORREF(HEADER));
    FillRect(hdc, &header, brush);
    let _ = DeleteObject(brush);

    SetBkMode(hdc, TRANSPARENT);
    if let Some(state) = state_from(hwnd) {
        draw_text(hdc, state.title_font, "BlinkDesk", 28, 24, 400, 34, 0x00FFFFFF);
        draw_text(
            hdc,
            state.font,
            "电脑控制电脑 · 低延迟串流｜手机投屏：调试投屏 或 NectarLink 新内核",
            30,
            62,
            400,
            22,
            0x00FFF2EB,
        );
        draw_text(hdc, state.font, "短码 / 设备 ID", 32, 122, 300, 20, TEXT2);
        draw_text(hdc, state.font, "连接密码", 32, 186, 300, 20, TEXT2);
        draw_text(hdc, state.font, "信令地址", 32, 250, 300, 20, TEXT2);
        draw_text(
            hdc,
            state.font,
            "NectarLink 配对链接（留空则使用已配对的手机）",
            32,
            444,
            456,
            20,
            TEXT2,
        );
        draw_text(hdc, state.font, &state.status, 32, 556, 456, 48, TEXT2);
        if state.connecting {
            draw_text(hdc, state.font, "连接中…", 32, 338, 456, 44, CORAL);
        }
    }

    let _ = EndPaint(hwnd, &ps);
}

unsafe fn draw_text(hdc: HDC, font: HFONT, text: &str, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let old = SelectObject(hdc, font);
    SetTextColor(hdc, COLORREF(color));
    let mut rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    let _ = DrawTextW(hdc, &mut wide, &mut rect, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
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
