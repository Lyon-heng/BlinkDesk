use crate::h265_payloader::H265Payloader;
use crate::signaling_ws::WsSignalingClient;
use bytes::Bytes;
use pc_core::bridge::RemoteServiceState;
use pc_core::protocol::{
    AuthSessionReadyPayload, BinaryKeyFrame, ClientStatsData, ControlEnvelope, CursorStateFrame,
    GamepadFrame, IceCandidatePayload, KeyEventData, PointerFrame, StreamConfigData,
    GAMEPAD_FRAME_MAGIC, KEY_FRAME_MAGIC, POINTER_FRAME_MAGIC,
};
use pc_encoder::{EncodedPacket, VideoCodec};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex};
use tracing::{info, warn};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_OPUS};
use webrtc::api::setting_engine::SettingEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice::network_type::NetworkType;
use webrtc::ice_transport::ice_candidate::{RTCIceCandidate, RTCIceCandidateInit};
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::policy::ice_transport_policy::RTCIceTransportPolicy;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtp::codecs::h264::H264Payloader;
use webrtc::rtp::codecs::opus::OpusPayloader;
use webrtc::rtp::packetizer::{new_packetizer, Packetizer};
use webrtc::rtp::sequence::new_random_sequencer;
use webrtc::rtp_transceiver::rtp_codec::{
    RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability, RTPCodecType,
};
use webrtc::rtp_transceiver::RTCPFeedback;
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::track::track_local::track_local_static_rtp::TrackLocalStaticRTP;
use webrtc::track::track_local::{TrackLocal, TrackLocalWriter};

const MIME_TYPE_H265: &str = "video/H265";
const H265_PAYLOAD_TYPE: u8 = 120;
const H264_PAYLOAD_TYPE: u8 = 96;
const OPUS_PAYLOAD_TYPE: u8 = 111;
const PLAYOUT_DELAY_URI: &str = "http://www.webrtc.org/experiments/rtp-hdrext/playout-delay";
const RTP_MTU: usize = 1180;

/// 未收到显式码率前的默认整形速率（kbps）
const DEFAULT_PACER_BITRATE_KBPS: u32 = 8000;

/// playout-delay 扩展载荷：12bit min + 12bit max（大端三字节）。
fn playout_delay_range_payload(min_ms: u32, max_ms: u32) -> [u8; 3] {
    let min_d = min_ms.min(4095);
    let max_d = max_ms.max(min_d).min(4095);
    let v = ((min_d << 12) | max_d) & 0x00FF_FFFF;
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

fn playout_delay_payload(units: u32) -> [u8; 3] {
    playout_delay_range_payload(units, units)
}

/// RFC `playout-delay` header extension encodes time in **10 ms** increments (min=0..40950ms).
fn playout_delay_ms_to_units(ms: u32) -> u32 {
    if ms == 0 {
        0
    } else {
        ((ms + 5) / 10).clamp(1, 4095)
    }
}

/// 发送端整形器（virtual-finish-time 令牌桶）。
///
/// 编码器每帧产出的是一整帧的 RTP 包，如果连着写进 socket，会在家庭宽带上行
/// （常见 20~30Mbps）或 4G/5G 上行（10~20Mbps）这类瓶颈链路上打出瞬时几十兆的
/// 突发，一次性填满运营商/路由器缓冲区——这正是公网下画面「越用越拖」的主因：
/// 缓冲区里的排队延迟会一路叠加到 RTT 上，而且会自我维持。
///
/// 这里把每个包摊到它应占的链路时间上，同时允许最多 `PACER_BURST` 的空闲额度
/// 作为合法突发，既不打乱单帧节奏，也不给瓶颈队列续命。
struct Pacer {
    rate_bps: f64,
    bitrate_kbps: u32,
    lan_mode: bool,
    next_free: Instant,
    enabled: bool,
}

/// 允许累积的空闲额度：约等于 1 帧突发量，既不阻塞常规动态帧，也能抑制连续微突发。
const PACER_BURST: Duration = Duration::from_millis(12);
/// 关键帧允许更大的突发额度：IDR 是一次性的、且必须尽快到齐才能解码。
const PACER_KEYFRAME_BURST: Duration = Duration::from_millis(50);
/// 局域网突发额度：本地千兆/Wi-Fi 链路可直接吞吐单帧及 IDR 关键帧，避免 Pacer 人工 sleep 堆积发送队列。
const PACER_LAN_BURST: Duration = Duration::from_millis(80);
const PACER_LAN_KEYFRAME_BURST: Duration = Duration::from_millis(160);
/// 整形积压超过该值说明发送速率已经跟不上编码输出：放弃积压，宁可丢帧也不叠延迟。
const PACER_MAX_BACKLOG: Duration = Duration::from_millis(120);
/// 每个 RTP 包除载荷外的 UDP/IP/RTP 头开销（字节）
const PACKET_OVERHEAD_BYTES: f64 = 40.0;

impl Pacer {
    fn new(bitrate_kbps: u32) -> Self {
        Self {
            rate_bps: Self::rate_for(bitrate_kbps, false),
            bitrate_kbps,
            lan_mode: false,
            next_free: Instant::now(),
            enabled: std::env::var("PCREMOTE_DISABLE_PACER").as_deref() != Ok("1"),
        }
    }

    fn rate_for(bitrate_kbps: u32, lan_mode: bool) -> f64 {
        let mult = if lan_mode { 5.0 } else { 1.5 };
        let max_bps = if lan_mode { 250_000_000.0 } else { 100_000_000.0 };
        (bitrate_kbps as f64 * 1000.0 * mult).clamp(2_500_000.0, max_bps)
    }

    fn set_lan_mode(&mut self, lan_mode: bool) {
        if self.lan_mode != lan_mode {
            self.lan_mode = lan_mode;
            self.rate_bps = Self::rate_for(self.bitrate_kbps, lan_mode);
        }
    }

    fn set_bitrate(&mut self, bitrate_kbps: u32) {
        self.bitrate_kbps = bitrate_kbps;
        let rate = Self::rate_for(bitrate_kbps, self.lan_mode);
        // 只在变化超过 10% 时重设，避免码率小幅抖动反复打乱发包节奏
        if (rate - self.rate_bps).abs() > self.rate_bps * 0.10 {
            self.rate_bps = rate;
        }
    }

    /// 登记一个包的发送额度，返回调用方需要等待的时间。
    fn reserve(&mut self, bits: f64) -> Duration {
        let burst = if self.lan_mode { PACER_LAN_BURST } else { PACER_BURST };
        self.reserve_with_burst(bits, burst)
    }

    /// 关键帧用更宽的突发额度，让它尽快整帧到齐，而不是把延迟摊给后续帧。
    fn reserve_keyframe(&mut self, bits: f64) -> Duration {
        let burst = if self.lan_mode { PACER_LAN_KEYFRAME_BURST } else { PACER_KEYFRAME_BURST };
        self.reserve_with_burst(bits, burst)
    }

    fn reserve_with_burst(&mut self, bits: f64, burst: Duration) -> Duration {
        if !self.enabled {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let floor = now.checked_sub(burst).unwrap_or(now);
        if self.next_free < floor {
            self.next_free = floor;
        }
        let start = self.next_free.max(now);
        let wait = start.saturating_duration_since(now);
        if wait > PACER_MAX_BACKLOG {
            self.next_free = now + Duration::from_secs_f64(bits / self.rate_bps);
            return Duration::ZERO;
        }
        self.next_free = start + Duration::from_secs_f64(bits / self.rate_bps);
        wait
    }
}

#[derive(Debug, Clone)]
pub enum PeerSessionEvent {
    PointerInput(PointerFrame),
    GamepadInput(GamepadFrame),
    GamepadEnable(bool),
    KeyInput(KeyEventData),
    TextInput(String),
    ShortcutPreset(String),
    PowerCommand { action: String, force: bool },
    RemoteClipboard { utf8_text: String, hash_sha256: String },
    PingRtt { client_ts_ms: i64 },
    SwitchMonitor(u8),
    CreateVirtualDisplay { width: u32, height: u32, fps: u32, auto_switch: bool },
    RemoveVirtualDisplay { monitor_index: u8 },
    StreamConfigChanged(StreamConfigData),
    ClientStats(ClientStatsData),
    ForceH264Codec,
    KeyframeRequested,
    /// 控制端询问是否可以用 B1 独立 UDP 视频通道
    UdpVideoProbe,
    /// 控制端上报自己的 UDP 地址，请求服务端先出站打洞（突破有状态 IPv6 防火墙）
    UdpVideoPunch { addr: String, port: u16 },
    UdpVideoOff,
    DataChannelReady,
    DataChannelClosed,
    LinkStateChanged(RemoteServiceState),
    Closed(String),
}

pub type PeerCallbacks = mpsc::Sender<PeerSessionEvent>;

#[derive(Debug, Clone)]
pub enum FastInputEvent {
    Pointer(PointerFrame),
    Key(KeyEventData),
}

pub type FastInputHook = Arc<dyn Fn(FastInputEvent) + Send + Sync>;

pub struct RtcPeerSession {
    pub session_id: String,
    session_token: String,
    pc: Arc<RTCPeerConnection>,
    h265_track: Arc<TrackLocalStaticRTP>,
    h264_track: Arc<TrackLocalStaticRTP>,
    h264_high_track: Arc<TrackLocalStaticRTP>,
    use_h264_high: AtomicBool,
    audio_track: Arc<TrackLocalStaticRTP>,
    h265_packetizer: Mutex<Box<dyn Packetizer + Send + Sync>>,
    h264_packetizer: Mutex<Box<dyn Packetizer + Send + Sync>>,
    audio_packetizer: Mutex<Box<dyn Packetizer + Send + Sync>>,
    playout_delay_ext_id: Mutex<Option<u8>>,
    /// 固定的播放延迟（毫秒），写进 RTP playout-delay 扩展。
    /// 0 = 极速模式（抖动直接透传）；>0 让接收端按固定节拍渲染，把抖动吸收进缓冲，
    /// 玻璃到玻璃的延迟就能稳在一个值上，而不是忽快忽慢。
    playout_delay_ms: AtomicU32,
    is_lan_direct: AtomicBool,
    /// 当前下发的目标码率（kbps），仅用于判断是否需要重设整形速率
    target_bitrate_kbps: AtomicU32,
    pacer: std::sync::Mutex<Pacer>,
    /// RTP 90kHz 时间戳锚点：`(采集时间戳基准 us, 已推进的 tick 数)`。
    ///
    /// 时间基取**采集时刻**而非发送时刻。编码耗时实测 p95 8~21ms，若折进时间戳，
    /// 接收端 jitter 估计器会看到一段链路里并不存在的抖动，把视频 jitter buffer
    /// 目标深度持续顶高（LAN 0 丢包下仍有 174ms 固定基线即此类"伪抖动"的典型症状）。
    /// 采集时间戳与编码输出同源（`frame.timestamp_us`），逐帧差值只反映真实采集节奏。
    video_clock: std::sync::Mutex<Option<(u64, u64)>>,
    /// 采集器时钟（其 `start_instant`）与本地 `Instant` 的对应关系，仅用于估算
    /// 「采集 → 发包」耗时，不参与时间戳计算。
    capture_epoch: std::sync::Mutex<Option<(Instant, u64)>>,
    /// 最近一次「采集 → 发包」耗时（毫秒），周期性打点用。
    pipeline_latency_ms: AtomicU32,
    /// 已发包帧数，用于控制打点频率。
    video_frames_sent: AtomicU64,
    control_dc: Mutex<Option<Arc<RTCDataChannel>>>,
    input_dc: Mutex<Option<Arc<RTCDataChannel>>>,
    signaling: WsSignalingClient,
    prefer_h265: bool,
    events_tx: PeerCallbacks,
    fast_input: std::sync::RwLock<Option<FastInputHook>>,
    video_track_bound: Mutex<bool>,
    audio_track_bound: Mutex<bool>,
}

impl RtcPeerSession {
    pub fn set_fast_input_hook(&self, hook: FastInputHook) {
        if let Ok(mut guard) = self.fast_input.write() {
            *guard = Some(hook);
        }
    }

    pub fn is_lan_direct(&self) -> bool {
        self.is_lan_direct.load(Ordering::Relaxed)
    }

    pub fn set_lan_direct(&self, is_lan: bool) {
        let prev = self.is_lan_direct.swap(is_lan, Ordering::Relaxed);
        if let Ok(mut pacer) = self.pacer.lock() {
            pacer.set_lan_mode(is_lan);
        }
        if prev != is_lan {
            info!(is_lan, "Updated LAN direct link mode for constant latency pacing");
        }
    }
    pub async fn create(
        ready: AuthSessionReadyPayload,
        signaling: WsSignalingClient,
        events_tx: PeerCallbacks,
    ) -> anyhow::Result<Arc<Self>> {
        let prefer_h265 = std::env::var("PCREMOTE_ENABLE_H265").as_deref() == Ok("1")
            && pc_encoder::fallback::probe_h265_hw_available();
        Self::create_with_preference(ready, signaling, events_tx, prefer_h265).await
    }

    pub async fn create_with_preference(
        ready: AuthSessionReadyPayload,
        signaling: WsSignalingClient,
        events_tx: PeerCallbacks,
        prefer_h265: bool,
    ) -> anyhow::Result<Arc<Self>> {
        crate::ensure_rustls_crypto_provider();
        let mut media_engine = MediaEngine::default();
        media_engine.register_default_codecs()?;

        // Register H.265 (HEVC) with standard PLI/FIR/TWCC feedback
        let video_fb = vec![
            RTCPFeedback {
                typ: "goog-remb".to_string(),
                parameter: "".to_string(),
            },
            RTCPFeedback {
                typ: "ccm".to_string(),
                parameter: "fir".to_string(),
            },
            RTCPFeedback {
                typ: "nack".to_string(),
                parameter: "".to_string(),
            },
            RTCPFeedback {
                typ: "nack".to_string(),
                parameter: "pli".to_string(),
            },
        ];
        media_engine.register_codec(
            RTCRtpCodecParameters {
                capability: RTCRtpCodecCapability {
                    mime_type: MIME_TYPE_H265.to_string(),
                    clock_rate: 90000,
                    channels: 0,
                    sdp_fmtp_line: "profile-id=1;tier-flag=0;level-id=120".to_string(),
                    rtcp_feedback: video_fb,
                },
                payload_type: H265_PAYLOAD_TYPE,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)?;

        // Advertise Playout-Delay extension so Android libwebrtc drops smooth buffer to 0ms for instant remote-PC rendering
        let _ = media_engine.register_header_extension(
            RTCRtpHeaderExtensionCapability {
                uri: PLAYOUT_DELAY_URI.to_string(),
            },
            RTPCodecType::Video,
            None,
        );

        // IPv6-first dual-stack network types + fast TURN failover timers
        let mut setting_engine = SettingEngine::default();
        setting_engine.set_network_types(vec![
            NetworkType::Udp6,
            NetworkType::Udp4,
            NetworkType::Tcp6,
            NetworkType::Tcp4,
        ]);
        // 固定 ICE UDP 端口段：IPv6 无 NAT，路由器必须显式放行该端口段才能直连，
        // 若用系统随机 ephemeral 端口则无法在防火墙上开规则。
        setting_engine.set_udp_network(webrtc::ice::udp_network::UDPNetwork::Ephemeral(
            webrtc::ice::udp_network::EphemeralUDP::new(50000, 50100)
                .expect("valid ICE UDP port range"),
        ));
        setting_engine.set_ice_timeouts(
            Some(std::time::Duration::from_secs(10)),
            Some(std::time::Duration::from_secs(20)),
            Some(std::time::Duration::from_secs(2)),
        );
        setting_engine.set_interface_filter(Box::new(|name: &str| {
            let low = name.to_ascii_lowercase();
            !(low.contains("vmware")
                || low.contains("vmnet")
                || low.contains("utun")
                || low.contains("vgate")
                || low.contains("wintun")
                || low.contains("clash")
                || low.contains("mihomo")
                || low.contains("tailscale")
                || low.contains("virtualbox")
                || low.contains("vbox")
                || low.contains("wsl")
                || low.contains("hyper-v")
                || low.contains("loopback"))
        }));
        setting_engine.set_ip_filter(Box::new(|ip: std::net::IpAddr| {
            if ip.is_loopback() {
                return false;
            }
            match ip {
                std::net::IpAddr::V4(v4) => {
                    let oct = v4.octets();
                    if oct[0] == 169 && oct[1] == 254 {
                        return false;
                    }
                    if oct[0] == 198 && (oct[1] == 18 || oct[1] == 19) {
                        return false;
                    }
                    true
                }
                std::net::IpAddr::V6(v6) => {
                    // 跳过 link-local(fe80::/10) 与 Windows 伪地址 ::100，这些无法作为公网候选
                    let seg0 = v6.segments()[0];
                    if (seg0 & 0xffc0) == 0xfe80
                        || v6 == std::net::Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0x0100)
                    {
                        return false;
                    }
                    true
                }
            }
        }));
        setting_engine.set_host_acceptance_min_wait(Some(std::time::Duration::from_millis(100)));
        setting_engine.set_srflx_acceptance_min_wait(Some(std::time::Duration::from_millis(200)));
        setting_engine.set_relay_acceptance_min_wait(Some(std::time::Duration::from_millis(2500)));

        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_setting_engine(setting_engine)
            .build();

        let ice_servers: Vec<RTCIceServer> = ready
            .ice_servers
            .iter()
            .map(|srv| RTCIceServer {
                urls: srv.urls.clone(),
                username: srv.username.clone().unwrap_or_default(),
                credential: srv.credential.clone().unwrap_or_default(),
                ..Default::default()
            })
            .collect();

        let rtc_cfg = RTCConfiguration {
            ice_servers,
            ice_transport_policy: RTCIceTransportPolicy::All,
            ..Default::default()
        };

        let pc = Arc::new(api.new_peer_connection(rtc_cfg).await?);

        let h265_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H265.to_string(),
                clock_rate: 90000,
                ..Default::default()
            },
            "video-hevc".to_string(),
            "remote-pc-stream".to_string(),
        ));

        let h264_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.to_string(),
                clock_rate: 90000,
                sdp_fmtp_line:
                    "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42001f"
                        .to_string(),
                ..Default::default()
            },
            "video-avc".to_string(),
            "remote-pc-stream".to_string(),
        ));

        let h264_high_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.to_string(),
                clock_rate: 90000,
                sdp_fmtp_line:
                    "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=640032"
                        .to_string(),
                ..Default::default()
            },
            "video-avc-high".to_string(),
            "remote-pc-stream".to_string(),
        ));

        let audio_track = Arc::new(TrackLocalStaticRTP::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.to_string(),
                clock_rate: 48000,
                channels: 2,
                sdp_fmtp_line: "minptime=10;useinbandfec=1".to_string(),
                ..Default::default()
            },
            "audio-opus".to_string(),
            "remote-pc-stream".to_string(),
        ));

        let ssrc = rand_ssrc();
        let h265_packetizer = new_packetizer(
            RTP_MTU,
            H265_PAYLOAD_TYPE,
            ssrc,
            Box::new(H265Payloader),
            Box::new(new_random_sequencer()),
            90000,
        )
        .clone_to();
        let h264_packetizer = new_packetizer(
            RTP_MTU,
            H264_PAYLOAD_TYPE,
            ssrc.wrapping_add(1),
            Box::new(H264Payloader::default()),
            Box::new(new_random_sequencer()),
            90000,
        )
        .clone_to();
        let audio_packetizer = new_packetizer(
            RTP_MTU,
            OPUS_PAYLOAD_TYPE,
            ssrc.wrapping_add(2),
            Box::new(OpusPayloader),
            Box::new(new_random_sequencer()),
            48000,
        )
        .clone_to();

        let session = Arc::new(Self {
            session_id: ready.session_id.clone(),
            session_token: ready.session_token.clone(),
            pc: pc.clone(),
            h265_track,
            h264_track,
            h264_high_track,
            use_h264_high: AtomicBool::new(false),
            audio_track,
            h265_packetizer: Mutex::new(h265_packetizer),
            h264_packetizer: Mutex::new(h264_packetizer),
            audio_packetizer: Mutex::new(audio_packetizer),
            playout_delay_ext_id: Mutex::new(None),
            playout_delay_ms: AtomicU32::new(0),
            is_lan_direct: AtomicBool::new(false),
            target_bitrate_kbps: AtomicU32::new(DEFAULT_PACER_BITRATE_KBPS),
            pacer: std::sync::Mutex::new(Pacer::new(DEFAULT_PACER_BITRATE_KBPS)),
            video_clock: std::sync::Mutex::new(None),
            capture_epoch: std::sync::Mutex::new(None),
            pipeline_latency_ms: AtomicU32::new(0),
            video_frames_sent: AtomicU64::new(0),
            control_dc: Mutex::new(None),
            input_dc: Mutex::new(None),
            signaling,
            prefer_h265,
            events_tx: events_tx.clone(),
            fast_input: std::sync::RwLock::new(None),
            video_track_bound: Mutex::new(false),
            audio_track_bound: Mutex::new(false),
        });

        // Trickle ICE outbound
        let sess_ice = session.clone();
        pc.on_ice_candidate(Box::new(move |cand: Option<RTCIceCandidate>| {
            let sess = sess_ice.clone();
            Box::pin(async move {
                if let Some(c) = cand {
                    if let Ok(init) = c.to_json() {
                        let _ = sess
                            .signaling
                            .send_ice_candidate(
                                &sess.session_id,
                                &sess.session_token,
                                init.candidate,
                                init.sdp_mid.unwrap_or_default(),
                                init.sdp_mline_index.unwrap_or(0),
                            )
                            .await;
                    }
                }
            })
        }));

        let ev_state = events_tx.clone();
        let sess_ice_state = session.clone();
        pc.on_ice_connection_state_change(Box::new(move |state: RTCIceConnectionState| {
            let tx = ev_state.clone();
            let sess = sess_ice_state.clone();
            Box::pin(async move {
                info!(?state, "ICE connection state changed");
                match state {
                    RTCIceConnectionState::Connected | RTCIceConnectionState::Completed => {
                        if let Some(pair) = sess
                            .pc
                            .sctp()
                            .transport()
                            .ice_transport()
                            .get_selected_candidate_pair()
                            .await
                        {
                            let pair_str = pair.to_string().to_ascii_lowercase();
                            // 公网 IPv6 直连（双方都是 host）和 WireGuard 隧道（10.7.x.x）也会出现 host <-> host，
                            // 先排除它们避免误把 5G/WG 锁在局域网 6Mbps 下限；若确实是低延迟局域网 IPv6，
                            // 首秒收到 client_stats (rtt <= 8ms) 会立即自动升回 LAN 模式。
                            let is_lan = pair_str
                                .split_once("<->")
                                .is_some_and(|(l, r)| {
                                    l.contains("host")
                                        && r.contains("host")
                                        && !r.contains("10.7.")
                                        && !r.contains("udp6")
                                        && !r.contains("240")
                                        && !r.contains("200")
                                });
                            sess.set_lan_direct(is_lan);
                        }
                        let _ = tx.send(PeerSessionEvent::LinkStateChanged(RemoteServiceState::StreamingP2PStun)).await;
                    }
                    RTCIceConnectionState::Failed => {
                        let _ = tx.send(PeerSessionEvent::Closed(format!("ICE_{state:?}"))).await;
                    }
                    _ => {}
                }
            })
        }));

        // Handle DataChannels created by Android Offer:
        // - "control": reliable & ordered (JSON config, clipboard, telemetry)
        // - "pointer": unordered & zero-retransmit (low-latency mouse moves without HoL blocking)
        // - "input": dedicated ordered low-retransmit channel for physical keyboard & mouse clicks
        let sess_dc = session.clone();
        let ev_dc = events_tx.clone();
        pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
            let sess = sess_dc.clone();
            let tx = ev_dc.clone();
            Box::pin(async move {
                let label = dc.label().to_string();
                info!(%label, "DataChannel received");
                if label == "control" {
                    *sess.control_dc.lock().await = Some(dc.clone());

                    let tx_open = tx.clone();
                    dc.on_open(Box::new(move || {
                        let tx = tx_open.clone();
                        Box::pin(async move {
                            let _ = tx.send(PeerSessionEvent::DataChannelReady).await;
                        })
                    }));

                    let tx_close = tx.clone();
                    dc.on_close(Box::new(move || {
                        let tx = tx_close.clone();
                        Box::pin(async move {
                            let _ = tx.send(PeerSessionEvent::DataChannelClosed).await;
                        })
                    }));

                    let tx_msg = tx.clone();
                    let sess_msg = sess.clone();
                    dc.on_message(Box::new(move |msg: DataChannelMessage| {
                        if dispatch_fast_binary_input(&msg, &sess_msg) {
                            return Box::pin(async {});
                        }
                        let tx = tx_msg.clone();
                        let sess = sess_msg.clone();
                        Box::pin(async move {
                            handle_datachannel_message(msg, &tx, Some(&sess)).await;
                        })
                    }));
                } else if label == "pointer" || label == "input" {
                    if label == "input" {
                        *sess.input_dc.lock().await = Some(dc.clone());
                        // Notify the client that the host bound the dedicated "input" DataChannel so it
                        // can safely switch keyboard/click frames off "control" without black-holing older hosts.
                        let dc_ack = dc.clone();
                        dc.on_open(Box::new(move || {
                            let dc_ack = dc_ack.clone();
                            Box::pin(async move {
                                let _ = dc_ack.send(&Bytes::from_static(b"IN")).await;
                            })
                        }));
                    }
                    let tx_msg = tx.clone();
                    let sess_msg = sess.clone();
                    dc.on_message(Box::new(move |msg: DataChannelMessage| {
                        if dispatch_fast_binary_input(&msg, &sess_msg) {
                            return Box::pin(async {});
                        }
                        let tx = tx_msg.clone();
                        let sess = sess_msg.clone();
                        Box::pin(async move {
                            handle_datachannel_message(msg, &tx, Some(&sess)).await;
                        })
                    }));
                }
            })
        }));

        Ok(session)
    }

    pub async fn handle_remote_offer(&self, sdp: String) -> anyhow::Result<()> {
        self.bind_video_track_for_offer(&sdp).await?;
        self.bind_audio_track_for_offer(&sdp).await?;
        let offer = RTCSessionDescription::offer(sdp.clone())?;
        self.pc.set_remote_description(offer).await?;
        let answer = self.pc.create_answer(None).await?;
        self.pc.set_local_description(answer.clone()).await?;
        if let Some(ext_id) = extract_extmap_id(&answer.sdp, PLAYOUT_DELAY_URI)
            .or_else(|| extract_extmap_id(&sdp, PLAYOUT_DELAY_URI))
        {
            *self.playout_delay_ext_id.lock().await = Some(ext_id);
            info!(playout_delay_ext_id = ext_id, "Negotiated 0ms playout-delay RTP extension");
        }
        self.signaling
            .send_sdp_answer(&self.session_id, &self.session_token, answer.sdp)
            .await?;
        Ok(())
    }

    async fn bind_video_track_for_offer(&self, sdp: &str) -> anyhow::Result<()> {
        if !offer_has_video_media(sdp) {
            return Ok(());
        }
        let mut bound = self.video_track_bound.lock().await;
        if *bound {
            return Ok(());
        }

        let use_h265 = self.prefer_h265 && offer_supports_h265(sdp);
        if !use_h265 && self.prefer_h265 {
            info!("Remote SDP offer lacks H265 support; falling back to H264 track");
            let _ = self.events_tx.try_send(PeerSessionEvent::ForceH264Codec);
        }
        let use_high = !use_h265 && offer_supports_h264_high(sdp);
        self.use_h264_high.store(use_high, Ordering::Relaxed);
        pc_encoder::set_h264_high_allowed(use_high);
        info!(
            use_high,
            use_h265, "协商 H.264 profile（false 表示对端只支持 Baseline）"
        );

        let track: Arc<dyn TrackLocal + Send + Sync> = if use_h265 {
            Arc::clone(&self.h265_track) as Arc<dyn TrackLocal + Send + Sync>
        } else if use_high {
            Arc::clone(&self.h264_high_track) as Arc<dyn TrackLocal + Send + Sync>
        } else {
            Arc::clone(&self.h264_track) as Arc<dyn TrackLocal + Send + Sync>
        };

        let rtp_sender = self.pc.add_track(track).await?;
        *bound = true;
        info!(codec = if use_h265 { "H265" } else { "H264" }, "Bound local video track to PeerConnection");

        // Read typed RTCP feedback (PLI/FIR) from the receiver to trigger IDR frames cleanly.
        let ev_rtcp = self.events_tx.clone();
        tokio::spawn(async move {
            let mut rtcp_buf = vec![0u8; 1500];
            while let Ok((pkts, _)) = rtp_sender.read(&mut rtcp_buf).await {
                for p in pkts {
                    if p.as_any().downcast_ref::<PictureLossIndication>().is_some()
                        || p.as_any().downcast_ref::<FullIntraRequest>().is_some()
                    {
                        let _ = ev_rtcp.try_send(PeerSessionEvent::KeyframeRequested);
                    }
                }
            }
        });

        Ok(())
    }

    async fn bind_audio_track_for_offer(&self, sdp: &str) -> anyhow::Result<()> {
        if !offer_has_audio_media(sdp) {
            return Ok(());
        }
        let mut bound = self.audio_track_bound.lock().await;
        if *bound {
            return Ok(());
        }
        let track = Arc::clone(&self.audio_track) as Arc<dyn TrackLocal + Send + Sync>;
        let _sender = self.pc.add_track(track).await?;
        *bound = true;
        info!("Bound local Opus stereo audio track to PeerConnection");
        Ok(())
    }

    pub async fn add_remote_ice(&self, cand: IceCandidatePayload) -> anyhow::Result<()> {
        self.pc
            .add_ice_candidate(RTCIceCandidateInit {
                candidate: cand.candidate,
                sdp_mid: Some(cand.sdp_mid),
                sdp_mline_index: Some(cand.sdp_m_line_index),
                username_fragment: None,
            })
            .await?;
        Ok(())
    }

    /// 设置固定的播放延迟目标（毫秒）。0 表示极速模式。
    pub fn set_playout_delay_ms(&self, ms: u32) {
        let ms = ms.min(4095);
        if self.playout_delay_ms.swap(ms, Ordering::Relaxed) != ms {
            info!(playout_delay_ms = ms, "playout delay target updated");
        }
    }

    /// 当前播放延迟目标（毫秒）。
    pub fn playout_delay_ms(&self) -> u32 {
        self.playout_delay_ms.load(Ordering::Relaxed)
    }

    /// 对端是否协商到了 H.264 High Profile。编码器据此决定要不要降档到 Baseline。
    pub fn h264_high_negotiated(&self) -> bool {
        self.use_h264_high.load(Ordering::Relaxed)
    }

    /// 下发当前目标码率，整形器据此把 RTP 包摊到链路时间上。
    pub fn set_target_bitrate_kbps(&self, bitrate_kbps: u32) {
        let want = bitrate_kbps.max(500);
        if self
            .target_bitrate_kbps
            .swap(want, Ordering::Relaxed)
            == want
        {
            return;
        }
        if let Ok(mut pacer) = self.pacer.lock() {
            pacer.set_bitrate(want);
        }
    }

    /// 记录「采集 → 发包」耗时并周期性打点。
    ///
    /// 采集时间戳来自采集器自己的 `start_instant`，与本地 `Instant` 不同源，
    /// 所以首帧建立一次映射，之后用本地单调时钟推算采集域当前时间。
    /// 该值含排队等待 + 编码耗时，是判断「编码抖动是否已离开时间戳关键路径」的直接依据。
    fn record_pipeline_latency(&self, capture_pts_us: u64) {
        let now_capture_us = match self.capture_epoch.lock() {
            Ok(mut guard) => match *guard {
                None => {
                    *guard = Some((Instant::now(), capture_pts_us));
                    capture_pts_us
                }
                Some((wall_epoch, pts_epoch)) => {
                    pts_epoch.saturating_add(wall_epoch.elapsed().as_micros() as u64)
                }
            },
            Err(_) => return,
        };
        let latency_ms = now_capture_us.saturating_sub(capture_pts_us) / 1000;
        self.pipeline_latency_ms
            .store(latency_ms.min(u32::MAX as u64) as u32, Ordering::Relaxed);
        let sent = self.video_frames_sent.fetch_add(1, Ordering::Relaxed) + 1;
        // 60fps 下约 5 秒一条，避免刷屏
        if sent % 300 == 0 {
            info!(
                pipeline_ms = latency_ms,
                frames = sent,
                "video capture->send latency"
            );
        }
    }

    /// 编码器输出的一帧：按**采集时刻**推进 90kHz RTP 时间戳，经 Pacer 整形后写入 RTP track。
    pub async fn send_video_packet(&self, pkt: &EncodedPacket, _frame_samples: u32) -> anyhow::Result<()> {
        let playout_ext = *self.playout_delay_ext_id.lock().await;
        let payload = Bytes::copy_from_slice(&pkt.data);

        // 时间基取 pkt.pts_us（采集时刻），不再用发送时刻 Instant::now()。
        // 编码耗时实测 p95 8~21ms，折进时间戳等于向接收端 jitter 估计器注入一段
        // 链路里并不存在的抖动；LAN 0 丢包下仍有 174ms 固定基线即此类"伪抖动"的症状。
        // 采集时间戳与编码输出同源（frame.timestamp_us），逐帧差值只反映真实采集节奏。
        let delta_ticks: u32 = match self.video_clock.lock() {
            Ok(mut guard) => {
                let (epoch_us, prev_ticks, reanchor) = match *guard {
                    None => (pkt.pts_us, 0u64, true),
                    Some((epoch_us, prev_ticks)) if pkt.pts_us >= epoch_us => {
                        (epoch_us, prev_ticks, false)
                    }
                    // 采集时间戳倒流：采集器重建（切换显示器 / DXGI 掉线回落 GDI）会让
                    // start_instant 归零，此时重新锚定，避免 RTP 时间戳回退被接收端当成重排。
                    Some(_) => (pkt.pts_us, 0u64, true),
                };
                let target_ticks =
                    ((pkt.pts_us.saturating_sub(epoch_us) as u128) * 90_000 / 1_000_000) as u64;
                let step = if reanchor {
                    0
                } else {
                    // 下限 1ms：静止屏跳帧后仍保证时间戳严格前进，
                    // 否则同时间戳的连续帧会被接收端判为重复帧丢弃。
                    target_ticks.saturating_sub(prev_ticks).max(90)
                };
                *guard = Some((epoch_us, prev_ticks + step));
                step.min(u32::MAX as u64) as u32
            }
            Err(_) => 1500,
        };

        self.record_pipeline_latency(pkt.pts_us);

        let mut rtp_packets = match pkt.codec {
            VideoCodec::H265 => {
                let mut packetizer = self.h265_packetizer.lock().await;
                if delta_ticks > 0 {
                    packetizer.skip_samples(delta_ticks);
                }
                packetizer.packetize(&payload, 0)?
            }
            VideoCodec::H264 => {
                let mut packetizer = self.h264_packetizer.lock().await;
                if delta_ticks > 0 {
                    packetizer.skip_samples(delta_ticks);
                }
                packetizer.packetize(&payload, 0)?
            }
        };

        if let Some(ext_id) = playout_ext.filter(|id| (1..=14).contains(id)) {
            // WebRTC playout-delay 扩展协议单位为 10ms（并非 1ms），这里换算成 10ms 档位并锁定 min==max：
            // 局域网 20~30ms (units=2..3) 吸收硬编波动与微抖动；公网 40~80ms (units=4..8)；配置 0 时维持 0。
            let configured = self.playout_delay_ms.load(Ordering::Relaxed);
            let target_delay_ms = if configured == 0 {
                0
            } else if self.is_lan_direct.load(Ordering::Relaxed) {
                configured.clamp(20, 30)
            } else {
                configured.clamp(40, 80)
            };
            let ext_bytes = Bytes::copy_from_slice(&playout_delay_payload(playout_delay_ms_to_units(
                target_delay_ms,
            )));
            for rtp_pkt in &mut rtp_packets {
                let _ = rtp_pkt.header.set_extension(ext_id, ext_bytes.clone());
            }
        }

        let track = match pkt.codec {
            VideoCodec::H265 => &self.h265_track,
            VideoCodec::H264 => {
                if self.use_h264_high.load(Ordering::Relaxed) {
                    &self.h264_high_track
                } else {
                    &self.h264_track
                }
            }
        };
        let is_keyframe = pkt.is_keyframe;
        let is_lan = self.is_lan_direct.load(Ordering::Relaxed);
        for rtp_pkt in rtp_packets {
            // 按目标码率整形：公网防止瞬时大包顶满上行；局域网仅在明显超限 (>=2ms) 时微等待，避免定时器唤醒漂移。
            let bits = (rtp_pkt.payload.len() as f64 + PACKET_OVERHEAD_BYTES) * 8.0;
            let wait = match self.pacer.lock() {
                Ok(mut pacer) => {
                    if is_keyframe {
                        pacer.reserve_keyframe(bits)
                    } else {
                        pacer.reserve(bits)
                    }
                }
                Err(_) => Duration::ZERO,
            };
            if wait >= Duration::from_millis(if is_lan { 2 } else { 1 }) {
                tokio::time::sleep(wait).await;
            }
            track.write_rtp(&rtp_pkt).await?;
        }
        Ok(())
    }

    pub async fn send_audio_packet(&self, opus_payload: &[u8], frame_samples: u32) -> anyhow::Result<()> {
        if !*self.audio_track_bound.lock().await || opus_payload.is_empty() {
            return Ok(());
        }
        let payload = Bytes::copy_from_slice(opus_payload);
        let rtp_packets = {
            let mut packetizer = self.audio_packetizer.lock().await;
            packetizer.packetize(&payload, frame_samples)?
        };
        for rtp_pkt in rtp_packets {
            self.audio_track.write_rtp(&rtp_pkt).await?;
        }
        Ok(())
    }

    pub async fn send_control_json<T: serde::Serialize>(&self, op: &str, seq: u64, data: &T) -> anyhow::Result<()> {
        let guard = self.control_dc.lock().await;
        let dc = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("control DataChannel not open yet"))?;
        let env = ControlEnvelope {
            op: op.to_string(),
            seq,
            data: serde_json::to_value(data)?,
        };
        dc.send_text(serde_json::to_string(&env)?).await?;
        Ok(())
    }

    pub async fn send_cursor_state(&self, frame: &CursorStateFrame) -> anyhow::Result<()> {
        let dc = {
            let in_guard = self.input_dc.lock().await;
            if let Some(dc) = in_guard.as_ref() {
                Some(dc.clone())
            } else {
                self.control_dc.lock().await.as_ref().cloned()
            }
        };
        let Some(dc) = dc else {
            return Ok(());
        };
        let payload = Bytes::copy_from_slice(&frame.encode());
        dc.send(&payload).await?;
        Ok(())
    }

    pub async fn close(&self) {
        let _ = self.pc.close().await;
    }
}

fn dispatch_fast_binary_input(msg: &DataChannelMessage, sess: &RtcPeerSession) -> bool {
    if msg.is_string {
        return false;
    }
    let hook = match sess.fast_input.read() {
        Ok(guard) => guard.clone(),
        Err(_) => None,
    };
    let Some(hook) = hook else {
        return false;
    };
    match msg.data.first().copied() {
        Some(POINTER_FRAME_MAGIC) => match PointerFrame::decode(&msg.data) {
            Ok(frame) => {
                hook(FastInputEvent::Pointer(frame));
                true
            }
            Err(err) => {
                warn!("invalid binary pointer frame: {err}");
                true
            }
        },
        Some(KEY_FRAME_MAGIC) => match BinaryKeyFrame::decode(&msg.data) {
            Ok(kf) => {
                hook(FastInputEvent::Key(kf.to_key_event_data()));
                true
            }
            Err(err) => {
                warn!("invalid binary key frame: {err}");
                true
            }
        },
        _ => false,
    }
}

async fn handle_datachannel_message(
    msg: DataChannelMessage,
    tx: &PeerCallbacks,
    sess: Option<&RtcPeerSession>,
) {
    if !msg.is_string {
        match msg.data.first().copied() {
            Some(POINTER_FRAME_MAGIC) => match PointerFrame::decode(&msg.data) {
                Ok(frame) => {
                    let _ = tx.try_send(PeerSessionEvent::PointerInput(frame));
                }
                Err(err) => warn!("invalid binary pointer frame: {err}"),
            },
            Some(KEY_FRAME_MAGIC) => match BinaryKeyFrame::decode(&msg.data) {
                Ok(kf) => {
                    let _ = tx.send(PeerSessionEvent::KeyInput(kf.to_key_event_data())).await;
                }
                Err(err) => warn!("invalid binary key frame: {err}"),
            },
            Some(GAMEPAD_FRAME_MAGIC) => match GamepadFrame::decode(&msg.data) {
                Ok(gf) => {
                    let _ = tx.try_send(PeerSessionEvent::GamepadInput(gf));
                }
                Err(err) => warn!("invalid binary gamepad frame: {err}"),
            },
            _ => {}
        }
        return;
    }

    if let Ok(text) = std::str::from_utf8(&msg.data) {
        if let Ok(env) = serde_json::from_str::<ControlEnvelope>(text) {
            match env.op.as_str() {
                "key_event" => {
                    if let Ok(k) = serde_json::from_value::<KeyEventData>(env.data) {
                        if let Some(hook) = sess.and_then(|s| s.fast_input.read().ok().and_then(|g| g.clone())) {
                            hook(FastInputEvent::Key(k));
                        } else {
                            let _ = tx.send(PeerSessionEvent::KeyInput(k)).await;
                        }
                    }
                }
                "text_input" => {
                    if let Some(txt) = env.data.get("text").and_then(|v| v.as_str()) {
                        let _ = tx.send(PeerSessionEvent::TextInput(txt.to_string())).await;
                    }
                }
                "shortcut_action" => {
                    if let Some(preset) = env.data.get("preset").and_then(|v| v.as_str()) {
                        let _ = tx.send(PeerSessionEvent::ShortcutPreset(preset.to_string())).await;
                    }
                }
                "power_action" => {
                    if let Some(action) = env.data.get("action").and_then(|v| v.as_str()) {
                        let force = env.data.get("force").and_then(|v| v.as_bool()).unwrap_or(false);
                        let _ = tx
                            .send(PeerSessionEvent::PowerCommand {
                                action: action.to_string(),
                                force,
                            })
                            .await;
                    }
                }
                "clipboard_sync" => {
                    if let (Some(txt), Some(hash)) = (
                        env.data.get("utf8_text").and_then(|v| v.as_str()),
                        env.data.get("hash_sha256").and_then(|v| v.as_str()),
                    ) {
                        let _ = tx
                            .send(PeerSessionEvent::RemoteClipboard {
                                utf8_text: txt.to_string(),
                                hash_sha256: hash.to_string(),
                            })
                            .await;
                    }
                }
                "switch_monitor" => {
                    if let Some(idx) = env.data.get("monitor_index").and_then(|v| v.as_u64()) {
                        let _ = tx.send(PeerSessionEvent::SwitchMonitor(idx as u8)).await;
                    }
                }
                "create_virtual_display" => {
                    let width = env.data.get("width").and_then(|v| v.as_u64()).unwrap_or(1920) as u32;
                    let height = env.data.get("height").and_then(|v| v.as_u64()).unwrap_or(1080) as u32;
                    let fps = env.data.get("fps").and_then(|v| v.as_u64()).unwrap_or(60) as u32;
                    let auto_switch = env.data.get("auto_switch").and_then(|v| v.as_bool()).unwrap_or(true);
                    let _ = tx
                        .send(PeerSessionEvent::CreateVirtualDisplay {
                            width,
                            height,
                            fps,
                            auto_switch,
                        })
                        .await;
                }
                "remove_virtual_display" => {
                    if let Some(idx) = env.data.get("monitor_index").and_then(|v| v.as_u64()) {
                        let _ = tx
                            .send(PeerSessionEvent::RemoveVirtualDisplay {
                                monitor_index: idx as u8,
                            })
                            .await;
                    }
                }
                "stream_config" => {
                    if let Ok(cfg) = serde_json::from_value::<StreamConfigData>(env.data) {
                        tracing::info!(?cfg, "收到控制端画面参数请求");
                        let _ = tx.send(PeerSessionEvent::StreamConfigChanged(cfg)).await;
                    } else {
                        tracing::warn!("stream_config 解析失败");
                    }
                }
                "request_keyframe" => {
                    let _ = tx.send(PeerSessionEvent::KeyframeRequested).await;
                }
                "udp_video_probe" => {
                    let _ = tx.send(PeerSessionEvent::UdpVideoProbe).await;
                }
                "udp_video_punch" => {
                    let addr = env
                        .data
                        .get("addr")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .to_string();
                    let port = env.data.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                    if !addr.is_empty() && port > 0 {
                        let _ = tx.send(PeerSessionEvent::UdpVideoPunch { addr, port }).await;
                    }
                }
                "udp_video_off" => {
                    let _ = tx.send(PeerSessionEvent::UdpVideoOff).await;
                }
                "ping_rtt" => {
                    if let Some(ts) = env.data.get("client_ts_ms").and_then(|v| v.as_i64()) {
                        let _ = tx.send(PeerSessionEvent::PingRtt { client_ts_ms: ts }).await;
                    }
                }
                "client_stats" => {
                    if let Ok(stats) = serde_json::from_value::<ClientStatsData>(env.data) {
                        let _ = tx.send(PeerSessionEvent::ClientStats(stats)).await;
                    }
                }
                "gamepad_enable" => {
                    let enabled = env.data.get("enabled").and_then(|v| v.as_bool()).unwrap_or(true);
                    let _ = tx.send(PeerSessionEvent::GamepadEnable(enabled)).await;
                }
                _ => {}
            }
        }
    }
}

fn offer_has_video_media(sdp: &str) -> bool {
    sdp.lines().any(|l| l.trim_start().starts_with("m=video "))
}

fn offer_has_audio_media(sdp: &str) -> bool {
    sdp.lines().any(|l| l.trim_start().starts_with("m=audio "))
}

fn offer_supports_h265(sdp: &str) -> bool {
    sdp.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("a=rtpmap:") && lower.contains("h265/90000")
    })
}

fn offer_supports_h264_high(sdp: &str) -> bool {
    sdp.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        lower.starts_with("a=fmtp:") && lower.contains("profile-level-id=640032")
    })
}

fn extract_extmap_id(sdp: &str, target_uri: &str) -> Option<u8> {
    let target_lower = target_uri.to_ascii_lowercase();
    for line in sdp.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("a=extmap:") else {
            continue;
        };
        let mut parts = rest.split_whitespace();
        let Some(id_token) = parts.next() else {
            continue;
        };
        let Some(uri_token) = parts.next() else {
            continue;
        };
        let id_str = id_token.split('/').next().unwrap_or(id_token);
        if uri_token.eq_ignore_ascii_case(&target_lower) {
            if let Ok(id) = id_str.parse::<u8>() {
                if (1..=14).contains(&id) {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn rand_ssrc() -> u32 {
    let bytes = uuid::Uuid::new_v4().into_bytes();
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signaling_ws::SignalingConfig;
    use pc_core::protocol::HostCapabilities;
    use pc_encoder::{EncoderBackend, VideoCodec};
    use tokio::sync::oneshot;
    use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection;
    use webrtc::rtp_transceiver::RTCRtpTransceiverInit;

    #[test]
    fn detects_video_mline_and_h265_support_from_sdp() {
        let h264_only = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\na=rtpmap:96 H264/90000\r\n";
        let with_h265 = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 98 96\r\na=rtpmap:98 H265/90000\r\na=rtpmap:96 H264/90000\r\n";
        let dc_only = "v=0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n";

        assert!(offer_has_video_media(h264_only));
        assert!(!offer_supports_h265(h264_only));
        assert!(offer_has_video_media(with_h265));
        assert!(offer_supports_h265(with_h265));
        assert!(!offer_has_video_media(dc_only));

        let with_ext = "v=0\r\na=extmap:7 http://www.webrtc.org/experiments/rtp-hdrext/playout-delay\r\n";
        assert_eq!(extract_extmap_id(with_ext, PLAYOUT_DELAY_URI), Some(7));
        assert_eq!(extract_extmap_id(h264_only, PLAYOUT_DELAY_URI), None);

        let with_audio = "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\n";
        assert!(offer_has_audio_media(with_audio));
        assert!(!offer_has_audio_media(h264_only));
    }

    #[tokio::test]
    async fn binds_h264_track_for_recvonly_video_offer_and_delivers_rtp() {
        let (ws, _rx) = WsSignalingClient::connect(SignalingConfig {
            ws_url: "ws://127.0.0.1:1/ws".to_string(),
            device_id: "test-pc".to_string(),
            pair_code: None,
            secret: "secret".to_string(),
            pwd_salt_hex: None,
            ed25519_pub_key_b64: None,
            identity_fingerprint: None,
            device_name: "TEST".to_string(),
            os_version: "Windows".to_string(),
            capabilities: HostCapabilities::default(),
        });

        let ready = AuthSessionReadyPayload {
            ok: true,
            session_id: "sess_vid_1".to_string(),
            client_id: "android_1".to_string(),
            client_name: Some("Android".to_string()),
            session_token: "tok".to_string(),
            auth_verifying: false,
            nonce_hex: String::new(),
            client_proof_hex: String::new(),
            session_req_id: String::new(),
            ice_servers: vec![],
        };

        let (ev_tx, mut ev_rx) = mpsc::channel(16);
        let sess = RtcPeerSession::create_with_preference(ready, ws, ev_tx, true)
            .await
            .unwrap();

        let mut me = MediaEngine::default();
        me.register_default_codecs().unwrap();
        let api = APIBuilder::new().with_media_engine(me).build();
        let client_pc = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await.unwrap());

        let (got_rtp_tx, got_rtp_rx) = oneshot::channel::<usize>();
        let got_rtp_tx = Arc::new(Mutex::new(Some(got_rtp_tx)));
        client_pc.on_track(Box::new(move |track, _, _| {
            let tx_arc = got_rtp_tx.clone();
            Box::pin(async move {
                let mut buf = vec![0u8; 1500];
                if let Ok((pkt, _)) = track.read(&mut buf).await {
                    if let Some(tx) = tx_arc.lock().await.take() {
                        let _ = tx.send(pkt.payload.len());
                    }
                }
            })
        }));

        client_pc
            .add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        let _dc = client_pc.create_data_channel("control", None).await.unwrap();

        let offer = client_pc.create_offer(None).await.unwrap();
        client_pc.set_local_description(offer.clone()).await.unwrap();

        // Bind host track directly via bind_video_track_for_offer + create_answer loopback
        sess.bind_video_track_for_offer(&offer.sdp).await.unwrap();
        sess.pc
            .set_remote_description(RTCSessionDescription::offer(offer.sdp.clone()).unwrap())
            .await
            .unwrap();
        let answer = sess.pc.create_answer(None).await.unwrap();
        assert!(
            answer.sdp.contains("m=video") && answer.sdp.contains("H264/90000"),
            "answer SDP missing negotiated H264 video: {}",
            answer.sdp
        );
        sess.pc.set_local_description(answer.clone()).await.unwrap();
        client_pc.set_remote_description(answer).await.unwrap();

        // Expect ForceH264Codec event since client offer only had default H264/VP8/VP9
        let mut saw_force_h264 = false;
        while let Ok(ev) = ev_rx.try_recv() {
            if matches!(ev, PeerSessionEvent::ForceH264Codec) {
                saw_force_h264 = true;
            }
        }
        assert!(saw_force_h264, "expected ForceH264Codec notification");

        // Localhost ICE exchange via direct gather
        let (pc_c_tx, mut pc_c_rx) = mpsc::channel::<RTCIceCandidateInit>(16);
        let (cl_c_tx, mut cl_c_rx) = mpsc::channel::<RTCIceCandidateInit>(16);
        let sess_pc = sess.pc.clone();
        sess_pc.on_ice_candidate(Box::new(move |c| {
            let tx = pc_c_tx.clone();
            Box::pin(async move {
                if let Some(cand) = c {
                    if let Ok(j) = cand.to_json() {
                        let _ = tx.send(j).await;
                    }
                }
            })
        }));
        client_pc.on_ice_candidate(Box::new(move |c| {
            let tx = cl_c_tx.clone();
            Box::pin(async move {
                if let Some(cand) = c {
                    if let Ok(j) = cand.to_json() {
                        let _ = tx.send(j).await;
                    }
                }
            })
        }));

        // Drive ICE + periodic dummy H.264 NAL packets until client receives RTP payload
        let dummy_h264 = EncodedPacket {
            codec: VideoCodec::H264,
            backend: EncoderBackend::SoftwareH264,
            is_keyframe: true,
            pts_us: 0,
            // SPS + PPS + IDR Annex-B stub
            data: vec![
                0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1E, 0x95, 0xA8, 0x28, 0x0F,
                0x00, 0x00, 0x00, 0x01, 0x68, 0xCE, 0x3C, 0x80,
                0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x21, 0xA0,
            ],
        };

        let sess_send = sess.clone();
        let client_pc_ice = client_pc.clone();
        let send_task = tokio::spawn(async move {
            for _ in 0..30 {
                while let Ok(c) = pc_c_rx.try_recv() {
                    let _ = client_pc_ice.add_ice_candidate(c).await;
                }
                while let Ok(c) = cl_c_rx.try_recv() {
                    let _ = sess_send.pc.add_ice_candidate(c).await;
                }
                let _ = sess_send.send_video_packet(&dummy_h264, 1500).await;
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        });

        let rtp_len = tokio::time::timeout(std::time::Duration::from_secs(5), got_rtp_rx)
            .await
            .expect("timed out waiting for RTP H.264 packet on client")
            .expect("rtp channel dropped");
        assert!(rtp_len > 0);

        send_task.abort();
        let _ = sess.pc.close().await;
        let _ = client_pc.close().await;
    }

    #[tokio::test]
    async fn binds_opus_track_for_recvonly_audio_offer_and_delivers_rtp() {
        let (ws, _rx) = WsSignalingClient::connect(SignalingConfig {
            ws_url: "ws://127.0.0.1:1/ws".to_string(),
            device_id: "test-pc-audio".to_string(),
            pair_code: None,
            secret: "secret".to_string(),
            pwd_salt_hex: None,
            ed25519_pub_key_b64: None,
            identity_fingerprint: None,
            device_name: "TEST".to_string(),
            os_version: "Windows".to_string(),
            capabilities: HostCapabilities::default(),
        });

        let ready = AuthSessionReadyPayload {
            ok: true,
            session_id: "sess_aud_1".to_string(),
            client_id: "android_1".to_string(),
            client_name: Some("Android".to_string()),
            session_token: "tok".to_string(),
            auth_verifying: false,
            nonce_hex: String::new(),
            client_proof_hex: String::new(),
            session_req_id: String::new(),
            ice_servers: vec![],
        };

        let (ev_tx, _ev_rx) = mpsc::channel(16);
        let sess = RtcPeerSession::create_with_preference(ready, ws, ev_tx, false)
            .await
            .unwrap();

        let mut me = MediaEngine::default();
        me.register_default_codecs().unwrap();
        let api = APIBuilder::new().with_media_engine(me).build();
        let client_pc = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await.unwrap());

        let (got_rtp_tx, got_rtp_rx) = oneshot::channel::<usize>();
        let got_rtp_tx = Arc::new(Mutex::new(Some(got_rtp_tx)));
        client_pc.on_track(Box::new(move |track, _, _| {
            let tx_arc = got_rtp_tx.clone();
            Box::pin(async move {
                let mut buf = vec![0u8; 1500];
                if let Ok((pkt, _)) = track.read(&mut buf).await {
                    if let Some(tx) = tx_arc.lock().await.take() {
                        let _ = tx.send(pkt.payload.len());
                    }
                }
            })
        }));

        client_pc
            .add_transceiver_from_kind(
                RTPCodecType::Audio,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await
            .unwrap();
        let _dc = client_pc.create_data_channel("control", None).await.unwrap();

        let offer = client_pc.create_offer(None).await.unwrap();
        client_pc.set_local_description(offer.clone()).await.unwrap();

        sess.bind_audio_track_for_offer(&offer.sdp).await.unwrap();
        sess.pc
            .set_remote_description(RTCSessionDescription::offer(offer.sdp.clone()).unwrap())
            .await
            .unwrap();
        let answer = sess.pc.create_answer(None).await.unwrap();
        assert!(
            answer.sdp.contains("m=audio") && answer.sdp.to_ascii_lowercase().contains("opus/48000"),
            "answer SDP missing negotiated Opus audio: {}",
            answer.sdp
        );
        sess.pc.set_local_description(answer.clone()).await.unwrap();
        client_pc.set_remote_description(answer).await.unwrap();

        let (pc_c_tx, mut pc_c_rx) = mpsc::channel::<RTCIceCandidateInit>(16);
        let (cl_c_tx, mut cl_c_rx) = mpsc::channel::<RTCIceCandidateInit>(16);
        let sess_pc = sess.pc.clone();
        sess_pc.on_ice_candidate(Box::new(move |c| {
            let tx = pc_c_tx.clone();
            Box::pin(async move {
                if let Some(cand) = c {
                    if let Ok(j) = cand.to_json() {
                        let _ = tx.send(j).await;
                    }
                }
            })
        }));
        client_pc.on_ice_candidate(Box::new(move |c| {
            let tx = cl_c_tx.clone();
            Box::pin(async move {
                if let Some(cand) = c {
                    if let Ok(j) = cand.to_json() {
                        let _ = tx.send(j).await;
                    }
                }
            })
        }));

        // Valid Opus DTX/silence TOC stub
        let dummy_opus = [0xF8u8, 0xFF, 0xFE];
        let sess_send = sess.clone();
        let client_pc_ice = client_pc.clone();
        let send_task = tokio::spawn(async move {
            for _ in 0..30 {
                while let Ok(c) = pc_c_rx.try_recv() {
                    let _ = client_pc_ice.add_ice_candidate(c).await;
                }
                while let Ok(c) = cl_c_rx.try_recv() {
                    let _ = sess_send.pc.add_ice_candidate(c).await;
                }
                let _ = sess_send.send_audio_packet(&dummy_opus, 960).await;
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        });

        let rtp_len = tokio::time::timeout(std::time::Duration::from_secs(5), got_rtp_rx)
            .await
            .expect("timed out waiting for RTP Opus packet on client")
            .expect("audio rtp channel dropped");
        assert!(rtp_len > 0);

        send_task.abort();
        let _ = sess.pc.close().await;
        let _ = client_pc.close().await;
    }

    #[test]
    fn playout_delay_payload_encodes_fixed_min_and_max() {
        // 0ms：零缓冲极速模式
        assert_eq!(playout_delay_payload(0), [0x00, 0x00, 0x00]);
        // 50ms：(50<<12)|50 = 0x032032
        assert_eq!(playout_delay_payload(50), [0x03, 0x20, 0x32]);
        // 60ms：(60<<12)|60 = 0x03C03C
        assert_eq!(playout_delay_payload(60), [0x03, 0xC0, 0x3C]);
        // 超过 12bit 上限要饱和，不能溢出到 min 字段
        assert_eq!(playout_delay_payload(9000), [0xFF, 0xFF, 0xFF]);
        // min=0, max=15 范围载荷：(0<<12)|15 = 0x00000F
        assert_eq!(playout_delay_range_payload(0, 15), [0x00, 0x00, 0x0F]);
        // 毫秒转 RFC 10ms 单位：0->0, 20ms->2, 30ms->3, 40ms->4
        assert_eq!(playout_delay_ms_to_units(0), 0);
        assert_eq!(playout_delay_ms_to_units(20), 2);
        assert_eq!(playout_delay_ms_to_units(30), 3);
        assert_eq!(playout_delay_ms_to_units(40), 4);
    }

    #[test]
    fn pacer_smooths_bursts_beyond_burst_credit() {
        // 8 Mbps 目标码率 → 10 Mbps 整形速率；30 个满 MTU 包约 293 kbit，
        // 远超 10ms（约 100 kbit）的突发额度，必须被摊开
        let mut pacer = Pacer::new(8000);
        pacer.enabled = true;
        let mut waited = std::time::Duration::ZERO;
        for _ in 0..30 {
            waited += pacer.reserve((RTP_MTU as f64 + PACKET_OVERHEAD_BYTES) * 8.0);
        }
        assert!(
            waited > std::time::Duration::from_millis(10),
            "整形器未对超额度突发产生等待: {waited:?}"
        );

        // 关闭后完全直通，便于 A/B 对比
        pacer.enabled = false;
        assert_eq!(
            pacer.reserve((RTP_MTU as f64) * 8.0),
            std::time::Duration::ZERO
        );
    }

    #[test]
    fn pacer_drops_backlog_instead_of_growing_latency() {
        // 极低码率下持续冲包：等待时间必须被 PACER_MAX_BACKLOG 截断，
        // 否则整形器自己会变成一条不断变长的延迟队列
        let mut pacer = Pacer::new(1000);
        pacer.enabled = true;
        let mut max_wait = std::time::Duration::ZERO;
        for _ in 0..500 {
            max_wait = max_wait.max(pacer.reserve((RTP_MTU as f64) * 8.0));
        }
        assert!(
            max_wait <= PACER_MAX_BACKLOG,
            "整形积压未被截断: {max_wait:?}"
        );
    }
}
