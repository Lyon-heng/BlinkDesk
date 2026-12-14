use serde::{Deserialize, Serialize};
use std::fs;
use std::net::UdpSocket;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QualityPreset {
    #[serde(rename = "720p")]
    P720,
    #[serde(rename = "1080p")]
    P1080,
    #[serde(rename = "4k")]
    P4k,
    Native,
}

impl QualityPreset {
    pub fn max_dimensions(self) -> (u32, u32) {
        match self {
            Self::P720 => (1280, 720),
            Self::P1080 => (1920, 1080),
            Self::P4k => (3840, 2160),
            Self::Native => (7680, 4320),
        }
    }
}

fn default_true() -> bool {
    true
}

fn default_vdd_w() -> u32 {
    1920
}

fn default_vdd_h() -> u32 {
    1080
}

fn default_vdd_fps() -> u32 {
    60
}

/// 默认播放延迟：50ms 足以吸收当前链路的抖动（编码耗时波动 ~15ms + 网络抖动 ~10ms），
/// 同时不会让手感明显变钝。
fn default_playout_delay_ms() -> u32 {
    25
}

/// 默认码率硬上限：放宽至 35Mbps 以满足局域网无糊清清晰度，公网由排队延迟拥塞控制实时收敛。
fn default_max_bitrate_cap_kbps() -> u32 {
    35_000
}

/// Windows Agent 持久化配置文件结构（agent.toml）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// 可选固定设备 ID；为空时由本机 MachineGuid/主机名确定性派生
    pub device_id: Option<String>,
    /// 信令服务端 WebSocket 地址（仅主动向外建连，不监听任何公网端口）
    pub signaling_ws_url: String,
    /// 当 signaling_ws_url 指向本机时，启动 pc-agent 是否自动拉起本地信令服务（默认 true）
    #[serde(default = "default_true")]
    pub auto_start_local_signaling: bool,
    /// 可选预设连接密码；为空时每次启动生成 8 位随机临时密码
    pub fixed_password: Option<String>,
    /// 默认画质档位：720p / 1080p / 4k / native
    pub default_quality: QualityPreset,
    /// 编码目标码率上限（kbps）
    pub default_bitrate_kbps: u32,
    /// 采集与编码帧率上限（15 ~ 240）
    pub max_fps: u8,
    /// 优先使用 H.265 硬编（默认 false 以使用兼容性更佳的 GPU H.264 硬编；设为 true 需搭配支持 H.265 接收的客户端）
    pub prefer_nvenc_h265: bool,
    /// 是否启用双向剪贴板文本同步
    pub enable_clipboard_sync: bool,
    /// 是否允许远程执行锁屏/关机/重启指令
    pub allow_power_commands: bool,
    /// 远程会话建立时自动启用虚拟显示器（无头主机或已安装驱动时生效）
    #[serde(default)]
    pub auto_virtual_display: bool,
    /// 虚拟显示器隐私模式（仅虚拟屏输出，物理显示器熄屏/断开）
    #[serde(default)]
    pub virtual_display_privacy_mode: bool,
    /// 虚拟显示器目标分辨率与刷新率
    #[serde(default = "default_vdd_w")]
    pub virtual_display_width: u32,
    #[serde(default = "default_vdd_h")]
    pub virtual_display_height: u32,
    #[serde(default = "default_vdd_fps")]
    pub virtual_display_fps: u32,
    /// 日志目录与级别
    pub log_dir: String,
    pub log_level: String,
    /// 接收端固定播放延迟（毫秒），通过 RTP playout-delay 扩展下发给客户端。
    /// 0 = 极速模式：延迟最低，但编码耗时波动和网络抖动会原样变成画面延迟的上下跳；
    /// 40~80 = 稳定模式：用一点固定延迟换掉"忽快忽慢"，体感更稳。
    #[serde(default = "default_playout_delay_ms")]
    pub playout_delay_ms: u32,
    /// 单次会话允许的最高码率（kbps）。客户端的画质滑块最高可以给到 35Mbps，
    /// 主机如果照单全收，会在一瞬间打爆家宽上行：实测直接丢 94% 的包，
    /// 画面先马赛克（参考链断）再糊（码率被砸到 800）。这里做一道硬闸。
    #[serde(default = "default_max_bitrate_cap_kbps")]
    pub max_bitrate_cap_kbps: u32,
    /// 是否把 Windows 硬件光标直接合成进视频帧。
    /// true  = 画面里自带指针，兼容所有客户端，但指针刷新被帧率锁死，
    ///         且光标移走后低码率下会留下抹不干净的轮廓（即"鼠标残留"）。
    /// false = 画面不含指针，由客户端按指针位置本地绘制（零延迟、无残影，推荐）。
    #[serde(default = "default_true")]
    pub compose_cursor: bool,
    /// 是否响应局域网 UDP 探测（默认开启），便于手机/PC 在同一网段一键发现本机。
    #[serde(default = "default_true")]
    pub lan_discovery_enabled: bool,
    /// 局域网免密直连（默认关闭）。开启后同网段客户端检测到本机即可直接连接，无需输入验证码。
    #[serde(default)]
    pub lan_passwordless: bool,
    /// Agile Capsule 宿主进程通信 Named Pipe 钩子地址
    pub agile_capsule_pipe: String,
    /// B1 自建 UDP 视频通道总开关。
    /// true  = 客户端 probe 后走独立 UDP 通道（绕开 libwebrtc jitter buffer，省 30~45ms）；
    /// false = 永远走 WebRTC，probe 直接回 ok=false，客户端不会切渲染面。
    #[serde(default = "default_true")]
    pub udp_video: bool,
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            device_id: None,
            signaling_ws_url: "ws://127.0.0.1:8443/ws".to_string(),
            auto_start_local_signaling: true,
            fixed_password: None,
            default_quality: QualityPreset::P1080,
            default_bitrate_kbps: 14_000,
            max_fps: 240,
            prefer_nvenc_h265: false,
            enable_clipboard_sync: true,
            allow_power_commands: false,
            auto_virtual_display: false,
            virtual_display_privacy_mode: false,
            virtual_display_width: 1920,
            virtual_display_height: 1080,
            virtual_display_fps: 60,
            log_dir: "logs".to_string(),
            log_level: "info".to_string(),
            playout_delay_ms: default_playout_delay_ms(),
            max_bitrate_cap_kbps: default_max_bitrate_cap_kbps(),
            compose_cursor: true,
            lan_discovery_enabled: true,
            lan_passwordless: false,
            agile_capsule_pipe: r"\\.\pipe\agile_capsule_host_bus".to_string(),
            udp_video: true,
        }
    }
}

impl AgentConfig {
    /// 从指定路径加载 TOML 配置；文件不存在时自动生成默认模板并加载。
    pub fn load_or_create(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            let def = Self::default();
            let text = toml::to_string_pretty(&def)?;
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent)?;
                }
            }
            fs::write(path, text)?;
            return Ok(def);
        }
        let raw = fs::read_to_string(path)?;
        let mut cfg: Self = toml::from_str(&raw)?;
        cfg.max_fps = cfg.max_fps.clamp(15, 240);
        cfg.default_bitrate_kbps = cfg.default_bitrate_kbps.clamp(500, 50_000);

        // Encrypt any legacy plaintext fixed_password in-place using Windows DPAPI
        if let Some(ref pwd) = cfg.fixed_password {
            if pwd.trim().is_empty() {
                cfg.fixed_password = None;
            } else if !pwd.starts_with("dpapi:") {
                if let Ok(enc) = crate::auth::dpapi_protect_string(pwd) {
                    cfg.fixed_password = Some(enc);
                    let _ = cfg.save(path);
                }
            }
        }
        Ok(cfg)
    }

    /// Returns decrypted fixed_password if configured.
    pub fn resolved_fixed_password(&self) -> Option<String> {
        self.fixed_password
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .and_then(|s| crate::auth::dpapi_unprotect_string(s).ok())
            .filter(|s| !s.trim().is_empty())
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string_pretty(self)?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        fs::write(path, text)?;
        Ok(())
    }
}

/// 探测本机首选内网出站 IP（不绑定/不监听任何入站端口）。
pub fn detect_local_lan_ips() -> Vec<String> {
    let mut ips = Vec::new();
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("223.5.5.5:53").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                ips.push(addr.ip().to_string());
            }
        }
    }
    if let Ok(sock6) = UdpSocket::bind("[::]:0") {
        if sock6.connect("[2400:3200::1]:53").is_ok() {
            if let Ok(addr) = sock6.local_addr() {
                ips.push(addr.ip().to_string());
            }
        }
    }
    if ips.is_empty() {
        ips.push("127.0.0.1".to_string());
    }
    ips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_toml_roundtrip_and_clamping() {
        let toml_str = r#"
signaling_ws_url = "wss://sig.example.com/ws"
default_quality = "4k"
default_bitrate_kbps = 25000
max_fps = 120
prefer_nvenc_h265 = true
enable_clipboard_sync = true
allow_power_commands = true
log_dir = "logs"
log_level = "debug"
agile_capsule_pipe = "\\\\.\\pipe\\agile_capsule_host_bus"
"#;
        let cfg: AgentConfig = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.default_quality, QualityPreset::P4k);
        assert_eq!(cfg.default_quality.max_dimensions(), (3840, 2160));
        assert_eq!(cfg.max_fps, 120);
        assert!(cfg.allow_power_commands);
    }
}
