//! 局域网设备发现（UDP 广播探测 + 单播应答）。
//!
//! 协议非常轻量：客户端向 `255.255.255.255:48899` 广播固定探测串，
//! 被控端在同一端口监听并单播回一段 JSON，包含设备 ID、名称、短码、
//! 本地信令端口，以及（仅在开启免密时）局域网免密口令。
//! 口令不会在默认配置下广播，发现本身也不代表可以免密连接。

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

pub const DISCOVERY_PORT: u16 = 48899;
pub const DISCOVERY_MAGIC: &str = "P2PREMOTE_DISCOVER_V1";

const PROTOCOL_VERSION: u32 = 1;

/// 被控端对外广播的信息（不含任何密码）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostAnnounce {
    pub device_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub pair_code: String,
    /// 本机信令 WebSocket 端口；0 表示本机没有可直连的本地信令服务。
    #[serde(default)]
    pub ws_port: u16,
    #[serde(default)]
    pub passwordless: bool,
    /// 仅当 `passwordless = true` 时携带，供同网段客户端免密连接。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_secret: Option<String>,
    #[serde(default)]
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct HostPacket {
    t: String,
    v: u32,
    #[serde(flatten)]
    host: HostAnnounce,
}

/// 扫描结果：应答内容 + 实际来源 IP。
#[derive(Debug, Clone)]
pub struct LanHost {
    pub device_id: String,
    pub name: String,
    pub pair_code: String,
    pub ws_port: u16,
    pub passwordless: bool,
    pub lan_secret: Option<String>,
    pub ip: String,
    pub version: String,
    /// 安卓手机被控端的 ADB 地址（`ip:5555`）；普通电脑被控端为 None。
    /// 非空时点击设备直接打开 scrcpy 投屏窗口，而不是走信令连接。
    pub phone_serial: Option<String>,
    /// 是否是通过 UDP 48899 自报身份（`version="android"`）的安卓手机被控端。
    /// 这类设备走局域网 WebRTC 免密连接，不依赖 ADB。
    pub is_android: bool,
}

impl LanHost {
    /// 可直接交给客户端的本地信令地址；无本地信令时返回 None。
    pub fn local_ws_url(&self) -> Option<String> {
        if self.ws_port == 0 || self.ip.is_empty() {
            None
        } else {
            Some(format!("ws://{}:{}/ws", self.ip, self.ws_port))
        }
    }
}

/// 后台应答线程共享的可变状态，设置页开关免密时实时更新。
pub struct DiscoveryState {
    inner: RwLock<HostAnnounce>,
}

impl DiscoveryState {
    pub fn new(announce: HostAnnounce) -> Self {
        Self {
            inner: RwLock::new(announce),
        }
    }

    fn snapshot(&self) -> HostAnnounce {
        self.inner.read().clone()
    }

    /// 开关局域网免密；开启时自动附带免密口令。
    pub fn set_passwordless(&self, enabled: bool, secret: String) {
        let mut guard = self.inner.write();
        guard.passwordless = enabled;
        guard.lan_secret = if enabled { Some(secret) } else { None };
    }
}

/// 启动 UDP 应答线程（常驻）。端口被占用时记录告警并放弃，不影响主流程。
pub fn spawn_responder(state: Arc<DiscoveryState>) {
    ensure_udp_firewall_rule(DISCOVERY_PORT);
    std::thread::Builder::new()
        .name("lan-discovery-responder".to_string())
        .spawn(move || responder_loop(state))
        .ok();
}

fn responder_loop(state: Arc<DiscoveryState>) {
    let socket = match UdpSocket::bind(("0.0.0.0", DISCOVERY_PORT)) {
        Ok(s) => s,
        Err(err) => {
            warn!(port = DISCOVERY_PORT, "LAN discovery responder bind failed: {err}");
            return;
        }
    };
    let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
    info!(port = DISCOVERY_PORT, "LAN discovery responder listening");

    let mut buf = [0u8; 512];
    loop {
        let (n, src) = match socket.recv_from(&mut buf) {
            Ok(v) => v,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => {
                warn!("LAN discovery recv error: {err}");
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }
        };
        let probe = String::from_utf8_lossy(&buf[..n]);
        if !probe.trim().starts_with(DISCOVERY_MAGIC) {
            continue;
        }
        let packet = HostPacket {
            t: "p2premote.host".to_string(),
            v: PROTOCOL_VERSION,
            host: state.snapshot(),
        };
        if let Ok(json) = serde_json::to_vec(&packet) {
            let _ = socket.send_to(&json, src);
        }
    }
}

/// 主动扫描同一局域网内的被控端，收集应答直到超时。
pub fn scan(timeout: Duration) -> Vec<LanHost> {
    let socket = match UdpSocket::bind(("0.0.0.0", 0)) {
        Ok(s) => s,
        Err(err) => {
            warn!("LAN discovery scan bind failed: {err}");
            return Vec::new();
        }
    };
    let _ = socket.set_broadcast(true);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(80)));

    let targets = broadcast_targets();
    for addr in &targets {
        let _ = socket.send_to(DISCOVERY_MAGIC.as_bytes(), addr);
    }
    // 无线网卡省电模式可能丢掉第一轮广播，补发一次。
    std::thread::sleep(Duration::from_millis(120));
    for addr in &targets {
        let _ = socket.send_to(DISCOVERY_MAGIC.as_bytes(), addr);
    }

    let deadline = Instant::now() + timeout;
    let mut found: HashMap<String, LanHost> = HashMap::new();
    let mut buf = [0u8; 2048];
    while Instant::now() < deadline {
        match socket.recv_from(&mut buf) {
            Ok((n, src)) => {
                let Ok(packet) = serde_json::from_slice::<HostPacket>(&buf[..n]) else {
                    continue;
                };
                if packet.t != "p2premote.host" || packet.host.device_id.is_empty() {
                    continue;
                }
                let ip = match src.ip() {
                    IpAddr::V4(v4) => v4.to_string(),
                    IpAddr::V6(v6) => v6.to_string(),
                };
                let is_android = packet.host.version.eq_ignore_ascii_case("android");
                let clean_name = {
                    let t = packet.host.name.trim();
                    if t.is_empty() || t == ip || t.parse::<IpAddr>().is_ok() {
                        String::new()
                    } else {
                        t.to_string()
                    }
                };
                found.insert(
                    packet.host.device_id.clone(),
                    LanHost {
                        device_id: packet.host.device_id,
                        name: clean_name,
                        pair_code: packet.host.pair_code,
                        ws_port: packet.host.ws_port,
                        passwordless: packet.host.passwordless,
                        lan_secret: packet.host.lan_secret,
                        ip,
                        is_android,
                        version: packet.host.version,
                        phone_serial: None,
                    },
                );
            }
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(_) => break,
        }
    }
    let mut hosts: Vec<LanHost> = found.into_values().collect();
    hosts.sort_by(|a, b| a.name.cmp(&b.name));
    hosts
}

/// 扫描局域网内开放 ADB 端口（已执行 `adb tcpip`）的安卓手机，转成统一的设备条目。
///
/// 扫描到后顺手 `adb connect` 并读取型号，点击时即可直接开始投屏。
pub fn scan_phones() -> Vec<LanHost> {
    let mut out = Vec::new();
    for addr in pc_core::lan_adb::scan_adb_hosts(5555, Duration::from_millis(450)) {
        let connected = pc_core::lan_adb::adb_connect(&addr).is_ok();
        let mut model = if connected {
            pc_core::lan_adb::device_model(&addr)
        } else {
            String::new()
        };
        if connected && model.trim().is_empty() {
            std::thread::sleep(Duration::from_millis(120));
            model = pc_core::lan_adb::device_model(&addr);
        }
        let ip = addr
            .rsplit_once(':')
            .map(|(host, _)| host.to_string())
            .unwrap_or_else(|| addr.clone());
        let clean_model = {
            let t = model.trim();
            if t.is_empty() || t == ip || t.parse::<IpAddr>().is_ok() {
                String::new()
            } else {
                t.to_string()
            }
        };
        out.push(LanHost {
            device_id: format!("phone:{addr}"),
            name: clean_model,
            pair_code: String::new(),
            ws_port: 0,
            passwordless: true,
            lan_secret: None,
            ip,
            version: "android".to_string(),
            phone_serial: Some(addr),
            is_android: false,
        });
    }
    out
}

/// 从信令地址解析本机可对外直连的端口；仅当地址指向回环时有效，否则返回 0。
pub fn local_signaling_port(ws_url: &str) -> u16 {
    let rest = match ws_url
        .strip_prefix("ws://")
        .or_else(|| ws_url.strip_prefix("wss://"))
    {
        Some(r) => r,
        None => return 0,
    };
    let host_port = rest.split('/').next().unwrap_or("");
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (h, tail) = bracketed.split_once(']').unwrap_or((bracketed, ""));
        (
            h,
            tail.strip_prefix(':')
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(8443),
        )
    } else if let Some((h, p)) = host_port.rsplit_once(':') {
        (h, p.parse::<u16>().ok().unwrap_or(8443))
    } else {
        (host_port, 8443)
    };
    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1";
    if is_loopback {
        port
    } else {
        0
    }
}

fn broadcast_targets() -> Vec<SocketAddr> {
    let mut out = Vec::new();
    out.push(SocketAddr::from((Ipv4Addr::BROADCAST, DISCOVERY_PORT)));
    // 同机自测（agent 与客户端跑在同一台电脑）时也能发现。
    out.push(SocketAddr::from((Ipv4Addr::LOCALHOST, DISCOVERY_PORT)));
    for ip in pc_core::config::detect_local_lan_ips() {
        if let Ok(IpAddr::V4(v4)) = ip.parse::<IpAddr>() {
            if !v4.is_loopback() && !v4.is_unspecified() {
                let octets = v4.octets();
                out.push(SocketAddr::from((
                    Ipv4Addr::new(octets[0], octets[1], octets[2], 255),
                    DISCOVERY_PORT,
                )));
            }
        }
    }
    out
}

fn ensure_udp_firewall_rule(port: u16) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    let rule_name = format!("P2P Remote PC LAN Discovery {port}");
    let exists = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={rule_name}"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    if matches!(exists, Ok(s) if !s.success()) {
        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={rule_name}"),
                "dir=in",
                "action=allow",
                "protocol=UDP",
                &format!("localport={port}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}
