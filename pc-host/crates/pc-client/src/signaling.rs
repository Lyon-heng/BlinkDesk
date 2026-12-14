use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use pc_core::auth::{compute_client_proof, derive_verifying_key};
use pc_core::protocol::SignalingEnvelope;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{connect_async, MaybeTlsStream, WebSocketStream};
use uuid::Uuid;

pub type WsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    pub device_id: String,
    pub pair_code: String,
    pub device_name: String,
    pub os: String,
    pub codecs: Vec<String>,
    pub busy: bool,
    pub auth_mode: String,
    pub pwd_salt_hex: String,
    pub challenge_nonce: String,
    pub identity_fingerprint: String,
}

#[derive(Debug, Clone, Default)]
pub struct IceServerCfg {
    pub urls: Vec<String>,
    pub username: Option<String>,
    pub credential: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AuthOutcome {
    pub session_id: String,
    pub session_token: String,
    pub sas_code: String,
    pub identity_fingerprint: String,
    pub ice_servers: Vec<IceServerCfg>,
    pub host_codecs: Vec<String>,
    pub device_name: String,
    pub os: String,
}

pub struct SignalingHandshake {
    ws: WsStream,
    pub session_id: String,
    pub session_token: String,
}

impl SignalingHandshake {
    pub async fn connect(url: &str) -> Result<Self> {
        let (ws, _resp) = connect_async(url)
            .await
            .with_context(|| format!("连接信令服务器失败: {url}"))?;
        Ok(Self {
            ws,
            session_id: String::new(),
            session_token: String::new(),
        })
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    fn envelope(
        msg_type: &str,
        request_id: &str,
        session_id: Option<&str>,
        payload: Value,
    ) -> SignalingEnvelope {
        SignalingEnvelope {
            msg_type: msg_type.to_string(),
            request_id: Some(request_id.to_string()),
            session_id: session_id.map(|s| s.to_string()),
            ts_ms: Self::now_ms(),
            payload,
        }
    }

    async fn send(&mut self, env: &SignalingEnvelope) -> Result<()> {
        let txt = serde_json::to_string(env)?;
        self.ws.send(Message::Text(txt.into())).await?;
        Ok(())
    }

    async fn recv(&mut self) -> Result<SignalingEnvelope> {
        loop {
            let msg = self
                .ws
                .next()
                .await
                .ok_or_else(|| anyhow!("信令连接已关闭"))??;
            match msg {
                Message::Text(txt) => return Ok(serde_json::from_str(&txt)?),
                Message::Ping(_) | Message::Pong(_) | Message::Binary(_) => continue,
                Message::Close(frame) => {
                    bail!("信令连接被关闭: {:?}", frame.map(|f| f.reason.to_string()))
                }
                Message::Frame(_) => continue,
            }
        }
    }

    pub async fn query(&mut self, target: &str) -> Result<Vec<DeviceInfo>> {
        let req_id = Uuid::new_v4().to_string();
        let env = Self::envelope(
            "query",
            &req_id,
            None,
            json!({ "device_id": target.trim() }),
        );
        self.send(&env).await?;
        loop {
            let resp = self.recv().await?;
            match resp.msg_type.as_str() {
                "query" => {
                    let mut out = Vec::new();
                    if let Some(list) = resp.payload.get("devices").and_then(|v| v.as_array()) {
                        for item in list {
                            out.push(DeviceInfo {
                                device_id: str_field(item, "device_id"),
                                pair_code: str_field(item, "pair_code"),
                                device_name: str_field(item, "device_name"),
                                os: str_field(item, "os"),
                                codecs: item
                                    .get("codecs")
                                    .and_then(|v| v.as_array())
                                    .map(|arr| {
                                        arr.iter()
                                            .filter_map(|v| v.as_str().map(str::to_string))
                                            .collect()
                                    })
                                    .unwrap_or_default(),
                                busy: item.get("busy").and_then(|v| v.as_bool()).unwrap_or(false),
                                auth_mode: str_field(item, "auth_mode"),
                                pwd_salt_hex: str_field(item, "pwd_salt_hex"),
                                challenge_nonce: str_field(item, "challenge_nonce"),
                                identity_fingerprint: str_field(item, "identity_fingerprint"),
                            });
                        }
                    }
                    tracing::info!(count = out.len(), target = %target, "信令查询到在线设备");
                    return Ok(out);
                }
                "disconnect" => {
                    bail!("查询设备被拒绝: {}", payload_error(&resp.payload));
                }
                _ => continue,
            }
        }
    }

    pub async fn authenticate(
        &mut self,
        target: &str,
        password: &str,
        client_id: &str,
        client_name: &str,
    ) -> Result<AuthOutcome> {
        let devices = self.query(target).await?;
        let target_input = target.trim();
        let device = devices
            .iter()
            .find(|d| {
                d.device_id == target_input
                    || (!d.pair_code.is_empty() && d.pair_code.eq_ignore_ascii_case(target_input))
            })
            .ok_or_else(|| anyhow!("目标电脑不在线或未注册: {target_input}"))?;

        let req_id = Uuid::new_v4().to_string();
        let zk_mode = device.auth_mode == "zk_argon2id"
            && !device.pwd_salt_hex.is_empty()
            && !device.challenge_nonce.is_empty();

        let mut key_opt = None;
        let nonce_used;
        let payload = if zk_mode {
            let salt: [u8; 16] = hex::decode(device.pwd_salt_hex.trim())
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| anyhow!("服务端下发的密码盐格式无效"))?;
            let key = derive_verifying_key(password, &salt)?;
            let proof = compute_client_proof(&key, &device.challenge_nonce, &device.device_id, &req_id);
            key_opt = Some(key);
            nonce_used = device.challenge_nonce.clone();
            json!({
                "device_id": device.device_id,
                "nonce_hex": nonce_used,
                "client_proof_hex": hex::encode(proof),
                "session_req_id": req_id,
                "client_id": client_id,
                "client_name": client_name,
            })
        } else {
            nonce_used = String::new();
            json!({
                "device_id": device.device_id,
                "password": password,
                "client_id": client_id,
                "client_name": client_name,
            })
        };

        let env = Self::envelope("auth", &req_id, None, payload);
        self.send(&env).await?;

        let resp = loop {
            let env = self.recv().await?;
            match env.msg_type.as_str() {
                "auth" => break env,
                "disconnect" => bail!("鉴权被拒绝: {}", payload_error(&env.payload)),
                _ => continue,
            }
        };

        let ok = resp.payload.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
        if !ok {
            bail!("鉴权失败: {}", payload_error(&resp.payload));
        }
        let session_id = str_field(&resp.payload, "session_id");
        let session_token = str_field(&resp.payload, "session_token");
        if session_id.is_empty() || session_token.is_empty() {
            bail!("鉴权响应缺少 session_id/session_token");
        }

        if let Some(key) = key_opt {
            if !nonce_used.is_empty() {
                let host_proof = str_field(&resp.payload, "host_proof_hex");
                if !verify_host_proof(&key, &nonce_used, client_id, &host_proof) {
                    let _ = self
                        .send(&Self::envelope(
                            "disconnect",
                            &Uuid::new_v4().to_string(),
                            Some(&session_id),
                            json!({ "reason": "HOST_PROOF_INVALID" }),
                        ))
                        .await;
                    bail!("安全校验失败：被控端未通过双向零知识证明");
                }
            }
        }

        let identity_fingerprint = {
            let fp = str_field(&resp.payload, "identity_fingerprint");
            if fp.is_empty() {
                device.identity_fingerprint.clone()
            } else {
                fp
            }
        };
        let sas_code = compute_sas_code(&identity_fingerprint, &session_id);

        let ice_servers = resp
            .payload
            .get("ice_servers")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .map(|s| IceServerCfg {
                        urls: s
                            .get("urls")
                            .and_then(|v| v.as_array())
                            .map(|u| {
                                u.iter()
                                    .filter_map(|x| x.as_str().map(str::to_string))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        username: s
                            .get("username")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                        credential: s
                            .get("credential")
                            .and_then(|v| v.as_str())
                            .map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();

        self.session_id = session_id.clone();
        self.session_token = session_token.clone();

        Ok(AuthOutcome {
            session_id,
            session_token,
            sas_code,
            identity_fingerprint,
            ice_servers,
            host_codecs: device.codecs.clone(),
            device_name: if device.device_name.is_empty() {
                device.device_id.clone()
            } else {
                device.device_name.clone()
            },
            os: device.os.clone(),
        })
    }

    /// Splits the WebSocket into independent read/write tasks.
    pub fn into_channel(self) -> SignalingChannel {
        let (mut sink, mut stream) = self.ws.split();
        let (out_tx, mut out_rx) = mpsc::unbounded_channel::<SignalingEnvelope>();
        tokio::spawn(async move {
            while let Some(env) = out_rx.recv().await {
                if let Ok(txt) = serde_json::to_string(&env) {
                    if sink.send(Message::Text(txt.into())).await.is_err() {
                        break;
                    }
                }
            }
        });
        let (in_tx, in_rx) = mpsc::unbounded_channel::<SignalingEnvelope>();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                if let Message::Text(txt) = msg {
                    if let Ok(env) = serde_json::from_str::<SignalingEnvelope>(&txt) {
                        if in_tx.send(env).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        SignalingChannel {
            incoming: in_rx,
            outgoing: out_tx,
            session_id: self.session_id,
            session_token: self.session_token,
        }
    }
}

pub struct SignalingChannel {
    pub incoming: mpsc::UnboundedReceiver<SignalingEnvelope>,
    pub outgoing: mpsc::UnboundedSender<SignalingEnvelope>,
    pub session_id: String,
    pub session_token: String,
}

impl SignalingChannel {
    pub fn send(&self, msg_type: &str, payload: Value) -> Result<()> {
        let env = SignalingEnvelope {
            msg_type: msg_type.to_string(),
            request_id: Some(Uuid::new_v4().to_string()),
            session_id: Some(self.session_id.clone()),
            ts_ms: now_millis(),
            payload,
        };
        self.outgoing
            .send(env)
            .map_err(|_| anyhow!("信令发送通道已关闭"))?;
        Ok(())
    }
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn str_field(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

fn payload_error(v: &Value) -> String {
    v.get("error")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("reason").and_then(|x| x.as_str()))
        .unwrap_or("未知错误")
        .to_string()
}

fn verify_host_proof(key: &[u8; 32], nonce_hex: &str, client_id: &str, host_proof_hex: &str) -> bool {
    use hmac::{Hmac, Mac};
    type HmacSha256 = Hmac<Sha256>;
    let Ok(mut mac) = <HmacSha256 as Mac>::new_from_slice(key) else {
        return false;
    };
    mac.update(format!("HOST:{nonce_hex}:{client_id}").as_bytes());
    let expected = mac.finalize().into_bytes();
    let provided = hex::decode(host_proof_hex.trim()).unwrap_or_default();
    provided.len() == expected.len() && provided.ct_eq_bytes(&expected)
}

fn compute_sas_code(identity_fingerprint: &str, session_id: &str) -> String {
    if identity_fingerprint.is_empty() || session_id.is_empty() {
        return String::new();
    }
    let digest = Sha256::digest(format!("{identity_fingerprint}:{session_id}").as_bytes());
    let value = ((digest[0] as u32) << 16) | ((digest[1] as u32) << 8) | (digest[2] as u32);
    format!("{:06}", value % 1_000_000)
}

trait CtEqBytes {
    fn ct_eq_bytes(&self, other: &[u8]) -> bool;
}

impl CtEqBytes for Vec<u8> {
    fn ct_eq_bytes(&self, other: &[u8]) -> bool {
        if self.len() != other.len() {
            return false;
        }
        let mut diff = 0u8;
        for (a, b) in self.iter().zip(other.iter()) {
            diff |= a ^ b;
        }
        diff == 0
    }
}
