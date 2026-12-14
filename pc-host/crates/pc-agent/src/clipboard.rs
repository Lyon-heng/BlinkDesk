use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::ptr::copy_nonoverlapping;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::CF_UNICODETEXT;

const MAX_CLIPBOARD_BYTES: usize = 64 * 1024;

/// 双向剪贴板同步状态机（通过 SHA-256 哈希去重防止 PC<->App 死循环回声）。
pub struct ClipboardSync {
    last_hash: Mutex<String>,
}

impl ClipboardSync {
    pub fn new() -> Self {
        Self {
            last_hash: Mutex::new(String::new()),
        }
    }

    /// 轮询读取 Windows 剪贴板文本；若有新变更则返回 `(utf8_text, sha256_hex)`。
    pub fn poll_local_change(&self) -> Option<(String, String)> {
        let text = read_win_clipboard_text()?;
        if text.is_empty() || text.len() > MAX_CLIPBOARD_BYTES {
            return None;
        }
        let hash = sha256_hex(&text);
        let mut guard = self.last_hash.lock();
        if *guard == hash {
            return None;
        }
        *guard = hash.clone();
        Some((text, hash))
    }

    /// 应用来自远端控制端的剪贴板文本（若哈希一致则跳过）。
    pub fn apply_remote_text(&self, text: &str, remote_hash: &str) -> Result<bool, String> {
        if text.len() > MAX_CLIPBOARD_BYTES {
            return Err("clipboard text exceeds 64KB limit".to_string());
        }
        let computed = sha256_hex(text);
        let expected_hash = if remote_hash.is_empty() {
            computed.as_str()
        } else {
            remote_hash
        };
        {
            let mut guard = self.last_hash.lock();
            if *guard == computed || *guard == expected_hash {
                return Ok(false);
            }
            *guard = computed;
        }
        write_win_clipboard_text(text)?;
        Ok(true)
    }
}

impl Default for ClipboardSync {
    fn default() -> Self {
        Self::new()
    }
}

pub fn sha256_hex(s: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(s.as_bytes());
    hex::encode(hasher.finalize())
}

fn read_win_clipboard_text() -> Option<String> {
    unsafe {
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let res = (|| -> Option<String> {
            let handle: HANDLE = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < MAX_CLIPBOARD_BYTES {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        res
    }
}

pub(crate) fn write_win_clipboard_text(text: &str) -> Result<(), String> {
    let mut utf16: Vec<u16> = text.encode_utf16().collect();
    utf16.push(0);
    let byte_len = utf16.len() * std::mem::size_of::<u16>();

    unsafe {
        OpenClipboard(HWND::default()).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        let res = (|| -> Result<(), String> {
            EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len)
                .map_err(|e| format!("GlobalAlloc failed: {e}"))?;
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                return Err("GlobalLock returned null".to_string());
            }
            copy_nonoverlapping(utf16.as_ptr(), dst, utf16.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hmem.0))
                .map_err(|e| format!("SetClipboardData failed: {e}"))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_hash_dedup_prevents_echo_loop() {
        let sync = ClipboardSync::new();
        let text = "Hello Agile Capsule";
        let hash = sha256_hex(text);
        *sync.last_hash.lock() = hash.clone();

        // Same hash from remote should be skipped (Ok(false)) without touching OS clipboard
        let applied = sync.apply_remote_text(text, &hash).unwrap();
        assert!(!applied);
    }
}
