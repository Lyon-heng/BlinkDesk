use serde::Deserialize;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tracing::{info, warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 取本机出口网卡的 IPv4，用于向客户端下发内网可用的 TURN 中继地址。
fn detect_lan_ipv4() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip.to_string())
    }
}

/// Owns an auto-launched local `signaling-server.exe` child process and terminates it on drop.
/// Also binds it to a Win32 Job Object (`KILL_ON_JOB_CLOSE`) so hard termination never leaks port 8443.
pub struct LocalSignalingGuard {
    child: Option<Child>,
    job_raw: usize,
    pub port: u16,
    pub launched_by_us: bool,
}

impl Drop for LocalSignalingGuard {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            info!(
                port = self.port,
                launched_by_us = self.launched_by_us,
                "Stopping auto-launched local signaling server (pid={})",
                c.id()
            );
            let _ = c.kill();
            let _ = c.wait();
        }
        if self.job_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.job_raw as *mut _));
            }
            self.job_raw = 0;
        }
    }
}

fn attach_kill_on_close_job(child: &Child) -> usize {
    unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else {
            return 0;
        };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set_ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
        .is_ok();
        if !set_ok {
            let _ = CloseHandle(job);
            return 0;
        }
        if AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).is_err() {
            let _ = CloseHandle(job);
            return 0;
        }
        job.0 as usize
    }
}

/// Ensures local signaling is running when `ws_url` points to loopback and `auto_start` is true.
/// Looks for `signaling-server.exe` / `start_signaling.bat` next to `pc-agent.exe` or in `../SignalingServer/`.
pub fn ensure_local_signaling_started(ws_url: &str, auto_start: bool) -> Option<LocalSignalingGuard> {
    if !auto_start {
        return None;
    }

    let (is_loopback, port) = parse_loopback_target(ws_url)?;
    if !is_loopback {
        return None;
    }

    if is_tcp_port_open(port) {
        info!(port, "Local signaling port already listening; reusing existing server");
        return Some(LocalSignalingGuard {
            child: None,
            job_raw: 0,
            port,
            launched_by_us: false,
        });
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));

    // Try ensuring Windows Firewall rule silently when running elevated
    try_ensure_firewall_rule(port);

    let exe_candidates = [
        exe_dir.join("signaling-server.exe"),
        exe_dir.join("..").join("SignalingServer").join("signaling-server.exe"),
    ];
    let bat_candidates = [
        exe_dir.join("start_signaling.bat"),
        exe_dir.join("..").join("SignalingServer").join("start_signaling.bat"),
    ];

    let child = if let Some(bin_path) = exe_candidates.into_iter().find(|p| p.exists()) {
        info!(path = %bin_path.display(), port, "Auto-starting local signaling-server.exe");
        let mut cmd = Command::new(&bin_path);
        if let Some(parent) = bin_path.parent() {
            cmd.current_dir(parent);
        }
        let ts_state_dir = exe_dir.join("tailscale-state");
        let ts_hostname = std::env::var("TAILSCALE_HOSTNAME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| std::env::var("COMPUTERNAME").ok())
            .unwrap_or_else(|| "p2p-remote-pc".to_string());
        cmd.env("SIGNALING_LISTEN_ADDR", format!(":{port}"))
            .env("SIGNALING_ALLOW_INSECURE_WS", "true")
            .env("SIGNALING_ALLOW_PUBLIC_LIST", "true")
            .env(
                "TAILSCALE_ENABLE",
                std::env::var("TAILSCALE_ENABLE").unwrap_or_else(|_| "true".to_string()),
            )
            .env(
                "TAILSCALE_STATE_DIR",
                std::env::var("TAILSCALE_STATE_DIR")
                    .unwrap_or_else(|_| ts_state_dir.to_string_lossy().to_string()),
            )
            .env("TAILSCALE_HOSTNAME", ts_hostname)
            .env(
                "COTURN_STATIC_SECRET",
                std::env::var("COTURN_STATIC_SECRET")
                    .unwrap_or_else(|_| "dev_local_hmac_turn_secret_2026".to_string()),
            )
            .env(
                "STUN_URLS",
                std::env::var("STUN_URLS").unwrap_or_else(|_| {
                    // 国内低延迟 STUN：实测深圳-中山链路 douyucdn 约 10ms、hitv 约 19ms
                    "stun:stun.hitv.com:3478,stun:stun.douyucdn.cn:18000".to_string()
                }),
            )
            .env(
                "TURN_URLS",
                std::env::var("TURN_URLS").unwrap_or_else(|_| {
                    // 信令服务内嵌 pion/turn（监听 0.0.0.0:3478），下发本机局域网地址，
                    // 客户端选择「公网连接」时才能拿到可用的中继候选。
                    match detect_lan_ipv4() {
                        Some(ip) => format!(
                            "turn:{ip}:3478?transport=udp,turn:{ip}:3478?transport=tcp"
                        ),
                        None => "turn:127.0.0.1:3478?transport=udp".to_string(),
                    }
                }),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);

        match cmd.spawn() {
            Ok(c) => Some(c),
            Err(e) => {
                warn!("Failed to spawn signaling-server.exe: {e}");
                None
            }
        }
    } else if let Some(bat_path) = bat_candidates.into_iter().find(|p| p.exists()) {
        info!(path = %bat_path.display(), port, "Auto-starting local start_signaling.bat");
        let mut cmd = Command::new("cmd.exe");
        if let Some(parent) = bat_path.parent() {
            cmd.current_dir(parent);
        }
        cmd.args(["/C", &bat_path.to_string_lossy()])
            .env("SIGNALING_LISTEN_ADDR", format!(":{port}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);

        match cmd.spawn() {
            Ok(c) => Some(c),
            Err(e) => {
                warn!("Failed to spawn start_signaling.bat: {e}");
                None
            }
        }
    } else {
        warn!("auto_start_local_signaling enabled, but neither signaling-server.exe nor start_signaling.bat was found");
        return None;
    }?;

    // Wait briefly (up to 2.5s) for local signaling port to accept connections before connecting WebSocket
    let deadline = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < deadline {
        if is_tcp_port_open(port) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let job_raw = attach_kill_on_close_job(&child);
    Some(LocalSignalingGuard {
        child: Some(child),
        job_raw,
        port,
        launched_by_us: true,
    })
}

fn try_ensure_firewall_rule(port: u16) {
    let rule_name = format!("P2P Remote PC Signaling {port}");
    let check = Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", &format!("name={rule_name}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    if matches!(check, Ok(s) if !s.success()) {
        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "add",
                "rule",
                &format!("name={rule_name}"),
                "dir=in",
                "action=allow",
                "protocol=TCP",
                &format!("localport={port}"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

fn is_tcp_port_open(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    TcpStream::connect_timeout(&addr, Duration::from_millis(120)).is_ok()
}

fn parse_loopback_target(ws_url: &str) -> Option<(bool, u16)> {
    let rest = ws_url
        .strip_prefix("ws://")
        .or_else(|| ws_url.strip_prefix("wss://"))?;
    let host_port = rest.split('/').next()?;
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (h, tail) = bracketed.split_once(']')?;
        let p = tail
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(8443);
        (h, p)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        (h, p_str.parse::<u16>().ok().unwrap_or(8443))
    } else {
        (host_port, 8443)
    };

    let is_loopback = host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || (host, port)
            .to_socket_addrs()
            .ok()
            .and_then(|mut it| it.next())
            .is_some_and(|a| a.ip().is_loopback());

    Some((is_loopback, port))
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct TailscaleStatusDto {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub auth_url: String,
    #[serde(default)]
    pub ip4: String,
    #[serde(default)]
    pub ip6: String,
    #[serde(default)]
    pub hostname: String,
    #[serde(default)]
    pub ws_url: String,
    #[serde(default)]
    pub error: String,
}

pub fn local_signaling_http_port(ws_url: &str) -> u16 {
    parse_loopback_target(ws_url)
        .filter(|(is_loop, _)| *is_loop)
        .map(|(_, port)| port)
        .unwrap_or(8443)
}

pub async fn query_tailscale_status(port: u16) -> Option<TailscaleStatusDto> {
    call_local_tailscale_api(port, "GET", "/tailscale/status").await
}

pub async fn trigger_tailscale_login(port: u16) -> Option<TailscaleStatusDto> {
    call_local_tailscale_api(port, "POST", "/tailscale/login").await
}

pub async fn trigger_tailscale_logout(port: u16) -> Option<TailscaleStatusDto> {
    call_local_tailscale_api(port, "POST", "/tailscale/logout").await
}

async fn call_local_tailscale_api(port: u16, method: &str, path: &str) -> Option<TailscaleStatusDto> {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let mut stream = tokio::time::timeout(
        Duration::from_millis(1200),
        tokio::net::TcpStream::connect(addr),
    )
    .await
    .ok()?
    .ok()?;

    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.ok()?;

    let mut raw = Vec::with_capacity(2048);
    let read_res = tokio::time::timeout(Duration::from_secs(12), stream.read_to_end(&mut raw)).await;
    if read_res.is_err() {
        return None;
    }
    let text = String::from_utf8_lossy(&raw);
    let (_, body) = text.split_once("\r\n\r\n")?;
    serde_json::from_str::<TailscaleStatusDto>(body.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_loopback_ws_urls() {
        assert_eq!(parse_loopback_target("ws://127.0.0.1:8443/ws"), Some((true, 8443)));
        assert_eq!(parse_loopback_target("wss://localhost:9000/ws"), Some((true, 9000)));
        assert_eq!(parse_loopback_target("wss://remote.example.com:8443/ws"), Some((false, 8443)));
    }
}
