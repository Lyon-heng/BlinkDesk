use bytes::{BufMut, BytesMut};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const PROTOCOL_VERSION: u8 = 1;
pub const POINTER_FRAME_MAGIC: u8 = 0x01;
pub const POINTER_FRAME_LEN: usize = 18;
pub const KEY_FRAME_MAGIC: u8 = 0x02;
pub const KEY_FRAME_LEN: usize = 8;
pub const GAMEPAD_FRAME_MAGIC: u8 = 0x03;
pub const GAMEPAD_FRAME_LEN: usize = 16;
pub const CURSOR_FRAME_MAGIC: u8 = 0x04;
pub const CURSOR_FRAME_LEN: usize = 12;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("invalid binary frame length: expected {POINTER_FRAME_LEN}, got {0}")]
    InvalidFrameLen(usize),
    #[error("unknown pointer magic byte: 0x{0:02x}")]
    UnknownMagic(u8),
    #[error("invalid action code: {0}")]
    InvalidAction(u8),
    #[error("invalid button code: {0}")]
    InvalidButton(u8),
}

// ============================================================================
// WebSocket Signaling Envelope & 8 Fixed Message Types (Matches Go Signaling)
// register, query, auth, offer, answer, ice_candidate, heartbeat, disconnect
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalingEnvelope {
    #[serde(rename = "type")]
    pub msg_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    pub ts_ms: i64,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HostCapabilities {
    pub codecs: Vec<String>,
    pub max_fps: u32,
    pub monitors: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_ips: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_resolution: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale_factor: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterRequestPayload {
    pub device_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwd_salt_hex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ed25519_pub_key_b64: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity_fingerprint: Option<String>,
    pub device_name: String,
    pub os: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lan_ips: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale_factor: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codecs: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterResponsePayload {
    pub ok: bool,
    pub device_id: Option<String>,
    pub heartbeat_interval_sec: Option<u32>,
    pub heartbeat_timeout_sec: Option<u32>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HeartbeatPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    pub seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthSessionReadyPayload {
    pub ok: bool,
    pub session_id: String,
    pub session_token: String,
    #[serde(default)]
    pub client_id: String,
    #[serde(default)]
    pub client_name: Option<String>,
    #[serde(default)]
    pub auth_verifying: bool,
    #[serde(default)]
    pub nonce_hex: String,
    #[serde(default)]
    pub client_proof_hex: String,
    #[serde(default)]
    pub session_req_id: String,
    pub ice_servers: Vec<IceServerConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostAuthConfirmPayload {
    pub ok: bool,
    pub session_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_proof_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nonce_hex: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientStatsData {
    pub rtt_ms: u32,
    pub loss_pct: f32,
    #[serde(default)]
    pub decode_fps: f32,
    #[serde(default)]
    pub bitrate_kbps: u32,
    /// 接收端抖动缓冲的平均驻留时间（毫秒）：包到达到送进解码器之间的排队
    #[serde(default)]
    pub jb_delay_ms: u32,
    /// 接收端单帧解码耗时（毫秒）
    #[serde(default)]
    pub decode_ms: u32,
    /// 统计窗口内被丢掉的帧数
    #[serde(default)]
    pub frames_dropped: u32,
    /// RTP 包到达间隔抖动（毫秒，RFC3550 jitter）
    #[serde(default)]
    pub jitter_ms: u32,
    /// 窗口内从抖动缓冲送出交给解码器的帧数
    #[serde(default)]
    pub frames_emitted: u32,
    /// 窗口内成功解码的帧数
    #[serde(default)]
    pub frames_decoded: u32,
    /// jb 目标播放延迟（毫秒）
    #[serde(default)]
    pub jb_target_ms: u32,
    /// jb 当前最小缓冲延迟（毫秒）
    #[serde(default)]
    pub jb_min_ms: u32,
    /// 窗口内 jb 被冲刷次数
    #[serde(default)]
    pub jb_flush: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SdpPayload {
    pub session_token: String,
    pub sdp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IceCandidatePayload {
    pub session_token: String,
    pub candidate: String,
    pub sdp_mid: String,
    pub sdp_m_line_index: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisconnectPayload {
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ============================================================================
// DataChannel("control") Compact 18-Byte Binary Pointer Frame + JSON Controls
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PointerAction {
    Move = 0,
    Down = 1,
    Up = 2,
    Wheel = 3,
    HWheel = 4,
    RelativeMove = 5,
    RelativeDown = 6,
    RelativeUp = 7,
}

impl TryFrom<u8> for PointerAction {
    type Error = ProtocolError;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Move),
            1 => Ok(Self::Down),
            2 => Ok(Self::Up),
            3 => Ok(Self::Wheel),
            4 => Ok(Self::HWheel),
            5 => Ok(Self::RelativeMove),
            6 => Ok(Self::RelativeDown),
            7 => Ok(Self::RelativeUp),
            other => Err(ProtocolError::InvalidAction(other)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MouseButton {
    None = 0,
    Left = 1,
    Right = 2,
    Middle = 3,
    X1 = 4,
    X2 = 5,
}

impl TryFrom<u8> for MouseButton {
    type Error = ProtocolError;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::None),
            1 => Ok(Self::Left),
            2 => Ok(Self::Right),
            3 => Ok(Self::Middle),
            4 => Ok(Self::X1),
            5 => Ok(Self::X2),
            other => Err(ProtocolError::InvalidButton(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PointerFrame {
    pub action: PointerAction,
    pub button: MouseButton,
    pub monitor_index: u8,
    pub norm_x: f32,
    pub norm_y: f32,
    pub wheel_delta: i16,
    pub client_seq: u32,
}

impl PointerFrame {
    pub fn encode(&self) -> [u8; POINTER_FRAME_LEN] {
        let mut buf = BytesMut::with_capacity(POINTER_FRAME_LEN);
        buf.put_u8(POINTER_FRAME_MAGIC);
        buf.put_u8(self.action as u8);
        buf.put_u8(self.button as u8);
        buf.put_u8(self.monitor_index);
        buf.put_f32(self.norm_x);
        buf.put_f32(self.norm_y);
        buf.put_i16(self.wheel_delta);
        buf.put_u32(self.client_seq);
        let mut out = [0u8; POINTER_FRAME_LEN];
        out.copy_from_slice(&buf);
        out
    }

    pub fn decode(raw: &[u8]) -> Result<Self, ProtocolError> {
        if raw.len() != POINTER_FRAME_LEN {
            return Err(ProtocolError::InvalidFrameLen(raw.len()));
        }
        if raw[0] != POINTER_FRAME_MAGIC {
            return Err(ProtocolError::UnknownMagic(raw[0]));
        }
        let action = PointerAction::try_from(raw[1])?;
        let button = MouseButton::try_from(raw[2])?;
        let monitor_index = raw[3];
        let norm_x = f32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]);
        let norm_y = f32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]);
        let wheel_delta = i16::from_be_bytes([raw[12], raw[13]]);
        let client_seq = u32::from_be_bytes([raw[14], raw[15], raw[16], raw[17]]);
        Ok(Self {
            action,
            button,
            monitor_index,
            norm_x,
            norm_y,
            wheel_delta,
            client_seq,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryKeyFrame {
    pub is_down: bool,
    pub is_extended: bool,
    pub modifiers_mask: u8, // bit0=CTRL, bit1=SHIFT, bit2=ALT, bit3=WIN
    pub vk_code: u16,
    pub scan_code: u16,
}

impl BinaryKeyFrame {
    pub fn encode(&self) -> [u8; KEY_FRAME_LEN] {
        let mut buf = BytesMut::with_capacity(KEY_FRAME_LEN);
        buf.put_u8(KEY_FRAME_MAGIC);
        buf.put_u8(u8::from(self.is_down));
        buf.put_u8(u8::from(self.is_extended));
        buf.put_u8(self.modifiers_mask);
        buf.put_u16(self.vk_code);
        buf.put_u16(self.scan_code);
        let mut out = [0u8; KEY_FRAME_LEN];
        out.copy_from_slice(&buf);
        out
    }

    pub fn decode(raw: &[u8]) -> Result<Self, ProtocolError> {
        if raw.len() != KEY_FRAME_LEN {
            return Err(ProtocolError::InvalidFrameLen(raw.len()));
        }
        if raw[0] != KEY_FRAME_MAGIC {
            return Err(ProtocolError::UnknownMagic(raw[0]));
        }
        Ok(Self {
            is_down: raw[1] != 0,
            is_extended: raw[2] != 0,
            modifiers_mask: raw[3],
            vk_code: u16::from_be_bytes([raw[4], raw[5]]),
            scan_code: u16::from_be_bytes([raw[6], raw[7]]),
        })
    }

    pub fn to_key_event_data(&self) -> KeyEventData {
        let mut modifiers = Vec::new();
        if (self.modifiers_mask & 0x01) != 0 {
            modifiers.push("CTRL".to_string());
        }
        if (self.modifiers_mask & 0x02) != 0 {
            modifiers.push("SHIFT".to_string());
        }
        if (self.modifiers_mask & 0x04) != 0 {
            modifiers.push("ALT".to_string());
        }
        if (self.modifiers_mask & 0x08) != 0 {
            modifiers.push("WIN".to_string());
        }
        KeyEventData {
            vk_code: self.vk_code,
            scan_code: self.scan_code,
            is_down: self.is_down,
            is_extended: self.is_extended,
            modifiers,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GamepadFrame {
    pub controller_index: u8,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
    pub seq: u16,
}

impl GamepadFrame {
    pub fn encode(&self) -> [u8; GAMEPAD_FRAME_LEN] {
        let mut buf = BytesMut::with_capacity(GAMEPAD_FRAME_LEN);
        buf.put_u8(GAMEPAD_FRAME_MAGIC);
        buf.put_u8(self.controller_index);
        buf.put_u16(self.buttons);
        buf.put_u8(self.left_trigger);
        buf.put_u8(self.right_trigger);
        buf.put_i16(self.thumb_lx);
        buf.put_i16(self.thumb_ly);
        buf.put_i16(self.thumb_rx);
        buf.put_i16(self.thumb_ry);
        buf.put_u16(self.seq);
        let mut out = [0u8; GAMEPAD_FRAME_LEN];
        out.copy_from_slice(&buf);
        out
    }

    pub fn decode(raw: &[u8]) -> Result<Self, ProtocolError> {
        if raw.len() != GAMEPAD_FRAME_LEN {
            return Err(ProtocolError::InvalidFrameLen(raw.len()));
        }
        if raw[0] != GAMEPAD_FRAME_MAGIC {
            return Err(ProtocolError::UnknownMagic(raw[0]));
        }
        Ok(Self {
            controller_index: raw[1],
            buttons: u16::from_be_bytes([raw[2], raw[3]]),
            left_trigger: raw[4],
            right_trigger: raw[5],
            thumb_lx: i16::from_be_bytes([raw[6], raw[7]]),
            thumb_ly: i16::from_be_bytes([raw[8], raw[9]]),
            thumb_rx: i16::from_be_bytes([raw[10], raw[11]]),
            thumb_ry: i16::from_be_bytes([raw[12], raw[13]]),
            seq: u16::from_be_bytes([raw[14], raw[15]]),
        })
    }
}

/// Host -> Client cursor state update (12 bytes) mirroring PiuLink/Moonlight `monitorHostCursor`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CursorStateFrame {
    pub visible: bool,
    /// 0=Arrow, 1=IBeam, 2=Wait, 3=Cross, 4=UpArrow, 5=SizeNWSE, 6=SizeNESW,
    /// 7=SizeWE, 8=SizeNS, 9=SizeAll, 10=No, 11=Hand
    pub kind: u8,
    pub monitor_index: u8,
    pub norm_x: f32,
    pub norm_y: f32,
}

impl CursorStateFrame {
    pub fn encode(&self) -> [u8; CURSOR_FRAME_LEN] {
        let mut buf = BytesMut::with_capacity(CURSOR_FRAME_LEN);
        buf.put_u8(CURSOR_FRAME_MAGIC);
        buf.put_u8(u8::from(self.visible));
        buf.put_u8(self.kind);
        buf.put_u8(self.monitor_index);
        buf.put_f32(self.norm_x);
        buf.put_f32(self.norm_y);
        let mut out = [0u8; CURSOR_FRAME_LEN];
        out.copy_from_slice(&buf);
        out
    }

    pub fn decode(raw: &[u8]) -> Result<Self, ProtocolError> {
        if raw.len() != CURSOR_FRAME_LEN {
            return Err(ProtocolError::InvalidFrameLen(raw.len()));
        }
        if raw[0] != CURSOR_FRAME_MAGIC {
            return Err(ProtocolError::UnknownMagic(raw[0]));
        }
        Ok(Self {
            visible: raw[1] != 0,
            kind: raw[2],
            monitor_index: raw[3],
            norm_x: f32::from_be_bytes([raw[4], raw[5], raw[6], raw[7]]),
            norm_y: f32::from_be_bytes([raw[8], raw[9], raw[10], raw[11]]),
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", content = "data")]
pub enum ControlCommand {
    #[serde(rename = "display_topology")]
    DisplayTopology(DisplayTopologyData),
    #[serde(rename = "switch_monitor")]
    SwitchMonitor { monitor_index: u8 },
    #[serde(rename = "create_virtual_display")]
    CreateVirtualDisplay {
        width: u32,
        height: u32,
        fps: u32,
        #[serde(default = "default_true_bool")]
        auto_switch: bool,
    },
    #[serde(rename = "remove_virtual_display")]
    RemoveVirtualDisplay { monitor_index: u8 },
    #[serde(rename = "virtual_display_notice")]
    VirtualDisplayNotice { ok: bool, message: String },
    #[serde(rename = "stream_config")]
    StreamConfig(StreamConfigData),
    #[serde(rename = "request_keyframe")]
    RequestKeyframe { reason: String },
    #[serde(rename = "key_event")]
    KeyEvent(KeyEventData),
    #[serde(rename = "text_input")]
    TextInput { text: String },
    #[serde(rename = "shortcut_action")]
    ShortcutAction { preset: String },
    #[serde(rename = "power_action")]
    PowerAction { action: String, force: bool },
    #[serde(rename = "clipboard_sync")]
    ClipboardSync {
        mime: String,
        utf8_text: String,
        hash_sha256: String,
    },
    #[serde(rename = "host_telemetry")]
    HostTelemetry {
        device_id: String,
        lan_ips: Vec<String>,
        resolution: String,
        scale_factor: f32,
        capture_backend: String,
        encoder_backend: String,
    },
    #[serde(rename = "ping_rtt")]
    PingRtt { client_ts_ms: i64 },
    #[serde(rename = "pong_rtt")]
    PongRtt {
        client_ts_ms: i64,
        capture_fps: f32,
        encode_ms: f32,
        encoder_type: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ControlEnvelope {
    pub op: String,
    pub seq: u64,
    pub data: serde_json::Value,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RectI32 {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorDescriptorDto {
    pub index: u8,
    pub name: String,
    pub is_primary: bool,
    #[serde(default)]
    pub is_virtual: bool,
    pub phys_rect: RectI32,
    pub scale_factor: f32,
    pub stream_w: u32,
    pub stream_h: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayTopologyData {
    pub active_monitor: u8,
    pub virtual_rect: RectI32,
    pub monitors: Vec<MonitorDescriptorDto>,
    #[serde(default)]
    pub vdd_installed: bool,
    #[serde(default)]
    pub max_virtual_displays: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StreamConfigData {
    pub max_width: u32,
    pub max_height: u32,
    pub target_fps: u8,
    pub max_bitrate_kbps: u32,
    pub codec_pref: String,
    #[serde(default)]
    pub apply_display_mode: bool,
    /// 可选：显式指定要切换到的被控端物理/虚拟显示器分辨率（与观看串流上限 max_width/max_height 解耦）
    #[serde(default)]
    pub display_width: Option<u32>,
    #[serde(default)]
    pub display_height: Option<u32>,
    /// 可选：恢复被控端显示器在本次远控前的原始分辨率
    #[serde(default)]
    pub restore_display_mode: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyEventData {
    pub vk_code: u16,
    pub scan_code: u16,
    pub is_down: bool,
    pub is_extended: bool,
    #[serde(default)]
    pub modifiers: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_frame_roundtrip() {
        let frame = PointerFrame {
            action: PointerAction::Down,
            button: MouseButton::Left,
            monitor_index: 1,
            norm_x: 0.75,
            norm_y: 0.25,
            wheel_delta: -120,
            client_seq: 42,
        };
        let encoded = frame.encode();
        let decoded = PointerFrame::decode(&encoded).expect("decode should succeed");
        assert_eq!(frame, decoded);
    }

    #[test]
    fn binary_key_frame_matches_android_layout() {
        let bytes = [0x02, 0x01, 0x00, 0x03, 0x00, 0x43, 0x00, 0x2E];
        let kf = BinaryKeyFrame::decode(&bytes).expect("decode key frame");
        assert!(kf.is_down);
        assert!(!kf.is_extended);
        assert_eq!(kf.modifiers_mask, 0x03);
        assert_eq!(kf.vk_code, 0x43);
        assert_eq!(kf.scan_code, 0x2E);
        assert_eq!(kf.encode(), bytes);
        let kev = kf.to_key_event_data();
        assert_eq!(kev.modifiers, vec!["CTRL".to_string(), "SHIFT".to_string()]);
    }

    #[test]
    fn gamepad_frame_roundtrip() {
        let gf = GamepadFrame {
            controller_index: 0,
            buttons: 0x1301,
            left_trigger: 200,
            right_trigger: 128,
            thumb_lx: -16384,
            thumb_ly: 32767,
            thumb_rx: 4096,
            thumb_ry: -32768,
            seq: 99,
        };
        let enc = gf.encode();
        assert_eq!(enc[0], GAMEPAD_FRAME_MAGIC);
        assert_eq!(GamepadFrame::decode(&enc).expect("decode gamepad"), gf);
    }

    #[test]
    fn relative_mouse_frame_preserves_signed_deltas() {
        let rf = PointerFrame {
            action: PointerAction::RelativeMove,
            button: MouseButton::None,
            monitor_index: 0,
            norm_x: -24.5,
            norm_y: 18.25,
            wheel_delta: 0,
            client_seq: 7,
        };
        let enc = rf.encode();
        let dec = PointerFrame::decode(&enc).expect("decode relative");
        assert_eq!(dec, rf);
    }

    #[test]
    fn cursor_state_frame_roundtrip() {
        let cf = CursorStateFrame {
            visible: true,
            kind: 11,
            monitor_index: 1,
            norm_x: 0.375,
            norm_y: 0.625,
        };
        let enc = cf.encode();
        assert_eq!(enc.len(), CURSOR_FRAME_LEN);
        assert_eq!(enc[0], CURSOR_FRAME_MAGIC);
        assert_eq!(CursorStateFrame::decode(&enc).expect("decode cursor"), cf);
    }
}
