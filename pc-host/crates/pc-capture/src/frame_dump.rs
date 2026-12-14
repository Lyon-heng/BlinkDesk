//! 帧级诊断 dump（非侵入、环境变量开关控制）。
//!
//! 用途：复现"鼠标停住后残留指针轮廓"时，把编码链路各阶段的帧落盘为 32bpp BMP，
//! 配合 `meta.jsonl` 里的光标坐标/尺寸元数据，逐帧判断残影来自双光标、低码率残差还是缓冲竞态。
//!
//! 三层采样点：
//! - `pre`：DXGI 叠加光标前的纯桌面帧（排除驱动光标是否已合成进桌面）；
//! - `gpu`：叠加光标后、VP 转换前的 BGRA 帧；
//! - `nv12`：VP 转换后的编码输入帧（I420 读回）。
//!
//! 开关：
//! - `PCREMOTE_FRAME_DUMP=1` 开启；未设置或为空则完全不工作、零开销。
//! - `PCREMOTE_FRAME_DUMP_DIR` 自定义输出目录，默认 `logs/frame-dump`。
//! - 最多落盘 `MAX_FRAMES` 帧，避免长时间串流写爆磁盘。

use std::fs::{create_dir_all, File};
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static FRAME: AtomicU32 = AtomicU32::new(0);
const MAX_FRAMES: u32 = 240;

fn enabled() -> bool {
    std::env::var("PCREMOTE_FRAME_DUMP")
        .map(|v| !v.is_empty() && v != "0" && v != "false")
        .unwrap_or(false)
}

/// 是否开启帧 dump（供调用方在做昂贵的 GPU→CPU 回读前先判断）。
pub fn is_enabled() -> bool {
    enabled()
}

fn dump_dir() -> String {
    std::env::var("PCREMOTE_FRAME_DUMP_DIR").unwrap_or_else(|_| "logs/frame-dump".to_string())
}

/// 把一帧 BGRA（字节序 B,G,R,A）写为 top-down 32bpp BMP。
/// `cursor` 为该帧叠加光标时查询到的屏幕坐标；`None` 表示光标不可见/越界。
pub fn dump_bgra(bgra: &[u8], w: u32, h: u32, tag: &str, cursor: Option<(i32, i32)>) {
    if !enabled() {
        return;
    }
    write_bmp(bgra, w, h, tag, cursor);
}

/// 把一帧 I420（Y 平面 + 紧凑 U/V 平面，BT.601 有限范围）转 BGRA 后写 BMP。
pub fn dump_i420(i420: &[u8], w: u32, h: u32, tag: &str, cursor: Option<(i32, i32)>) {
    if !enabled() {
        return;
    }
    let w = w.max(1) as usize;
    let h = h.max(1) as usize;
    let cw = w / 2;
    let ch = h / 2;
    let y_len = w * h;
    let uv_len = cw * ch;
    if i420.len() < y_len + 2 * uv_len {
        return;
    }

    let mut bgra = vec![0u8; w * h * 4];
    let y_plane = &i420[0..y_len];
    let u_plane = &i420[y_len..y_len + uv_len];
    let v_plane = &i420[y_len + uv_len..y_len + 2 * uv_len];

    for row in 0..h {
        for col in 0..w {
            let y = y_plane[row * w + col] as i32;
            let u = u_plane[(row / 2) * cw + col / 2] as i32 - 128;
            let v = v_plane[(row / 2) * cw + col / 2] as i32 - 128;
            let c = y - 16;
            let r = ((298 * c + 409 * v + 128) >> 8).clamp(0, 255);
            let g = ((298 * c - 100 * u - 208 * v + 128) >> 8).clamp(0, 255);
            let b = ((298 * c + 516 * u + 128) >> 8).clamp(0, 255);
            let idx = (row * w + col) * 4;
            bgra[idx] = b as u8;
            bgra[idx + 1] = g as u8;
            bgra[idx + 2] = r as u8;
            bgra[idx + 3] = 255;
        }
    }
    write_bmp(&bgra, w as u32, h as u32, tag, cursor);
}

fn write_bmp(bgra: &[u8], w: u32, h: u32, tag: &str, cursor: Option<(i32, i32)>) {
    let n = FRAME.fetch_add(1, Ordering::Relaxed);
    if n >= MAX_FRAMES {
        return;
    }

    let dir = dump_dir();
    if create_dir_all(&dir).is_err() {
        return;
    }

    let w = w.max(1) as usize;
    let h = h.max(1) as usize;
    let row = w * 4;
    let img_size = (row * h) as u32;
    let file_size = 54u32 + img_size;

    let mut buf = Vec::with_capacity(file_size as usize);

    // BITMAPFILEHEADER（14 字节）
    buf.extend_from_slice(&[b'B', b'M']);
    buf.extend_from_slice(&file_size.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // bfReserved1
    buf.extend_from_slice(&0u16.to_le_bytes()); // bfReserved2
    buf.extend_from_slice(&54u32.to_le_bytes()); // bfOffBits

    // BITMAPINFOHEADER（40 字节）
    buf.extend_from_slice(&40u32.to_le_bytes()); // biSize
    buf.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    buf.extend_from_slice(&(-(h as i32)).to_le_bytes()); // biHeight 负值 = top-down
    buf.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    buf.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    buf.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    buf.extend_from_slice(&img_size.to_le_bytes()); // biSizeImage
    buf.extend_from_slice(&[0u8; 16]); // biXPels/YPelsPerMeter, biClrUsed, biClrImportant

    let expected = w * h * 4;
    let pixels = &bgra[..expected.min(bgra.len())];
    buf.extend_from_slice(pixels);

    let name = format!("{dir}/frame-{n:04}-{tag}.bmp");
    if let Ok(mut f) = File::create(&name) {
        let _ = f.write_all(&buf);
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let (cx, cy) = cursor.unwrap_or((i32::MIN, i32::MIN));
    let line = format!(
        "{{\"frame\":{n},\"time_ms\":{ts},\"tag\":\"{tag}\",\"w\":{w},\"h\":{h},\"cursor_x\":{cx},\"cursor_y\":{cy}}}\n"
    );
    if let Ok(mut j) = File::options()
        .create(true)
        .append(true)
        .open(format!("{dir}/meta.jsonl"))
    {
        let _ = j.write_all(line.as_bytes());
    }
}
