//! 「无线调试配对」小窗口（增强模式）。
//!
//! 增强模式用无线调试（adb over Wi-Fi）驱动手机端的 MediaCodec 直编 + 真触摸注入，
//! 拖动是逐帧跟手的；默认的免 ADB 模式仍然保留。这里只负责一次性配对：
//! 用户在手机「开发者选项 → 无线调试 → 使用配对码配对设备」里拿到地址和 6 位码，
//! 填进来后依次执行 `adb pair` 与 `adb connect`。

use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GetMessageW, GetSystemMetrics, GetWindowTextW, LoadCursorW, MessageBoxW,
    PostQuitMessage, RegisterClassExW, SendMessageW, SetForegroundWindow, ShowWindow,
    TranslateMessage, HMENU, IDC_ARROW, MB_ICONERROR, MB_OK, MSG, SM_CXSCREEN, SM_CYSCREEN,
    SW_SHOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_DESTROY,
    WM_SETFONT, WM_SETTEXT, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_OVERLAPPED, WS_SYSMENU,
    WS_TABSTOP, WS_VISIBLE, WS_BORDER, ES_AUTOHSCROLL, BS_DEFPUSHBUTTON,
};

#[link(name = "user32")]
extern "system" {
    fn EnableWindow(hwnd: isize, enable: i32) -> i32;
}

const ID_ADDR: usize = 1001;
const ID_CODE: usize = 1002;
const ID_CONN: usize = 1003;
const ID_GO: usize = 1010;
const ID_STATUS: usize = 1020;

/// 已经开着一个小窗时不再重复创建。
static OPEN: AtomicBool = AtomicBool::new(false);

struct Ctl {
    addr: isize,
    code: isize,
    conn: isize,
    go: isize,
    status: isize,
}

fn ctl_slot() -> &'static std::sync::Mutex<Option<Ctl>> {
    static SLOT: std::sync::Mutex<Option<Ctl>> = std::sync::Mutex::new(None);
    &SLOT
}

/// 打开配对窗口（在独立线程里跑自己的消息循环）。
pub fn open() {
    if OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let ok = unsafe { run_window() };
        if !ok {
            OPEN.store(false, Ordering::SeqCst);
        }
    });
}

unsafe fn run_window() -> bool {
    let Ok(hinstance) = GetModuleHandleW(None) else {
        return false;
    };
    let class_name = w!("BlinkDeskPairWindow");
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: HINSTANCE(hinstance.0),
        hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW).unwrap_or_default(),
        lpszClassName: class_name,
        ..Default::default()
    };
    // 重复注册同一个类会失败，忽略即可（同类窗口已经存在时仍能创建）。
    RegisterClassExW(&wc);

    let (screen_w, screen_h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let (width, height) = (470, 320);
    let hwnd = match CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class_name,
        w!("无线调试配对 · 增强模式"),
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
        ((screen_w - width) / 2).max(0),
        ((screen_h - height) / 2).max(0),
        width,
        height,
        HWND::default(),
        HMENU::default(),
        hinstance,
        None,
    ) {
        Ok(h) => h,
        Err(_) => return false,
    };

    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);

    let mut msg = MSG::default();
    loop {
        let ret = GetMessageW(&mut msg, HWND::default(), 0, 0);
        if ret.0 <= 0 {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    true
}

unsafe fn make(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: usize,
    hinstance: HMODULE,
) -> HWND {
    CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        class,
        text,
        style,
        x,
        y,
        w,
        h,
        parent,
        HMENU(id as *mut core::ffi::c_void),
        HINSTANCE(hinstance.0),
        None,
    )
    .unwrap_or_default()
}

fn label_style() -> WINDOW_STYLE {
    WS_CHILD | WS_VISIBLE
}

fn edit_style() -> WINDOW_STYLE {
    WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32)
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let hinstance = GetModuleHandleW(None).unwrap_or_default();
            let font = GetStockObject(DEFAULT_GUI_FONT);
            let mut all = Vec::new();

            let hint = make(
                hwnd,
                w!("STATIC"),
                w!("手机：设置 → 开发者选项 → 无线调试 →「使用配对码配对设备」，\r\n把显示的 IP:端口 和 6 位配对码填到下面。配对一次即可，之后可直接连接。"),
                label_style(),
                14,
                10,
                440,
                44,
                0,
                hinstance,
            );
            all.push(hint);

            let l1 = make(hwnd, w!("STATIC"), w!("配对地址"), label_style(), 14, 66, 100, 22, 0, hinstance);
            let addr = make(hwnd, w!("EDIT"), w!(""), edit_style(), 120, 64, 320, 26, ID_ADDR, hinstance);
            let l2 = make(hwnd, w!("STATIC"), w!("配对码"), label_style(), 14, 102, 100, 22, 0, hinstance);
            let code = make(hwnd, w!("EDIT"), w!(""), edit_style(), 120, 100, 120, 26, ID_CODE, hinstance);
            let l3 = make(hwnd, w!("STATIC"), w!("连接地址"), label_style(), 14, 138, 100, 22, 0, hinstance);
            let conn = make(hwnd, w!("EDIT"), w!(""), edit_style(), 120, 136, 320, 26, ID_CONN, hinstance);
            let l4 = make(
                hwnd,
                w!("STATIC"),
                w!("连接地址留空时自动使用「IP:5555」；填手机无线调试页显示的连接端口更可靠。"),
                label_style(),
                14,
                166,
                440,
                22,
                0,
                hinstance,
            );
            all.push(l4);
            let go = make(
                hwnd,
                w!("BUTTON"),
                w!("配对并连接"),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32),
                120,
                196,
                120,
                32,
                ID_GO,
                hinstance,
            );
            let status = make(
                hwnd,
                w!("STATIC"),
                w!(""),
                label_style(),
                14,
                240,
                440,
                60,
                ID_STATUS,
                hinstance,
            );
            all.push(status);

            for c in [l1, addr, l2, code, l3, conn, go, hint].into_iter().chain(all) {
                if !c.is_invalid() {
                    SendMessageW(c, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
                }
            }

            *ctl_slot().lock().unwrap() = Some(Ctl {
                addr: addr.0 as isize,
                code: code.0 as isize,
                conn: conn.0 as isize,
                go: go.0 as isize,
                status: status.0 as isize,
            });
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            if id == ID_GO {
                start_pairing();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            *ctl_slot().lock().unwrap() = None;
            OPEN.store(false, Ordering::SeqCst);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn set_text(hwnd: isize, text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        SendMessageW(
            HWND(hwnd as *mut core::ffi::c_void),
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
        );
    }
}

fn get_text(hwnd: isize) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(HWND(hwnd as *mut core::ffi::c_void), &mut buf) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

fn start_pairing() {
    let Some((addr_h, code_h, conn_h, go_h, status_h)) =
        ctl_slot().lock().unwrap().as_ref().map(|c| (c.addr, c.code, c.conn, c.go, c.status))
    else {
        return;
    };
    let addr = get_text(addr_h).trim().to_string();
    let code = get_text(code_h).trim().to_string();
    let conn = get_text(conn_h).trim().to_string();

    if addr.is_empty() || !addr.contains(':') {
        set_text(status_h, "配对地址要填手机显示的「IP:端口」，例如 192.168.1.5:37123。");
        return;
    }
    if code.is_empty() {
        set_text(status_h, "请填写手机上显示的 6 位配对码。");
        return;
    }
    let conn = if conn.is_empty() {
        let ip = addr.rsplit_once(':').map(|(ip, _)| ip).unwrap_or(addr.as_str());
        format!("{ip}:5555")
    } else {
        conn
    };

    set_text(status_h, "正在配对…");
    unsafe {
        let _ = EnableWindow(go_h, 0);
    }

    std::thread::spawn(move || {
        let mut report = String::new();
        match pc_core::lan_adb::adb_pair(&addr, &code) {
            Ok(out) => {
                if !out.is_empty() {
                    report.push_str(&out);
                    report.push_str("\r\n");
                }
                match pc_core::lan_adb::adb_connect(&conn) {
                    Ok(out) => {
                        report.push_str(&out);
                        report.push_str("\r\n配对完成，回到主界面点『扫描刷新』即可看到这台手机。");
                    }
                    Err(err) => {
                        report.push_str(&format!("配对成功，但连接 {conn} 失败：{err}\r\n可把连接地址改成无线调试页显示的端口再试。"));
                    }
                }
            }
            Err(err) => {
                report.push_str(&format!("配对失败：{err}\r\n请确认手机和电脑在同一局域网，且配对码未过期（过期就重新点『使用配对码配对设备』）。"));
            }
        }
        set_text(status_h, &report);
        unsafe {
            let _ = EnableWindow(go_h, 1);
        }
    });
}

/// 让编译器知道已导出的错误框宏不会用到（保留给未来的失败提示）。
#[allow(dead_code)]
fn show_error(text: &str) {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            HWND::default(),
            PCWSTR(wide.as_ptr()),
            w!("BlinkDesk"),
            MB_OK | MB_ICONERROR,
        );
    }
}
