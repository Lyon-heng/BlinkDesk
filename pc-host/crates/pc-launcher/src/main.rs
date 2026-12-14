#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::process::Command;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
    RoundRect, SelectObject, SetBkMode, SetTextColor, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET,
    DEFAULT_PITCH, DT_LEFT, DT_SINGLELINE, DT_VCENTER, FF_SWISS, HDC, HFONT, OUT_DEFAULT_PRECIS,
    PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW,
    LoadCursorW, MessageBoxW, PostQuitMessage, RegisterClassExW, SetWindowLongPtrW, ShowWindow,
    TranslateMessage, CS_HREDRAW, CS_VREDRAW, GWLP_USERDATA, HICON, HMENU, IDC_ARROW, MB_ICONINFORMATION,
    MB_OK, MSG, SW_SHOW, WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_NCCREATE, WM_NCDESTROY, WM_PAINT, WNDCLASSEXW, WS_CAPTION, WS_SYSMENU,
};

const HEADER: u32 = 0x00FF6B2F; // #2F6BFF
const HEADER_DIM: u32 = 0x00FFD6C9; // #C9D6FF
const YELLOW: u32 = 0x0066D1FF; // #FFD166
const GREEN: u32 = 0x00C7E4B7; // #B7E4C7
const TEXT: u32 = 0x00101010;
const TEXT2: u32 = 0x005C5F66;

struct LauncherState {
    hovered: Option<usize>,
    title_font: HFONT,
    body_font: HFONT,
    small_font: HFONT,
}

fn main() {
    unsafe {
        let hinstance: HINSTANCE = GetModuleHandleW(PCWSTR::null()).unwrap_or_default().into();
        let class_name = w!("P2PRemotePcLauncher");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
            lpszClassName: class_name,
            hIcon: HICON::default(),
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let state = Box::new(LauncherState {
            hovered: None,
            title_font: create_font(26, 600),
            body_font: create_font(18, 600),
            small_font: create_font(13, 400),
        });
        let state_ptr = Box::into_raw(state);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class_name,
            w!("P2P Remote PC"),
            WS_CAPTION | WS_SYSMENU,
            460,
            220,
            600,
            480,
            HWND::default(),
            HMENU::default(),
            hinstance,
            Some(state_ptr as *const _),
        )
        .unwrap_or_default();
        let _ = ShowWindow(hwnd, SW_SHOW);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn state_from(hwnd: HWND) -> Option<&'static mut LauncherState> {
    let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
        as *mut LauncherState;
    ptr.as_mut()
}

fn card_rect(index: usize) -> RECT {
    let top = if index == 0 { 150 } else { 266 };
    RECT {
        left: 28,
        top,
        right: 556,
        bottom: top + 96,
    }
}

fn hit_test(x: i32, y: i32) -> Option<usize> {
    (0..2).find(|i| {
        let r = card_rect(*i);
        x >= r.left && x <= r.right && y >= r.top && y <= r.bottom
    })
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
        WM_NCDESTROY => {
            let ptr = windows::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
            ) as *mut LauncherState;
            if !ptr.is_null() {
                if let Some(state) = ptr.as_ref() {
                    for font in [state.title_font, state.body_font, state.small_font] {
                        if !font.0.is_null() {
                            let _ = DeleteObject(font);
                        }
                    }
                }
                drop(Box::from_raw(ptr));
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            paint(hwnd);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(state) = state_from(hwnd) {
                let next = hit_test(x, y);
                if next != state.hovered {
                    state.hovered = next;
                    let _ = windows::Win32::Graphics::Gdi::InvalidateRect(hwnd, None, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(index) = hit_test(x, y) {
                if index == 0 {
                    launch_host(hwnd);
                } else {
                    launch_client(hwnd);
                }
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

fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

const CREATE_NO_WINDOW: u32 = 0x08000000;

fn host_running() -> bool {
    let output = Command::new("tasklist")
        .args(["/FI", "IMAGENAME eq pc-agent.exe", "/NH"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match output {
        Ok(out) => String::from_utf8_lossy(&out.stdout)
            .to_ascii_lowercase()
            .contains("pc-agent.exe"),
        Err(_) => false,
    }
}

unsafe fn message(hwnd: HWND, text: &str, icon: bool) {
    let wide: Vec<u16> = format!("{text}\0").encode_utf16().collect();
    let flags = if icon { MB_OK | MB_ICONINFORMATION } else { MB_OK };
    MessageBoxW(hwnd, PCWSTR(wide.as_ptr()), w!("P2P Remote PC"), flags);
}

unsafe fn launch_host(hwnd: HWND) {
    if host_running() {
        message(
            hwnd,
            "被控端已在运行。\n请在任务栏托盘中打开「P2P Remote PC」查看短码和密码。",
            true,
        );
        return;
    }
    let exe = exe_dir().join("pc-agent.exe");
    if !exe.exists() {
        message(hwnd, "未找到 pc-agent.exe，请重新安装。", false);
        return;
    }
    let _ = Command::new(&exe)
        .current_dir(exe_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

unsafe fn launch_client(hwnd: HWND) {
    let exe = exe_dir().join("pc-client.exe");
    if !exe.exists() {
        message(hwnd, "未找到 pc-client.exe，请重新安装。", false);
        return;
    }
    let _ = Command::new(&exe)
        .current_dir(exe_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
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
        bottom: 120,
    };
    let blue = CreateSolidBrush(COLORREF(HEADER));
    FillRect(hdc, &header, blue);
    let _ = DeleteObject(blue);

    SetBkMode(hdc, TRANSPARENT);
    if let Some(state) = state_from(hwnd) {
        draw_text(hdc, state.title_font, "P2P Remote PC", 28, 18, 480, 36, 0x00FFFFFF);
        draw_text(
            hdc,
            state.small_font,
            "被控端 + 控制端 · 一台电脑两种角色",
            30,
            58,
            500,
            22,
            HEADER_DIM,
        );

        let cards = [
            (YELLOW, "作为被控端", "允许其他电脑控制这台电脑"),
            (GREEN, "控制其他电脑", "连接另一台运行被控端的电脑"),
        ];
        for (i, (color, title, sub)) in cards.iter().enumerate() {
            let r = card_rect(i);
            let fill = CreateSolidBrush(COLORREF(*color));
            let pen = windows::Win32::Graphics::Gdi::CreatePen(PS_SOLID, 2, COLORREF(0x00101010));
            let old_pen = SelectObject(hdc, pen);
            let old_brush = SelectObject(hdc, fill);
            let hovered = state.hovered == Some(i);
            if hovered {
                let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, 14, 14);
            } else {
                let _ = RoundRect(hdc, r.left, r.top, r.right, r.bottom, 14, 14);
            }
            SelectObject(hdc, old_brush);
            SelectObject(hdc, old_pen);
            let _ = DeleteObject(fill);
            let _ = DeleteObject(pen);

            draw_text(hdc, state.body_font, title, r.left + 22, r.top + 16, 360, 26, TEXT);
            draw_text(hdc, state.small_font, sub, r.left + 22, r.top + 48, 420, 22, TEXT2);
            draw_text(hdc, state.title_font, "›", r.right - 42, r.top + 24, 30, 40, TEXT);
        }

        draw_text(
            hdc,
            state.small_font,
            "两个组件按需启动；关闭本窗口不会退出已启动的角色。",
            28,
            404,
            540,
            20,
            TEXT2,
        );
    }

    let _ = EndPaint(hwnd, &ps);
}

fn create_font(height: i32, weight: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -height,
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
