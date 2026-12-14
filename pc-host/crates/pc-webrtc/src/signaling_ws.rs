use futures_util::{SinkExt, StreamExt};
use pc_core::protocol::{
    AuthSessionReadyPayload, DisconnectPayload, HeartbeatPayload, HostAuthConfirmPayload,
    HostCapabilities, IceCandidatePayload, RegisterRequestPayload, RegisterResponsePayload,
    SdpPayload, SignalingEnvelope,
};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};
use tracing::{info, warn};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct SignalingConfig {
    pub ws_url: String,
    pub device_id: String,
    pub pair_code: Option<String>,
    /// Optional legacy fallback secret; leave empty when `pwd_salt_hex` (ZK mode) is set.
    pub secret: String,
    pub pwd_salt_hex: Option<String>,
    pub ed25519_pub_key_b64: Option<String>,
    pub identity_fingerprint: Option<String>,
    pub device_name: String,
    pub os_version: String,
    pub capabilities: HostCapabilities,
}

#[derive(Debug, Clone)]
pub enum SignalingEvent {
    Registered {
        device_id: String,
        heartbeat_interval_sec: u32,
    },
    SessionReady(AuthSessionReadyPayload),
    RemoteSdpOffer {
        session_id: String,
        sdp: String,
    },
    RemoteIceCandidate {
        session_id: String,
        candidate: IceCandidatePayload,
    },
    SessionClosed {
        session_id: String,
        reason: String,
    },
    Disconnected,
}

enum ClientCmd {
    Outbound(SignalingEnvelope),
    UpdateCredentials {
        secret: String,
        pwd_salt_hex: Option<String>,
    },
    ReconnectUrl(String),
}

#[derive(Clone)]
pub struct WsSignalingClient {
    cmd_tx: mpsc::Sender<ClientCmd>,
}

impl WsSignalingClient {
    pub fn connect(mut cfg: SignalingConfig) -> (Self, mpsc::Receiver<SignalingEvent>) {
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<ClientCmd>(128);
        let (ev_tx, ev_rx) = mpsc::channel::<SignalingEvent>(128);

        tokio::spawn(async move {
            let mut backoff_sec = 1u64;
            loop {
                info!(url = %cfg.ws_url, "connecting to signaling server");
                match connect_async(&cfg.ws_url).await {
                    Ok((ws_stream, _)) => {
                        backoff_sec = 1;
                        let (mut sink, mut stream) = ws_stream.split();

                        let reg_env = build_register_envelope(&cfg);
                        if let Ok(txt) = serde_json::to_string(&reg_env) {
                            let _ = sink.send(Message::Text(txt.into())).await;
                        }

                        let mut hb_tick = tokio::time::interval(Duration::from_secs(15));
                        let mut hb_seq: u64 = 0;

                        loop {
                            tokio::select! {
                                _ = hb_tick.tick() => {
                                    hb_seq += 1;
                                    let ping = make_envelope("heartbeat", None, &HeartbeatPayload {
                                        device_id: Some(cfg.device_id.clone()),
                                        seq: hb_seq,
                                    });
                                    if let Ok(txt) = serde_json::to_string(&ping) {
                                        if sink.send(Message::Text(txt.into())).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                                Some(cmd) = cmd_rx.recv() => {
                                    match cmd {
                                        ClientCmd::Outbound(env) => {
                                            if let Ok(txt) = serde_json::to_string(&env) {
                                                if sink.send(Message::Text(txt.into())).await.is_err() {
                                                    break;
                                                }
                                            }
                                        }
                                        ClientCmd::UpdateCredentials { secret, pwd_salt_hex } => {
                                            cfg.secret = secret;
                                            if pwd_salt_hex.is_some() {
                                                cfg.pwd_salt_hex = pwd_salt_hex;
                                            }
                                            let reg = build_register_envelope(&cfg);
                                            if let Ok(txt) = serde_json::to_string(&reg) {
                                                if sink.send(Message::Text(txt.into())).await.is_err() {
                                                    break;
                                                }
                                            }
                                        }
                                        ClientCmd::ReconnectUrl(new_url) => {
                                            cfg.ws_url = new_url;
                                            backoff_sec = 1;
                                            break;
                                        }
                                    }
                                }
                                incoming = stream.next() => {
                                    match incoming {
                                        Some(Ok(Message::Text(txt))) => {
                                            if let Ok(env) = serde_json::from_str::<SignalingEnvelope>(&txt) {
                                                dispatch_signaling_env(env, &ev_tx).await;
                                            }
                                        }
                                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                                        _ => {}
                                    }
                                }
                            }
                        }
                        let _ = ev_tx.send(SignalingEvent::Disconnected).await;
                    }
                    Err(err) => {
                        warn!("signaling connect failed: {err}; retrying in {backoff_sec}s");
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            match cmd {
                                ClientCmd::UpdateCredentials { secret, pwd_salt_hex } => {
                                    cfg.secret = secret;
                                    if pwd_salt_hex.is_some() {
                                        cfg.pwd_salt_hex = pwd_salt_hex;
                                    }
                                }
                                ClientCmd::ReconnectUrl(u) => {
                                    cfg.ws_url = u;
                                    backoff_sec = 1;
                                }
                                ClientCmd::Outbound(_) => {}
                            }
                        }
                    }
                }
                tokio::time::sleep(Duration::from_secs(backoff_sec)).await;
                backoff_sec = (backoff_sec * 2).min(30);
            }
        });

        (Self { cmd_tx }, ev_rx)
    }

    pub async fn update_secret_and_reregister(&self, new_secret: String) -> anyhow::Result<()> {
        self.cmd_tx
            .send(ClientCmd::UpdateCredentials {
                secret: new_secret,
                pwd_salt_hex: None,
            })
            .await
            .map_err(|_| anyhow::anyhow!("signaling command channel closed"))
    }

    pub async fn update_zk_salt_and_reregister(&self, new_salt_hex: String) -> anyhow::Result<()> {
        self.cmd_tx
            .send(ClientCmd::UpdateCredentials {
                secret: String::new(),
                pwd_salt_hex: Some(new_salt_hex),
            })
            .await
            .map_err(|_| anyhow::anyhow!("signaling command channel closed"))
    }

    pub async fn send_host_auth_confirm(
        &self,
        session_id: &str,
        ok: bool,
        host_proof_hex: Option<String>,
        nonce_hex: Option<String>,
        error: Option<String>,
    ) -> anyhow::Result<()> {
        self.send(
            "auth",
            Some(session_id.to_string()),
            &HostAuthConfirmPayload {
                ok,
                session_id: session_id.to_string(),
                host_proof_hex,
                nonce_hex,
                error,
            },
        )
        .await
    }

    pub async fn reconnect_to_url(&self, new_ws_url: String) -> anyhow::Result<()> {
        self.cmd_tx
            .send(ClientCmd::ReconnectUrl(new_ws_url))
            .await
            .map_err(|_| anyhow::anyhow!("signaling command channel closed"))
    }

    pub async fn send_sdp_answer(
        &self,
        session_id: &str,
        session_token: &str,
        sdp: String,
    ) -> anyhow::Result<()> {
        self.send(
            "answer",
            Some(session_id.to_string()),
            &SdpPayload {
                session_token: session_token.to_string(),
                sdp,
            },
        )
        .await
    }

    pub async fn send_ice_candidate(
        &self,
        session_id: &str,
        session_token: &str,
        candidate: String,
        sdp_mid: String,
        sdp_m_line_index: u16,
    ) -> anyhow::Result<()> {
        self.send(
            "ice_candidate",
            Some(session_id.to_string()),
            &IceCandidatePayload {
                session_token: session_token.to_string(),
                candidate,
                sdp_mid,
                sdp_m_line_index,
            },
        )
        .await
    }

    async fn send<T: serde::Serialize>(
        &self,
        msg_type: &str,
        session_id: Option<String>,
        payload: &T,
    ) -> anyhow::Result<()> {
        let env = make_envelope(msg_type, session_id, payload);
        self.cmd_tx
            .send(ClientCmd::Outbound(env))
            .await
            .map_err(|_| anyhow::anyhow!("signaling outbound channel closed"))
    }
}

fn build_register_envelope(cfg: &SignalingConfig) -> SignalingEnvelope {
    let secret_opt = if cfg.pwd_salt_hex.is_some() || cfg.secret.is_empty() {
        None
    } else {
        Some(cfg.secret.clone())
    };
    make_envelope(
        "register",
        None,
        &RegisterRequestPayload {
            device_id: cfg.device_id.clone(),
            pair_code: cfg.pair_code.clone(),
            secret: secret_opt,
            pwd_salt_hex: cfg.pwd_salt_hex.clone(),
            ed25519_pub_key_b64: cfg.ed25519_pub_key_b64.clone(),
            identity_fingerprint: cfg.identity_fingerprint.clone(),
            device_name: cfg.device_name.clone(),
            os: cfg.os_version.clone(),
            lan_ips: cfg.capabilities.lan_ips.clone(),
            resolution: cfg.capabilities.primary_resolution.clone(),
            scale_factor: cfg.capabilities.scale_factor,
            codecs: cfg.capabilities.codecs.clone(),
        },
    )
}

fn make_envelope<T: serde::Serialize>(
    msg_type: &str,
    session_id: Option<String>,
    payload: &T,
) -> SignalingEnvelope {
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    SignalingEnvelope {
        msg_type: msg_type.to_string(),
        request_id: Some(Uuid::new_v4().to_string()),
        session_id,
        ts_ms,
        payload: serde_json::to_value(payload).unwrap_or(serde_json::Value::Null),
    }
}

async fn dispatch_signaling_env(env: SignalingEnvelope, tx: &mpsc::Sender<SignalingEvent>) {
    match env.msg_type.as_str() {
        "register" => {
            if let Ok(ack) = serde_json::from_value::<RegisterResponsePayload>(env.payload) {
                if ack.ok {
                    let _ = tx
                        .send(SignalingEvent::Registered {
                            device_id: ack.device_id.unwrap_or_default(),
                            heartbeat_interval_sec: ack.heartbeat_interval_sec.unwrap_or(15),
                        })
                        .await;
                }
            }
        }
        "auth" => {
            if let Ok(ready) = serde_json::from_value::<AuthSessionReadyPayload>(env.payload) {
                if ready.ok {
                    let _ = tx.send(SignalingEvent::SessionReady(ready)).await;
                }
            }
        }
        "offer" => {
            if let Ok(sdp) = serde_json::from_value::<SdpPayload>(env.payload) {
                let _ = tx
                    .send(SignalingEvent::RemoteSdpOffer {
                        session_id: env.session_id.unwrap_or_default(),
                        sdp: sdp.sdp,
                    })
                    .await;
            }
        }
        "ice_candidate" => {
            if let Ok(cand) = serde_json::from_value::<IceCandidatePayload>(env.payload) {
                let _ = tx
                    .send(SignalingEvent::RemoteIceCandidate {
                        session_id: env.session_id.unwrap_or_default(),
                        candidate: cand,
                    })
                    .await;
            }
        }
        "disconnect" => {
            let sid = env.session_id.unwrap_or_default();
            let reason = serde_json::from_value::<DisconnectPayload>(env.payload)
                .map(|d| d.reason)
                .unwrap_or_else(|_| "DISCONNECT".to_string());
            let _ = tx
                .send(SignalingEvent::SessionClosed {
                    session_id: sid,
                    reason,
                })
                .await;
        }
        _ => {}
    }
}
