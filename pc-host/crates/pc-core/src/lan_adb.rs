//! 局域网 ADB 手机发现（PC 主界面「我的设备」共用）。
//!
//! 与 scrcpy 无线调试不同，这里扫描局域网内开放 ADB TCP 端口（默认 5555）的手机，
//! 适用于手机之前通过 USB 执行过 `adb tcpip 5555`、但未开启「无线调试」的场景。

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Context, Result};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 定位 adb.exe：程序目录 `android\adb.exe` → 程序目录 → 仓库 `tools\platform-tools\adb.exe` → PATH。
pub fn resolve_adb_path() -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("android").join("adb.exe"));
            candidates.push(dir.join("adb.exe"));
            let mut cur = Some(dir);
            for _ in 0..6 {
                if let Some(d) = cur {
                    candidates.push(d.join("tools").join("platform-tools").join("adb.exe"));
                    cur = d.parent();
                } else {
                    break;
                }
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("adb"))
}

fn run_adb_output(args: &[&str]) -> Result<String> {
    let adb = resolve_adb_path();
    let out = Command::new(&adb)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .with_context(|| format!("执行 adb 失败: {}", adb.display()))?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if !out.status.success() {
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        bail!("{detail}");
    }
    Ok(stdout)
}

/// 无线连接一台 ADB-over-TCP 设备。
pub fn adb_connect(addr: &str) -> Result<String> {
    let out = run_adb_output(&["connect", addr])?;
    let lower = out.to_ascii_lowercase();
    if lower.contains("failed") || lower.contains("cannot") || lower.contains("unable") {
        bail!("{out}");
    }
    Ok(out)
}

/// 用「无线调试」里的配对码完成一次 adb pair（增强模式的一次性授权）。
pub fn adb_pair(addr: &str, code: &str) -> Result<String> {
    let out = run_adb_output(&["pair", addr, code])?;
    let lower = out.to_ascii_lowercase();
    if lower.contains("failed") || lower.contains("cannot") || lower.contains("unable") {
        bail!("{out}");
    }
    Ok(out)
}

fn normalize_android_name(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty()
        || t.eq_ignore_ascii_case("null")
        || t.eq_ignore_ascii_case("unknown")
        || t.eq_ignore_ascii_case("android")
        || t.parse::<std::net::IpAddr>().is_ok()
    {
        return None;
    }
    Some(t.to_string())
}

fn parse_adb_devices_l_model(serial: &str) -> String {
    let Ok(out) = run_adb_output(&["devices", "-l"]) else {
        return String::new();
    };
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let Some(dev) = parts.next() else {
            continue;
        };
        if !dev.eq_ignore_ascii_case(serial) {
            continue;
        }
        for tok in parts {
            if let Some(m) = tok.strip_prefix("model:") {
                let clean = m.replace('_', " ");
                if let Some(name) = normalize_android_name(&clean) {
                    return name;
                }
            }
        }
    }
    String::new()
}

/// 读取安卓设备友好名称（优先系统设置设备名 / 市场型号名 / 品牌+型号，兜底 `adb devices -l`；失败返回空串）。
pub fn device_model(serial: &str) -> String {
    if let Ok(out) = run_adb_output(&[
        "-s",
        serial,
        "shell",
        "sh",
        "-c",
        "n=$(settings get global device_name 2>/dev/null); m=$(getprop ro.product.marketname); [ -z \"$m\" ] && m=$(getprop ro.product.odm.marketname); [ -z \"$m\" ] && m=$(getprop ro.product.vendor.marketname); b=$(getprop ro.product.brand); md=$(getprop ro.product.model); echo \"$n|$m|$b|$md\"",
    ]) {
        let segs: Vec<&str> = out.split('|').collect();
        if segs.len() == 4 {
            if let Some(name) = normalize_android_name(segs[0]) {
                return name;
            }
            if let Some(market) = normalize_android_name(segs[1]) {
                return market;
            }
            let brand = normalize_android_name(segs[2]);
            let model = normalize_android_name(segs[3]);
            match (brand, model) {
                (Some(b), Some(m)) => {
                    if m.to_ascii_lowercase().starts_with(&b.to_ascii_lowercase()) {
                        return m;
                    }
                    let mut chars = b.chars();
                    let cap_brand = match chars.next() {
                        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                        None => b,
                    };
                    return format!("{cap_brand} {m}");
                }
                (None, Some(m)) => return m,
                (Some(b), None) => return b,
                (None, None) => {}
            }
        }
    }

    if let Ok(out) = run_adb_output(&["-s", serial, "shell", "getprop", "ro.product.model"]) {
        if let Some(name) = normalize_android_name(&out) {
            return name;
        }
    }

    parse_adb_devices_l_model(serial)
}

fn local_ipv4_fallback() -> Option<std::net::Ipv4Addr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(v4) => Some(v4),
        _ => None,
    }
}

/// 枚举本机所有已启用 IPv4 网卡的 /24 前缀（跳过回环、169.254、隧道/VPN 网卡）。
fn local_ipv4_prefixes() -> Vec<[u8; 3]> {
    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, GAA_FLAG_INCLUDE_PREFIX, GAA_FLAG_SKIP_ANYCAST,
        GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH,
    };
    use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let flags = GAA_FLAG_INCLUDE_PREFIX
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 15_000;
    let mut buffer: Vec<u8> = vec![0; size as usize];
    let mut ret = unsafe {
        GetAdaptersAddresses(
            AF_INET.0 as u32,
            flags,
            None,
            Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        )
    };
    if ret == windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW.0 {
        buffer.resize(size as usize, 0);
        ret = unsafe {
            GetAdaptersAddresses(
                AF_INET.0 as u32,
                flags,
                None,
                Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            )
        };
    }
    if ret != 0 {
        let mut fallback = Vec::new();
        if let Some(ip) = local_ipv4_fallback() {
            let o = ip.octets();
            fallback.push([o[0], o[1], o[2]]);
        }
        return fallback;
    }

    let mut prefixes: Vec<[u8; 3]> = Vec::new();
    unsafe {
        let mut current = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !current.is_null() {
            let adapter = &*current;
            // IfOperStatusUp=1；跳过回环(24)、隧道(131)、PPP(23)
            let usable = adapter.OperStatus.0 == 1
                && adapter.IfType != 24
                && adapter.IfType != 131
                && adapter.IfType != 23;
            if usable {
                let mut unicast = adapter.FirstUnicastAddress;
                while !unicast.is_null() {
                    let ua = &*unicast;
                    let sockaddr = ua.Address.lpSockaddr;
                    if !sockaddr.is_null() && (*sockaddr).sa_family == AF_INET {
                        let sin = &*(sockaddr as *const SOCKADDR_IN);
                        let o = sin.sin_addr.S_un.S_addr.to_ne_bytes();
                        let loopback = o[0] == 127;
                        let link_local = o[0] == 169 && o[1] == 254;
                        let prefix = [o[0], o[1], o[2]];
                        if !loopback && !link_local && !prefixes.contains(&prefix) {
                            prefixes.push(prefix);
                        }
                    }
                    unicast = ua.Next;
                }
            }
            current = adapter.Next;
        }
    }
    prefixes.truncate(4);
    prefixes
}

/// 扫描本机所有网段内开放 ADB 端口的设备，返回 `ip:port` 列表。
///
/// `timeout` 为单次 TCP 连接超时；手机息屏省电时首个 SYN 可能延迟，建议 ≥400ms。
pub fn scan_adb_hosts(port: u16, timeout: Duration) -> Vec<String> {
    let prefixes = local_ipv4_prefixes();
    if prefixes.is_empty() {
        return Vec::new();
    }
    let mut targets: Vec<std::net::SocketAddr> = Vec::new();
    for prefix in &prefixes {
        for host in 1u16..=254 {
            let ip = std::net::Ipv4Addr::new(prefix[0], prefix[1], prefix[2], host as u8);
            targets.push(std::net::SocketAddr::from((ip, port)));
        }
    }
    let found = Arc::new(Mutex::new(Vec::new()));
    let cursor = Arc::new(AtomicUsize::new(0));
    let workers = 64.min(targets.len());
    std::thread::scope(|scope| {
        for _ in 0..workers {
            let found = found.clone();
            let cursor = cursor.clone();
            let targets = &targets;
            scope.spawn(move || loop {
                let index = cursor.fetch_add(1, Ordering::Relaxed);
                if index >= targets.len() {
                    break;
                }
                let addr = targets[index];
                if std::net::TcpStream::connect_timeout(&addr, timeout).is_ok() {
                    found.lock().unwrap().push(addr.to_string());
                }
            });
        }
    });
    let mut result = found.lock().unwrap().clone();
    result.sort();
    result.dedup();
    result
}
