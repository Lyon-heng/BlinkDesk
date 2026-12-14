//! B1：局域网独立 UDP 视频通道。
//!
//! 目标：把视频从 WebRTC 的 jitter buffer 里拿出来。libwebrtc 的到达间隔估计器
//! 会把缓冲深度抬到 50~70ms，SDK 层只剩 playout-delay 一个旋钮（实测只降 8%）。
//! 这里改成自己发：固定码率、固定重组窗口、XOR FEC 补救，局域网不做拥塞控制。
//!
//! 协商流程（全部走已有的 control DataChannel，不新增信令）：
//!   客户端 -> `udp_video_probe`
//!   被控端 -> `udp_video_offer { ok, port, token }`
//!   客户端 -> UDP HELLO(token) 到 host:port，打穿 NAT/防火墙状态
//!   被控端记录源地址，此后只往该地址推流
//!   客户端每 500ms 发 PING 续约，3s 不来就停发（回退 WebRTC 由客户端决定）
//!
//! 包头 32 字节，小端：
//!   [0..4]   magic "ACV1"
//!   [4]      type
//!   [5]      flags      bit0 = keyframe
//!   [6..8]   slice_idx
//!   [8..10]  slice_cnt
//!   [10..12] payload_len
//!   [12..16] frame_id
//!   [16..20] seq
//!   [20..28] pts_us
//!   [28..32] total_len  该帧编码数据总长（用于恢复最后一片）

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use pc_encoder::EncodedPacket;
use tokio::net::UdpSocket;
use tracing::{debug, info, warn};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::Aes256Gcm;
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

use crate::session::CaptureControl;

type HmacSha256 = Hmac<Sha256>;

/// token → AES-256-GCM 密钥。双方只要 token 一致，密钥就一致，不需要额外协商。
fn derive_cipher(token: &[u8; 8]) -> Aes256Gcm {
    let hk = Hkdf::<Sha256>::new(Some(b"ACV1-udp-video"), token);
    let mut key = [0u8; 32];
    hk.expand(b"aes-256-gcm", &mut key)
        .expect("32 bytes is a valid HKDF output length");
    Aes256Gcm::new_from_slice(&key).expect("AES-256 key is 32 bytes")
}

/// token → 控制面 HMAC-SHA256 密钥（用于 PING / PONG / IDR_REQ / BYE / HELLO_ACK 鉴权）。
fn derive_ctrl_key(token: &[u8; 8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(b"ACV1-udp-video"), token);
    let mut key = [0u8; 32];
    hk.expand(b"hmac-sha256-ctrl", &mut key)
        .expect("32 bytes is a valid HKDF output length");
    key
}

pub const MAGIC: [u8; 4] = *b"ACV1";
pub const HEADER_LEN: usize = 32;
/// 控制包末尾截断的 HMAC-SHA256 标签长度（128 bit）。
pub const CTRL_MAC_LEN: usize = 16;
/// 单片明文上限：1200 安全 MTU − 32 头 − 16 GCM tag。
pub const PLAIN_MAX: usize = 1152;
/// 单片密文上限（= 明文 + GCM tag），加头正好 1200。
pub const PAYLOAD_MAX: usize = PLAIN_MAX + 16;
/// 数据面加密方向位：客户端→服务端为 0，服务端→客户端为 1。
pub const DIR_UP: u8 = 0;
pub const DIR_DOWN: u8 = 1;

pub const T_DATA: u8 = 1;
pub const T_PARITY: u8 = 2;
pub const T_HELLO: u8 = 3;
pub const T_HELLO_ACK: u8 = 4;
pub const T_PING: u8 = 5;
pub const T_PONG: u8 = 6;
pub const T_IDR_REQ: u8 = 7;
pub const T_BYE: u8 = 8;

pub const FLAG_KEYFRAME: u8 = 0x01;
/// 控制包携带 16 字节 HMAC-SHA256 鉴权标签（位于 header + payload 之后）。
pub const FLAG_AUTH: u8 = 0x02;

/// 服务端墙钟（epoch 微秒）。仅用于延迟测量，不参与任何调度。
fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// 超过这个时间没收到 PING 就认为对端走了。
/// 与客户端 3s PONG 看门狗错峰（服务端 6s > 客户端 3s），避免弱网抖动时两端在 3s 边界同时互相判死。
const PEER_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone, Copy)]
pub struct Header {
    pub typ: u8,
    pub flags: u8,
    pub slice_idx: u16,
    pub slice_cnt: u16,
    pub payload_len: u16,
    pub frame_id: u32,
    pub seq: u32,
    pub pts_us: u64,
    pub total_len: u32,
}

impl Default for Header {
    fn default() -> Self {
        Self {
            typ: 0,
            flags: 0,
            slice_idx: 0,
            slice_cnt: 0,
            payload_len: 0,
            frame_id: 0,
            seq: 0,
            pts_us: 0,
            total_len: 0,
        }
    }
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut b = [0u8; HEADER_LEN];
        b[0..4].copy_from_slice(&MAGIC);
        b[4] = self.typ;
        b[5] = self.flags;
        b[6..8].copy_from_slice(&self.slice_idx.to_le_bytes());
        b[8..10].copy_from_slice(&self.slice_cnt.to_le_bytes());
        b[10..12].copy_from_slice(&self.payload_len.to_le_bytes());
        b[12..16].copy_from_slice(&self.frame_id.to_le_bytes());
        b[16..20].copy_from_slice(&self.seq.to_le_bytes());
        b[20..28].copy_from_slice(&self.pts_us.to_le_bytes());
        b[28..32].copy_from_slice(&self.total_len.to_le_bytes());
        b
    }

    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < HEADER_LEN || buf[0..4] != MAGIC {
            return None;
        }
        Some(Self {
            typ: buf[4],
            flags: buf[5],
            slice_idx: u16::from_le_bytes([buf[6], buf[7]]),
            slice_cnt: u16::from_le_bytes([buf[8], buf[9]]),
            payload_len: u16::from_le_bytes([buf[10], buf[11]]),
            frame_id: u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]),
            seq: u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]),
            pts_us: u64::from_le_bytes([
                buf[20], buf[21], buf[22], buf[23], buf[24], buf[25], buf[26], buf[27],
            ]),
            total_len: u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]),
        })
    }
}

struct Inner {
    peer: Option<SocketAddr>,
    last_rx: Instant,
    frames_sent: u64,
    bytes_sent: u64,
    blocked: u64,
}

pub struct UdpVideoServer {
    socket: Arc<UdpSocket>,
    inner: Mutex<Inner>,
    frame_id: AtomicU32,
    seq: AtomicU32,
    token: [u8; 8],
    /// 数据面 AES-256-GCM：密钥由 token 经 HKDF-SHA256 派生，握手后双方一致。
    cipher: Aes256Gcm,
    /// 控制面 HMAC-SHA256 密钥：防止未授权伪造 PING / IDR_REQ / BYE。
    ctrl_key: [u8; 32],
    /// IPv6 socket（可选）。Windows 上不能靠 `[::]` 的 dual-stack 收 IPv4 包，
    /// 所以 v4/v6 各开一个，按对端地址族选发送口。
    sock_v6: Option<Arc<UdpSocket>>,
    pub port: u16,
    pub port_v6: Option<u16>,
    /// 实际绑定的全局 IPv6 地址（与 `udp_video_offer.addr_v6` 保持绝对一致）。
    pub addr_v6: Option<std::net::Ipv6Addr>,
}

impl UdpVideoServer {
    /// `port = 0` 时由系统分配（推荐）：WebRTC/ICE 会占用大量随机 UDP 端口，
    /// 固定端口容易撞上，撞上就直接起不来。
    pub async fn start(port: u16, cmd_tx: std::sync::mpsc::Sender<CaptureControl>) -> std::io::Result<Arc<Self>> {
        let socket = Arc::new(UdpSocket::bind(("0.0.0.0", port)).await?);
        let actual_port = socket.local_addr()?.port();
        // IPv6 优先直接绑定默认出口的全局 IPv6 地址，避免多 IPv6 宿主机（SLAAC + 隐私临时地址 + DHCPv6）
        // 在绑定 `[::]` 时，出站打洞源地址与 offer 通告地址不一致导致光猫五元组/客户端 connect() 失配。
        let preferred_v6 = match local_ipv6() {
            Some(std::net::IpAddr::V6(v6)) => Some(v6),
            _ => None,
        };
        let sock_v6 = match preferred_v6 {
            Some(v6) => match UdpSocket::bind(std::net::SocketAddrV6::new(v6, port, 0, 0)).await {
                Ok(s) => {
                    let p = s.local_addr()?.port();
                    info!(%v6, port = p, "B1 udp video IPv6 listener up (explicit bind)");
                    Some((Arc::new(s), p, Some(v6)))
                }
                Err(err) => {
                    warn!(%v6, "udp video explicit IPv6 bind failed ({err}), falling back to [::]");
                    match UdpSocket::bind(("[::]", port)).await {
                        Ok(s) => {
                            let p = s.local_addr()?.port();
                            info!(port = p, "B1 udp video IPv6 listener up (wildcard fallback)");
                            Some((Arc::new(s), p, Some(v6)))
                        }
                        Err(err2) => {
                            debug!("udp video IPv6 bind skipped: {err2}");
                            None
                        }
                    }
                }
            },
            None => match UdpSocket::bind(("[::]", port)).await {
                Ok(s) => {
                    let p = s.local_addr()?.port();
                    info!(port = p, "B1 udp video IPv6 listener up");
                    Some((Arc::new(s), p, None))
                }
                Err(err) => {
                    debug!("udp video IPv6 bind skipped: {err}");
                    None
                }
            },
        };
        let port_v6 = sock_v6.as_ref().map(|(_, p, _)| *p);
        let addr_v6 = sock_v6.as_ref().and_then(|(_, _, a)| *a);
        let token = random_token();
        let server = Arc::new(Self {
            socket,
            inner: Mutex::new(Inner {
                peer: None,
                last_rx: Instant::now(),
                frames_sent: 0,
                bytes_sent: 0,
                blocked: 0,
            }),
            frame_id: AtomicU32::new(1),
            seq: AtomicU32::new(1),
            token,
            cipher: derive_cipher(&token),
            ctrl_key: derive_ctrl_key(&token),
            sock_v6: sock_v6.as_ref().map(|(s, _, _)| s.clone()),
            port: actual_port,
            port_v6,
            addr_v6,
        });
        let srv = server.clone();
        let s4 = server.socket.clone();
        let tx4 = cmd_tx.clone();
        tokio::spawn(async move { srv.recv_loop(s4, tx4).await; });
        if let Some((s6, _, _)) = sock_v6 {
            let srv6 = server.clone();
            tokio::spawn(async move { srv6.recv_loop(s6, cmd_tx).await; });
        }
        info!(port = actual_port, port_v6 = ?port_v6, addr_v6 = ?addr_v6, "B1 udp video channel listening");
        Ok(server)
    }

    /// 按对端地址族选发送 socket。
    fn socket_for(&self, addr: &SocketAddr) -> &Arc<UdpSocket> {
        if addr.is_ipv6() {
            self.sock_v6.as_ref().unwrap_or(&self.socket)
        } else {
            &self.socket
        }
    }

    /// 用方向位 + 包序号做 nonce，双向共用同一把密钥也不会撞。
    fn seal(&self, dir: u8, seq: u32, plain: &[u8]) -> Option<Vec<u8>> {
        let mut nonce = [0u8; 12];
        nonce[0] = dir;
        nonce[4..12].copy_from_slice(&(seq as u64).to_be_bytes());
        self.cipher
            .encrypt(aes_gcm::Nonce::from_slice(&nonce), plain)
            .ok()
    }

    /// 构造带 16 字节截断 HMAC-SHA256 鉴权标签的控制包。
    /// 格式：[Header(32B, flags |= FLAG_AUTH, payload_len = body.len()) || body || tag(16B)]。
    fn sign_ctrl_packet(&self, mut h: Header, body: &[u8]) -> Vec<u8> {
        h.flags |= FLAG_AUTH;
        h.payload_len = body.len() as u16;
        let msg_len = HEADER_LEN + body.len();
        let mut out = Vec::with_capacity(msg_len + CTRL_MAC_LEN);
        out.extend_from_slice(&h.encode());
        out.extend_from_slice(body);
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.ctrl_key)
            .expect("HMAC-SHA256 accepts 32-byte key");
        mac.update(&out[..msg_len]);
        let tag = mac.finalize().into_bytes();
        out.extend_from_slice(&tag[..CTRL_MAC_LEN]);
        out
    }

    /// 校验入站控制包的 16 字节 HMAC-SHA256 标签（常量时间比对）。
    fn verify_ctrl_packet(&self, buf: &[u8], h: &Header) -> bool {
        if (h.flags & FLAG_AUTH) == 0 {
            return false;
        }
        let msg_end = HEADER_LEN + h.payload_len as usize;
        if buf.len() < msg_end + CTRL_MAC_LEN {
            return false;
        }
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.ctrl_key)
            .expect("HMAC-SHA256 accepts 32-byte key");
        mac.update(&buf[..msg_end]);
        let expected = mac.finalize().into_bytes();
        bool::from(expected[..CTRL_MAC_LEN].ct_eq(&buf[msg_end..msg_end + CTRL_MAC_LEN]))
    }

    /// 主动向对端打洞。
    ///
    /// 家用路由 / 光猫的 IPv6 防火墙是有状态的：只放行"本机先发出去"的流的回包。
    /// 公网客户端直接打来的 HELLO 属于新入站流，会被静默丢弃——这也是同一条链路上
    /// WebRTC（双方互发 STUN）能通、B1（只有客户端单向发）却通不了的原因。
    /// 所以先由本端朝对端发几个包把出站状态打开，之后对端再发的 HELLO 才能进来。
    pub async fn punch_to(&self, addr: SocketAddr) -> usize {
        let sock = self.socket_for(&addr);
        let pkt = self.sign_ctrl_packet(Header { typ: T_PING, ..Default::default() }, &[]);
        let mut ok = 0usize;
        for _ in 0..10 {
            if sock.send_to(&pkt, addr).await.is_ok() {
                ok += 1;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        info!(%addr, sent = ok, "udp video punch sent");
        ok
    }

    pub fn token_hex(&self) -> String {
        hex::encode(self.token)
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.inner.lock().peer
    }

    pub fn is_active(&self) -> bool {
        let g = self.inner.lock();
        g.peer.is_some() && g.last_rx.elapsed() < PEER_TIMEOUT
    }

    async fn recv_loop(
        self: Arc<Self>,
        sock: Arc<UdpSocket>,
        cmd_tx: std::sync::mpsc::Sender<CaptureControl>,
    ) {
        let mut buf = vec![0u8; 2048];
        loop {
            let (n, src) = match sock.recv_from(&mut buf).await {
                Ok(v) => v,
                Err(err) => {
                    // Windows：给对端回过包之后，对端若已关闭端口就会回 ICMP
                    // port unreachable，内核把它转成 WSAECONNRESET (10054)。
                    // 这不是通道坏了，继续收即可——否则一次 PING 之后接收任务就死了。
                    match err.raw_os_error() {
                        Some(10054) => continue,
                        Some(10038) => break, // 套接字已关闭
                        _ => {
                            warn!("udp video recv error: {err}");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                            continue;
                        }
                    }
                }
            };
            let Some(h) = Header::parse(&buf[..n]) else {
                continue;
            };
            let payload = &buf[HEADER_LEN..n];
            match h.typ {
                T_HELLO => {
                    if payload.len() < 8 || !bool::from(payload[..8].ct_eq(&self.token)) {
                        debug!(%src, "udp video hello with bad token ignored");
                        continue;
                    }
                    if (h.flags & FLAG_AUTH) != 0 && !self.verify_ctrl_packet(&buf[..n], &h) {
                        warn!(%src, "udp video hello with bad hmac rejected");
                        continue;
                    }
                    {
                        let mut g = self.inner.lock();
                        if g.peer != Some(src) {
                            info!(%src, "udp video hello accepted");
                        }
                        g.peer = Some(src);
                        g.last_rx = Instant::now();
                    }
                    let ack = self.sign_ctrl_packet(Header { typ: T_HELLO_ACK, ..Default::default() }, &[]);
                    let _ = sock.send_to(&ack, src).await;
                    // 接收端解码器必须从关键帧起跑，握手后立刻要一个 IDR
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                }
                T_PING => {
                    if !self.verify_ctrl_packet(&buf[..n], &h) {
                        debug!(%src, "udp video unauthenticated ping rejected");
                        continue;
                    }
                    let matched = {
                        let mut g = self.inner.lock();
                        let m = g.peer == Some(src);
                        if m {
                            g.last_rx = Instant::now();
                        }
                        m
                    };
                    if !matched {
                        warn!(%src, peer = ?self.inner.lock().peer, "udp video ping from unmatched peer");
                        continue;
                    }
                    // PONG 回带服务端墙钟（epoch 微秒），客户端据此估时钟偏移，
                    // 之后用帧头 pts_us 算「服务端发包 → 客户端上屏」的真实延迟。
                    let server_us = now_us();
                    let pong = self.sign_ctrl_packet(
                        Header {
                            typ: T_PONG,
                            seq: h.seq,
                            // 回显客户端发 PING 的时间，客户端用它算 RTT 与时钟偏移
                            pts_us: h.pts_us,
                            ..Default::default()
                        },
                        &server_us.to_le_bytes(),
                    );
                    let _ = sock.send_to(&pong, src).await;
                }
                T_IDR_REQ => {
                    if !self.verify_ctrl_packet(&buf[..n], &h) {
                        debug!(%src, "udp video unauthenticated idr_req rejected");
                        continue;
                    }
                    if self.inner.lock().peer != Some(src) {
                        continue;
                    }
                    let _ = cmd_tx.send(CaptureControl::ForceKeyframe);
                }
                T_BYE => {
                    if !self.verify_ctrl_packet(&buf[..n], &h) {
                        debug!(%src, "udp video unauthenticated bye rejected");
                        continue;
                    }
                    let mut g = self.inner.lock();
                    if g.peer == Some(src) {
                        info!(%src, "udp video peer said bye");
                        g.peer = None;
                    }
                }
                _ => {}
            }
        }
    }

    /// 把一帧编码数据切成 MTU 大小的片发出去，帧内片数 ≥2 时追加一个 XOR 校验片。
    /// 单丢包可由校验片恢复；丢 2 片以上由接收端请求 IDR。
    /// 非局域网（5G / WireGuard）下对大帧（如 1080p 关键帧）按微突发整形，避免瞬时灌爆隧道/无线队列。
    pub async fn send_frame(&self, pkt: &EncodedPacket, target_kbps: u32, is_lan: bool) {
        let addr = {
            let mut g = self.inner.lock();
            if g.peer.is_none() || g.last_rx.elapsed() >= PEER_TIMEOUT {
                g.blocked += 1;
                if g.blocked % 300 == 0 {
                    warn!(
                        peer = ?g.peer,
                        idle_ms = g.last_rx.elapsed().as_millis(),
                        blocked = g.blocked,
                        "udp video send_frame blocked (peer missing or idle)"
                    );
                }
                return;
            }
            g.peer.unwrap()
        };
        let data = &pkt.data;
        if data.is_empty() {
            return;
        }
        let slice_cnt = (data.len() + PLAIN_MAX - 1) / PLAIN_MAX;
        if slice_cnt == 0 || slice_cnt > u16::MAX as usize {
            return;
        }
        let send_us = now_us();
        let frame_id = self.frame_id.fetch_add(1, Ordering::Relaxed);
        let flags = if pkt.is_keyframe { FLAG_KEYFRAME } else { 0 };
        let total_len = data.len() as u32;
        let mut xor_buf: Vec<u8> = if slice_cnt >= 2 { vec![0u8; PLAIN_MAX.min(data.len())] } else { Vec::new() };

        // 非局域网大帧（>6 片 ≈ >7KB）按 2x 目标码率微整形（上限 20ms 总展宽），
        // 避免 100KB 关键帧在 0.2ms 内瞬间打出 4Gbps 微突发冲爆光猫/WireGuard/5G 队列。
        let pace_wan = !is_lan && slice_cnt > 6;
        let pace_bps = (target_kbps.saturating_mul(2).clamp(8_000, 20_000) as u64) * 1000 / 8;
        let pace_start = Instant::now();
        let mut paced_bytes: u64 = 0;

        let mut pkt_buf = [0u8; HEADER_LEN + PAYLOAD_MAX];
        for i in 0..slice_cnt {
            let start = i * PLAIN_MAX;
            let end = (start + PLAIN_MAX).min(data.len());
            let slice = &data[start..end];
            if slice_cnt >= 2 {
                if xor_buf.len() < slice.len() {
                    xor_buf.resize(slice.len(), 0);
                }
                for (a, b) in xor_buf.iter_mut().zip(slice.iter()) {
                    *a ^= *b;
                }
            }
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            // 加密放在 XOR 之后：FEC 必须在明文层算，否则缺片恢复出来的是密文碎片，没法解密。
            let Some(enc) = self.seal(DIR_DOWN, seq, slice) else {
                warn!("udp video seal failed, frame {frame_id} slice {i} dropped");
                continue;
            };
            let h = Header {
                typ: T_DATA,
                flags,
                slice_idx: i as u16,
                slice_cnt: slice_cnt as u16,
                payload_len: enc.len() as u16,
                frame_id,
                seq,
                pts_us: send_us,
                total_len,
            };
            pkt_buf[..HEADER_LEN].copy_from_slice(&h.encode());
            pkt_buf[HEADER_LEN..HEADER_LEN + enc.len()].copy_from_slice(&enc);
            let wire_len = HEADER_LEN + enc.len();
            let _ = self.socket_for(&addr).send_to(&pkt_buf[..wire_len], addr).await;
            if pace_wan {
                paced_bytes += wire_len as u64;
                if (i + 1) % 3 == 0 {
                    let target_us = ((paced_bytes * 1_000_000) / pace_bps.max(1)).min(22_000);
                    let elapsed_us = pace_start.elapsed().as_micros() as u64;
                    if target_us > elapsed_us + 800 {
                        tokio::time::sleep(Duration::from_micros(target_us - elapsed_us)).await;
                    }
                }
            }
        }

        if slice_cnt >= 2 {
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            if let Some(enc) = self.seal(DIR_DOWN, seq, &xor_buf) {
                let h = Header {
                    typ: T_PARITY,
                    flags,
                    slice_idx: 0,
                    slice_cnt: slice_cnt as u16,
                    payload_len: enc.len() as u16,
                    frame_id,
                    seq,
                    pts_us: send_us,
                    total_len,
                };
                pkt_buf[..HEADER_LEN].copy_from_slice(&h.encode());
                pkt_buf[HEADER_LEN..HEADER_LEN + enc.len()].copy_from_slice(&enc);
                let _ = self.socket_for(&addr).send_to(&pkt_buf[..HEADER_LEN + enc.len()], addr).await;
            }
        }

        let mut g = self.inner.lock();
        g.frames_sent += 1;
        g.bytes_sent += data.len() as u64;
        if g.frames_sent % 300 == 0 {
            info!(
                frames = g.frames_sent,
                bytes = g.bytes_sent,
                peer = ?g.peer,
                "udp video stream stats"
            );
        }
    }

    pub fn stats(&self) -> (u64, u64) {
        let g = self.inner.lock();
        (g.frames_sent, g.bytes_sent)
    }
}

/// 取本机默认出口网卡的 IPv4。UDP connect 不产生流量，只是让内核按路由表选源地址；
/// 局域网没外网时也通常能选到正确的网卡。
pub fn local_lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("223.5.5.5:80").ok()?;
    s.local_addr().ok().map(|a| a.ip())
}

/// 取本机默认出口网卡的全局 IPv6。家宽普遍有 IPv6，且没有 NAT，
/// 对公网客户端是最省事的直连路径（不需要 STUN、不需要端口映射）。
pub fn local_ipv6() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("[::]:0").ok()?;
    // 阿里公共 DNS 的 IPv6，只用来让内核选路，不发包。
    s.connect("[2400:3200::1]:80").ok()?;
    let ip = s.local_addr().ok()?.ip();
    // 链路本地 / 回环地址对端不可达，直接丢掉。
    if ip.is_loopback() || ip.is_unspecified() {
        return None;
    }
    if let std::net::IpAddr::V6(v6) = ip {
        // fe80::/10 是链路本地，跨网段不可用
        let seg = v6.segments()[0];
        if (seg & 0xffc0) == 0xfe80 {
            return None;
        }
    }
    Some(ip)
}

fn random_token() -> [u8; 8] {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15);
    let pid = std::process::id() as u64;
    let mut x = nanos ^ (pid.rotate_left(17)) ^ 0xA5A5_5A5A_1234_5678;
    // splitmix64 一轮，够用：只需要让同一台机器不同会话的 token 不重复。
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    x.to_le_bytes()
}
