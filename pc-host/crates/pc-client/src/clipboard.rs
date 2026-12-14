use std::sync::{Arc, Mutex};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_UNICODETEXT: u32 = 13;

pub struct Clipboard {
    last_hash: Arc<Mutex<Option<String>>>,
}

impl Clipboard {
    /// 应用被控端剪贴板内容，并记录 hash 防止回传形成回声。
    pub fn set_remote(&self, text: &str) {
        let hash = sha256_hex(text);
        if write_clipboard(text).is_ok() {
            *self.last_hash.lock().unwrap() = Some(hash);
        }
    }

    /// 读取当前本地 Windows 剪贴板文本（用于一键粘贴到手机）。
    pub fn read_local(&self) -> Option<String> {
        read_clipboard()
    }
}

pub fn spawn() -> (Clipboard, UnboundedReceiver<(String, String)>) {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<(String, String)>();
    let last_hash: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let thread_hash = last_hash.clone();
    std::thread::Builder::new()
        .name("clipboard-poll".to_string())
        .spawn(move || poll_clipboard(tx, thread_hash))
        .expect("spawn clipboard poller");
    (
        Clipboard {
            last_hash,
        },
        rx,
    )
}

fn poll_clipboard(tx: UnboundedSender<(String, String)>, last_hash: Arc<Mutex<Option<String>>>) {
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let Some(text) = read_clipboard() else {
            continue;
        };
        if text.is_empty() || text.len() > 1_000_000 {
            continue;
        }
        let hash = sha256_hex(&text);
        let mut guard = last_hash.lock().unwrap();
        if guard.as_deref() == Some(hash.as_str()) {
            continue;
        }
        *guard = Some(hash.clone());
        drop(guard);
        if tx.send((text, hash)).is_err() {
            break;
        }
    }
}

fn read_clipboard() -> Option<String> {
    unsafe {
        OpenClipboard(HWND::default()).ok()?;
        let handle = GetClipboardData(CF_UNICODETEXT).ok();
        let result = handle.and_then(|handle| {
            if handle.is_invalid() {
                return None;
            }
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
                if len > 2_000_000 {
                    break;
                }
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        });
        let _ = CloseClipboard();
        result
    }
}

fn write_clipboard(text: &str) -> windows::core::Result<()> {
    unsafe {
        OpenClipboard(HWND::default())?;
        let _ = EmptyClipboard();
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let bytes = wide.len() * 2;
        let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes)?;
        let ptr = GlobalLock(hglobal) as *mut u16;
        if ptr.is_null() {
            let _ = windows::Win32::Foundation::GlobalFree(hglobal);
            let _ = CloseClipboard();
            return Err(windows::core::Error::from_win32());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hglobal);
        let set = SetClipboardData(CF_UNICODETEXT, HANDLE(hglobal.0));
        let _ = CloseClipboard();
        set.map(|_| ())
    }
}

pub fn sha256_hex(text: &str) -> String {
    let digest = Sha256::digest(text.as_bytes());
    hex::encode(digest)
}
