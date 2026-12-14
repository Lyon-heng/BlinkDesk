use anyhow::Result;
use bytes::Bytes;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_candidate::{RTCIceCandidate, RTCIceCandidateInit};
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::peer_connection_state::RTCPeerConnectionState;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtcp::payload_feedbacks::receiver_estimated_maximum_bitrate::ReceiverEstimatedMaximumBitrate;
use webrtc::rtp_transceiver::rtp_codec::RTPCodecType;
use webrtc::rtp_transceiver::rtp_transceiver_direction::RTCRtpTransceiverDirection;
use webrtc::rtp_transceiver::RTCRtpTransceiverInit;

use crate::signaling::IceServerCfg;

#[derive(Debug, Clone)]
pub struct MediaPacket {
    pub is_video: bool,
    pub payload: Bytes,
    pub marker: bool,
    pub timestamp: u32,
    pub seq: u16,
}

/// 被控端光标状态（compose_cursor=false 时由 host 推送）。
#[derive(Debug, Clone, Copy)]
pub struct RemoteCursor {
    pub visible: bool,
    pub kind: u8,
    pub norm_x: f32,
    pub norm_y: f32,
}

pub struct ClientRtc {
    pub pc: Arc<RTCPeerConnection>,
    pub control: Arc<RTCDataChannel>,
    pub pointer: Arc<RTCDataChannel>,
    pub input: Arc<RTCDataChannel>,
    pub audio_dc: Arc<RTCDataChannel>,
    pub offer_sdp: String,
    pub media_rx: Option<mpsc::UnboundedReceiver<MediaPacket>>,
    pub control_rx: mpsc::UnboundedReceiver<String>,
    pub ice_tx: mpsc::UnboundedReceiver<RTCIceCandidateInit>,
    pub connected: Arc<AtomicBool>,
    /// 远端视频编码格式（如 video/H264），供界面在黑屏时提示。
    pub codec_label: Arc<std::sync::Mutex<String>>,
    /// WebRTC 连接状态中文描述，供黑屏提示。
    pub ice_state: Arc<std::sync::Mutex<String>>,
    /// 被控端光标位置/形状（60Hz 推送）。
    pub cursor_state: Arc<std::sync::Mutex<Option<RemoteCursor>>>,
    pub cursor_seq: Arc<AtomicU64>,
    /// 远端视频轨道 SSRC，用于向对端（尤其是 Android libwebrtc）发送标准 RTCP PLI 请求立即出关键帧。
    pub video_ssrc: Arc<AtomicU32>,
}

pub async fn create(ice_servers: &[IceServerCfg], prefer_h264: bool) -> Result<ClientRtc> {
    let mut me = MediaEngine::default();
    me.register_default_codecs()?;
    if prefer_h264 {
        // 客户端只声明 H264 + Opus 时，被控端会走兼容性最好的 H.264 硬编路径。
        let _ = &mut me;
    }
    // 注册标准 WebRTC 拦截器（TWCC / RTCP Receiver Report / NACK）：
    // 缺少拦截器时接收端不回 RTCP RR 与 TWCC，Android libwebrtc 的带宽估计会永久卡死在 300kbps
    // 起步价，触发 FrameDropper 大量丢帧导致 FPS 极低。
    let mut registry = Registry::new();
    registry = register_default_interceptors(registry, &mut me)?;
    let api = {
        let mut setting_engine = webrtc::api::setting_engine::SettingEngine::default();
        // 排除 TUN / 虚拟网卡。mihomo(Clash) 的 utun8 / vgate0 会提供 172.30/172.31 段地址，
        // ICE 若把 UDP socket 绑到这些地址上，STUN 包能发出（源地址被改写成物理网卡 IP），
        // 但回包找不到绑在 fake-ip 上的 socket，结果是双向有包、ICE 永远停在 Connecting。
        setting_engine.set_interface_filter(Box::new(|name: &str| {
            let low = name.to_ascii_lowercase();
            !(low.contains("utun")
                || low.contains("vgate")
                || low.contains("wintun")
                || low.contains("clash")
                || low.contains("mihomo")
                || low.contains("tailscale")
                || low.contains("vmware")
                || low.contains("vmnet")
                || low.contains("virtualbox")
                || low.contains("vbox")
                || low.contains("wsl")
                || low.contains("hyper-v")
                || low.contains("loopback"))
        }));
        // 过滤链路本地地址（fe80::/10、169.254.0.0/16）、Windows 伪地址 ::100 及 Clash fake-ip(198.18.0.0/15)。
        // 尤其 fe80:: 在 SDP 里不带 scope_id，webrtc-ice 若随机把 fe80:: <-> 2408:: 选为最高优先级 host 对
        // 并发起 USE-CANDIDATE，对端会因 scope_id 不匹配一直拒绝确认，导致 ICE 死锁 30 秒后 Failed。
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
        APIBuilder::new()
            .with_media_engine(me)
            .with_interceptor_registry(registry)
            .with_setting_engine(setting_engine)
            .build()
    };
    let config = RTCConfiguration {
        ice_servers: ice_servers
            .iter()
            .map(|s| RTCIceServer {
                urls: s.urls.clone(),
                username: s.username.clone().unwrap_or_default(),
                credential: s.credential.clone().unwrap_or_default(),
            })
            .collect(),
        ..Default::default()
    };
    let pc = Arc::new(api.new_peer_connection(config).await?);

    let (media_tx, media_rx) = mpsc::unbounded_channel::<MediaPacket>();
    let (control_tx, control_rx) = mpsc::unbounded_channel::<String>();
    let (ice_tx, ice_rx) = mpsc::unbounded_channel::<RTCIceCandidateInit>();
    let connected = Arc::new(AtomicBool::new(false));
    let codec_label = Arc::new(std::sync::Mutex::new(String::new()));
    let ice_state = Arc::new(std::sync::Mutex::new("未连接".to_string()));
    let cursor_state = Arc::new(std::sync::Mutex::new(None::<RemoteCursor>));
    let cursor_seq = Arc::new(AtomicU64::new(0));
    let video_ssrc = Arc::new(AtomicU32::new(0));

    let pc_state = connected.clone();
    let ice_slot = ice_state.clone();
    pc.on_peer_connection_state_change(Box::new(move |state: RTCPeerConnectionState| {
        let pc_state = pc_state.clone();
        let ice_slot = ice_slot.clone();
        Box::pin(async move {
            tracing::info!(?state, "WebRTC 连接状态变化");
            pc_state.store(
                matches!(state, RTCPeerConnectionState::Connected),
                Ordering::Relaxed,
            );
            let label = match state {
                RTCPeerConnectionState::New => "未连接",
                RTCPeerConnectionState::Connecting => "连接中",
                RTCPeerConnectionState::Connected => "已连接",
                RTCPeerConnectionState::Disconnected => "连接中断",
                RTCPeerConnectionState::Failed => "连接失败",
                RTCPeerConnectionState::Closed => "已关闭",
                _ => "",
            };
            *ice_slot.lock().unwrap() = label.to_string();
        })
    }));

    let ice_sender = ice_tx.clone();
    pc.on_ice_candidate(Box::new(move |candidate: Option<RTCIceCandidate>| {
        let tx = ice_sender.clone();
        Box::pin(async move {
            if let Some(cand) = candidate {
                if let Ok(init) = cand.to_json() {
                    let _ = tx.send(init);
                }
            }
        })
    }));

    let video_tx = media_tx.clone();
    let codec_slot = codec_label.clone();
    let ssrc_slot = video_ssrc.clone();
    pc.on_track(Box::new(
        move |track: Arc<webrtc::track::track_remote::TrackRemote>,
              _receiver: Arc<webrtc::rtp_transceiver::rtp_receiver::RTCRtpReceiver>,
              _transceiver: Arc<webrtc::rtp_transceiver::RTCRtpTransceiver>| {
            let tx = video_tx.clone();
            let codec_slot = codec_slot.clone();
            let ssrc_slot = ssrc_slot.clone();
            Box::pin(async move {
                let is_video = track.kind() == RTPCodecType::Video;
                let mime = track.codec().capability.mime_type.clone();
                if is_video {
                    *codec_slot.lock().unwrap() = mime.clone();
                    ssrc_slot.store(track.ssrc(), Ordering::Relaxed);
                }
                tracing::info!(kind = ?track.kind(), codec = ?mime, ssrc = track.ssrc(), "收到远端媒体轨道");
                tokio::spawn(async move {
                    loop {
                        match track.read_rtp().await {
                            Ok((pkt, _)) => {
                                let _ = tx.send(MediaPacket {
                                    is_video,
                                    payload: pkt.payload.clone(),
                                    marker: pkt.header.marker,
                                    timestamp: pkt.header.timestamp,
                                    seq: pkt.header.sequence_number,
                                });
                            }
                            Err(err) => {
                                tracing::debug!("媒体轨道读取结束: {err}");
                                break;
                            }
                        }
                    }
                });
            })
        },
    ));

    // 控制通道：可靠有序，承载 JSON。
    let control = pc
        .create_data_channel(
            "control",
            Some(RTCDataChannelInit {
                ordered: Some(true),
                ..Default::default()
            }),
        )
        .await?;
    let control_rx_tx = control_tx.clone();
    let cursor_slot = cursor_state.clone();
    let cursor_seq_slot = cursor_seq.clone();
    control.on_message(Box::new(move |msg: webrtc::data_channel::data_channel_message::DataChannelMessage| {
        let tx = control_rx_tx.clone();
        let cursor_slot = cursor_slot.clone();
        let cursor_seq_slot = cursor_seq_slot.clone();
        Box::pin(async move {
            if !msg.is_string {
                // 被控端光标状态是 12 字节二进制帧，与 JSON 共用一个控制通道。
                if let Ok(frame) = pc_core::protocol::CursorStateFrame::decode(&msg.data) {
                    *cursor_slot.lock().unwrap() = Some(RemoteCursor {
                        visible: frame.visible,
                        kind: frame.kind,
                        norm_x: frame.norm_x,
                        norm_y: frame.norm_y,
                    });
                    cursor_seq_slot.fetch_add(1, Ordering::Relaxed);
                }
                return;
            }
            if let Ok(text) = String::from_utf8(msg.data.to_vec()) {
                let _ = tx.send(text);
            }
        })
    }));

    // 指针通道：无序、零重传，避免高频鼠标移动被队头阻塞。
    let pointer = pc
        .create_data_channel(
            "pointer",
            Some(RTCDataChannelInit {
                ordered: Some(false),
                max_retransmits: Some(0),
                ..Default::default()
            }),
        )
        .await?;

    // 键盘/点击通道：有序、低重传。
    let input = pc
        .create_data_channel(
            "input",
            Some(RTCDataChannelInit {
                ordered: Some(true),
                max_retransmits: Some(3),
                ..Default::default()
            }),
        )
        .await?;

    // 手机内录音频通道：无序零重传，承接 Android 10+ AudioPlaybackCapture (IMA-ADPCM/PCM16) 实时音频包。
    let audio_dc = pc
        .create_data_channel(
            "audio",
            Some(RTCDataChannelInit {
                ordered: Some(false),
                max_retransmits: Some(0),
                ..Default::default()
            }),
        )
        .await?;
    let audio_dc_tx = media_tx.clone();
    audio_dc.on_message(Box::new(move |msg: webrtc::data_channel::data_channel_message::DataChannelMessage| {
        let tx = audio_dc_tx.clone();
        Box::pin(async move {
            if !msg.is_string && !msg.data.is_empty() {
                let _ = tx.send(MediaPacket {
                    is_video: false,
                    payload: msg.data,
                    marker: true,
                    timestamp: 0,
                    seq: 0,
                });
            }
        })
    }));

    pc.add_transceiver_from_kind(
        RTPCodecType::Video,
        Some(RTCRtpTransceiverInit {
            direction: RTCRtpTransceiverDirection::Recvonly,
            send_encodings: vec![],
        }),
    )
    .await?;
    pc.add_transceiver_from_kind(
        RTPCodecType::Audio,
        Some(RTCRtpTransceiverInit {
            direction: RTCRtpTransceiverDirection::Recvonly,
            send_encodings: vec![],
        }),
    )
    .await?;

    let offer = pc.create_offer(None).await?;
    pc.set_local_description(offer.clone()).await?;

    Ok(ClientRtc {
        pc,
        control,
        pointer,
        input,
        audio_dc,
        offer_sdp: offer.sdp,
        media_rx: Some(media_rx),
        control_rx,
        ice_tx: ice_rx,
        connected,
        codec_label,
        ice_state,
        cursor_state,
        cursor_seq,
        video_ssrc,
    })
}

impl ClientRtc {
    /// 向远端视频发送方发标准 RTCP PLI（Picture Loss Indication），触发 Android libwebrtc / PC 立即输出 IDR 关键帧。
    pub async fn send_pli(&self) -> bool {
        let ssrc = self.video_ssrc.load(Ordering::Relaxed);
        if ssrc == 0 {
            return false;
        }
        let pli = PictureLossIndication {
            sender_ssrc: 0,
            media_ssrc: ssrc,
        };
        match self.pc.write_rtcp(&[Box::new(pli)]).await {
            Ok(_) => {
                tracing::info!(ssrc, "已发送 RTCP PLI 请求远端刷新关键帧");
                true
            }
            Err(err) => {
                tracing::warn!(ssrc, "发送 RTCP PLI 失败: {err}");
                false
            }
        }
    }
    /// 定期向远端（Android libwebrtc 等）发送 REMB 带宽估计，迅速把初始 300kbps 拉升到高码率跑满 60fps。
    pub async fn send_remb(&self, bitrate_bps: f32) {
        let ssrc = self.video_ssrc.load(Ordering::Relaxed);
        if ssrc == 0 {
            return;
        }
        let remb = ReceiverEstimatedMaximumBitrate {
            sender_ssrc: 0,
            bitrate: bitrate_bps,
            ssrcs: vec![ssrc],
        };
        let _ = self.pc.write_rtcp(&[Box::new(remb)]).await;
    }

    pub fn take_media(&mut self) -> Option<mpsc::UnboundedReceiver<MediaPacket>> {
        self.media_rx.take()
    }
    pub async fn apply_answer(&self, sdp: &str) -> Result<()> {
        let answer = RTCSessionDescription::answer(sdp.to_string())?;
        self.pc.set_remote_description(answer).await?;
        Ok(())
    }

    pub async fn add_remote_ice(&self, init: RTCIceCandidateInit) {
        let candidate = init.candidate.clone();
        if let Err(err) = self.pc.add_ice_candidate(init).await {
            // 候选被拒会让对端等不到配对，必须留痕，否则只表现为"一直连接中"。
            tracing::warn!(candidate = %candidate, "添加远端 ICE 候选失败: {err}");
        }
    }

    pub async fn send_control_json(&self, json: String) -> bool {
        // 必须用文本帧：被控端只把 is_string 的控制通道消息解析为 JSON，
        // 二进制帧会被当作指针/键盘帧丢弃。
        self.control.send_text(json).await.is_ok()
    }

    pub async fn send_input_frame(&self, frame: &[u8]) -> bool {
        let channel = if self.input.ready_state() == webrtc::data_channel::data_channel_state::RTCDataChannelState::Open {
            &self.input
        } else {
            &self.control
        };
        channel.send(&Bytes::copy_from_slice(frame)).await.is_ok()
    }

    pub async fn send_pointer_frame(&self, frame: &[u8]) -> bool {
        let channel = if self.pointer.ready_state()
            == webrtc::data_channel::data_channel_state::RTCDataChannelState::Open
        {
            &self.pointer
        } else {
            &self.control
        };
        channel.send(&Bytes::copy_from_slice(frame)).await.is_ok()
    }
}
