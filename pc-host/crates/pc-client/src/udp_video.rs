//! B1：PC 客户端侧的 UDP 视频通道。
//!
//! 协议与 `pc-agent/src/udp_video.rs` 一一对应：32 字节小端包头 + AES-256-GCM 数据面，
//! 服务端 → 客户端方向位 `DIR_DOWN = 1`，nonce 用包头里的包序号。
//!
//! 这里只做三件事：按候选地址握手（公网 IPv6 要做反向打洞）、收包重组 + XOR FEC 恢复、
//! 把完整的 Annex-B 访问单元交给 `video` 的解码队列。解码器和渲染沿用 WebRTC 那条管线，
//! 但这条支路完全绕开 libwebrtc 的 jitter buffer，是 B1 省下那 50~70ms 的地方。

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use hkdf::Hkdf;
use hmac::{Hmac, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use tokio::net::UdpSocket;
use tokio::sync::mpsc::UnboundedSender;
use tracing::{debug, info, warn};

type HmacSha256 = Hmac<Sha256>;

pub const MAGIC: [u8; 4] = *b"ACV1";
pub const HEADER_LEN: usize = 32;
pub const CTRL_MAC_LEN: usize = 16;
pub const PLAIN_MAX: usize = 1152;
const DIR_DOWN: u8 = 1;

const T_DATA: u8 = 1;
const T_PARITY: u8 = 2;
const T_HELLO: u8 = 3;
const T_HELLO_ACK: u8 = 4;
const T_PING: u8 = 5;
const T_PONG: u8 = 6;
const T_IDR_REQ: u8 = 7;
const T_BYE: u8 = 8;

const FLAG_KEYFRAME: u8 = 0x01;
const FLAG_AUTH: u8 = 0x02;

/// 与服务端 `PEER_TIMEOUT = 6s` 错峰配套：这里 500ms 一发，客户端 3s 无 PONG 先回退，服务端 6s 才停发。
const PING_INTERVAL: Duration = Duration::from_millis(500);
/// 重组窗口。局域网 RTT 个位数毫秒，250ms 足够等齐一帧的所有片。
const BUCKET_TTL: Duration = Duration::from_millis(250);
const MAX_BUCKETS: usize = 24;
const IDR_COOLDOWN: Duration = Duration::from_millis(800);
const CANDIDATE_V4_TIMEOUT: Duration = Duration::from_millis(450);
const CANDIDATE_V6_TIMEOUT: Duration = Duration::from_millis(500);
const HELLO_RETRY_INTERVAL: Duration = Duration::from_millis(200);
/// 打洞请求发出去之后只需等极短时间让控制消息抵达并触发服务端首个出站包，
/// 随后 wait_ack 每 200ms 周期重发 HELLO，光猫五元组一打开就能立刻命中。
const PUNCH_WAIT: Duration = Duration::from_millis(200);
const PUNCH_TIMEOUT: Duration = Duration::from_millis(2200);

pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0)
}

/// 通道指标。GUI / 日志直接读这里，和 WebRTC 侧的 `FrameStore` 互不干扰。
#[derive(Default)]
pub struct UdpStats {
    pub active: AtomicBool,
    pub packets: AtomicU64,
    pub frames: AtomicU64,
    pub dropped: AtomicU64,
    pub fec: AtomicU64,
    pub decrypt_fails: AtomicU64,
    pub pings: AtomicU64,
    /// 最近一次 PONG 的本地时刻（epoch 微秒）。链路活性的唯一可靠证据。
    pub last_pong_us: AtomicU64,
    /// 历史最小 RTT（微秒），用于时钟偏移校准。
    pub rtt_us: AtomicU64,
    /// 最近一次 PONG 实测 RTT（微秒），用于拥塞控制反馈。
    pub last_rtt_us: AtomicU64,
    pub clock_offset_us: AtomicI64,
    pub clock_ready: AtomicBool,
}

/// 通道 → 外层会话的事件。
#[derive(Debug)]
pub enum UdpEvent {
    /// 需要服务端先向这个地址出站打洞（家用光猫的 IPv6 防火墙是有状态的）
    Punch { addr: String, port: u16 },
    Up { peer: String, local_port: u16 },
    Down { reason: String },
}

fn derive_cipher(token: &[u8; 8]) -> Aes256Gcm {
    let hk = Hkdf::<Sha256>::new(Some(b"ACV1-udp-video"), token);
    let mut key = [0u8; 32];
    hk.expand(b"aes-256-gcm", &mut key)
        .expect("32 bytes is a valid HKDF output length");
    Aes256Gcm::new_from_slice(&key).expect("AES-256 key is 32 bytes")
}

fn derive_ctrl_key(token: &[u8; 8]) -> [u8; 32] {
    let hk = Hkdf::<Sha256>::new(Some(b"ACV1-udp-video"), token);
    let mut key = [0u8; 32];
    hk.expand(b"hmac-sha256-ctrl", &mut key)
        .expect("32 bytes is a valid HKDF output length");
    key
}

fn open(cipher: &Aes256Gcm, seq: u32, data: &[u8]) -> Option<Vec<u8>> {
    let mut nonce = [0u8; 12];
    nonce[0] = DIR_DOWN;
    nonce[4..12].copy_from_slice(&(seq as u64).to_be_bytes());
    cipher.decrypt(Nonce::from_slice(&nonce), data).ok()
}

fn build_ctrl_packet(ctrl_key: &[u8; 32], typ: u8, seq: u32, pts_us: u64, body: &[u8]) -> Vec<u8> {
    let msg_len = HEADER_LEN + body.len();
    let mut out = vec![0u8; msg_len + CTRL_MAC_LEN];
    out[0..4].copy_from_slice(&MAGIC);
    out[4] = typ;
    out[5] = FLAG_AUTH;
    out[10..12].copy_from_slice(&(body.len() as u16).to_le_bytes());
    out[16..20].copy_from_slice(&seq.to_le_bytes());
    out[20..28].copy_from_slice(&pts_us.to_le_bytes());
    out[HEADER_LEN..msg_len].copy_from_slice(body);
    let mut mac = <HmacSha256 as Mac>::new_from_slice(ctrl_key)
        .expect("HMAC-SHA256 accepts 32-byte key");
    mac.update(&out[..msg_len]);
    let tag = mac.finalize().into_bytes();
    out[msg_len..].copy_from_slice(&tag[..CTRL_MAC_LEN]);
    out
}

/// 服务端带了 `FLAG_AUTH` 时必须通过常量时间 HMAC 校验；未带位时兼容旧版被控端。
fn verify_ctrl_if_present(ctrl_key: &[u8; 32], buf: &[u8], n: usize) -> bool {
    if n < HEADER_LEN {
        return false;
    }
    let flags = buf[5];
    if (flags & FLAG_AUTH) == 0 {
        return true;
    }
    let payload_len = u16::from_le_bytes([buf[10], buf[11]]) as usize;
    let msg_end = HEADER_LEN + payload_len;
    if n < msg_end + CTRL_MAC_LEN {
        return false;
    }
    let mut mac = <HmacSha256 as Mac>::new_from_slice(ctrl_key)
        .expect("HMAC-SHA256 accepts 32-byte key");
    mac.update(&buf[..msg_end]);
    let expected = mac.finalize().into_bytes();
    bool::from(expected[..CTRL_MAC_LEN].ct_eq(&buf[msg_end..msg_end + CTRL_MAC_LEN]))
}

/// 单帧重组桶。
struct Bucket {
    slice_cnt: usize,
    total_len: usize,
    keyframe: bool,
    pts_us: u64,
    slices: Vec<Option<Vec<u8>>>,
    parity: Option<Vec<u8>>,
    received: usize,
    first_seen: Instant,
    delivered: bool,
}

impl Bucket {
    fn new(slice_cnt: usize, total_len: usize, keyframe: bool, pts_us: u64) -> Self {
        Self {
            slice_cnt,
            total_len,
            keyframe,
            pts_us,
            slices: (0..slice_cnt).map(|_| None).collect(),
            parity: None,
            received: 0,
            first_seen: Instant::now(),
            delivered: false,
        }
    }
}

/// 接收侧状态机：包解析 → 解密 → 重组 → 交付。
struct Rx {
    stats: Arc<UdpStats>,
    frame_tx: UnboundedSender<Vec<u8>>,
    cipher: Aes256Gcm,
    ctrl_key: [u8; 32],
    buckets: HashMap<u32, Bucket>,
    last_idr: Option<Instant>,
    want_idr: bool,
    /// 下一个应当交付的 frame_id。H.264 必须按解码顺序喂帧，
    /// 早先「谁先凑齐谁先交付」会让 P 帧越过参考帧，画面直接花屏。
    next_id: Option<u32>,
    /// 有帧完全丢失后置位：后续 P 帧不再喂给解码器（参考链已断，喂了只会花屏），
    /// 一直丢到下一个关键帧为止。
    need_idr: bool,
    delay_sum_us: u64,
    delay_max_us: u64,
    delay_n: u64,
}

impl Rx {
    fn new(
        stats: Arc<UdpStats>,
        frame_tx: UnboundedSender<Vec<u8>>,
        cipher: Aes256Gcm,
        ctrl_key: [u8; 32],
    ) -> Self {
        Self {
            stats,
            frame_tx,
            cipher,
            ctrl_key,
            buckets: HashMap::new(),
            last_idr: None,
            want_idr: false,
            next_id: None,
            need_idr: false,
            delay_sum_us: 0,
            delay_max_us: 0,
            delay_n: 0,
        }
    }

    fn handle(&mut self, buf: &[u8], n: usize) {
        if n < HEADER_LEN || buf[0..4] != MAGIC {
            return;
        }
        let typ = buf[4];
        let flags = buf[5];
        let slice_idx = u16::from_le_bytes([buf[6], buf[7]]) as usize;
        let slice_cnt = u16::from_le_bytes([buf[8], buf[9]]) as usize;
        let payload_len = u16::from_le_bytes([buf[10], buf[11]]) as usize;
        let frame_id = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
        let seq = u32::from_le_bytes([buf[16], buf[17], buf[18], buf[19]]);
        let pts_us = u64::from_le_bytes([
            buf[20], buf[21], buf[22], buf[23], buf[24], buf[25], buf[26], buf[27],
        ]);
        let total_len = u32::from_le_bytes([buf[28], buf[29], buf[30], buf[31]]) as usize;

        match typ {
            T_DATA => {
                if slice_cnt == 0 || slice_cnt > 4096 || slice_idx >= slice_cnt {
                    return;
                }
                if !self.buckets.contains_key(&frame_id) {
                    let keyframe = (flags & FLAG_KEYFRAME) != 0;
                    self.buckets
                        .insert(frame_id, Bucket::new(slice_cnt, total_len, keyframe, pts_us));
                    if self.buckets.len() > MAX_BUCKETS {
                        let oldest = self
                            .buckets
                            .iter()
                            .min_by_key(|(_, b)| b.first_seen)
                            .map(|(k, _)| *k);
                        if let Some(k) = oldest {
                            self.buckets.remove(&k);
                            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                let already = self
                    .buckets
                    .get(&frame_id)
                    .map(|b| b.slice_cnt != slice_cnt || b.slices[slice_idx].is_some())
                    .unwrap_or(true);
                if already {
                    return;
                }
                let copy_len = payload_len.min(n.saturating_sub(HEADER_LEN));
                if copy_len == 0 {
                    return;
                }
                let start = HEADER_LEN;
                let Some(plain) = open(&self.cipher, seq, &buf[start..start + copy_len]) else {
                    let total = self.stats.decrypt_fails.fetch_add(1, Ordering::Relaxed) + 1;
                    if total % 200 == 1 {
                        warn!(total, "UDP 解密失败（检查两端 token 是否一致）");
                    }
                    return;
                };
                if let Some(b) = self.buckets.get_mut(&frame_id) {
                    if b.slices[slice_idx].is_none() {
                        b.slices[slice_idx] = Some(plain);
                        b.received += 1;
                    }
                }
                self.try_deliver(frame_id);
            }
            T_PARITY => {
                let need = self
                    .buckets
                    .get(&frame_id)
                    .map(|b| b.parity.is_none())
                    .unwrap_or(false);
                if !need {
                    return;
                }
                let copy_len = payload_len.min(n.saturating_sub(HEADER_LEN));
                if copy_len == 0 {
                    return;
                }
                let start = HEADER_LEN;
                let Some(plain) = open(&self.cipher, seq, &buf[start..start + copy_len]) else {
                    self.stats.decrypt_fails.fetch_add(1, Ordering::Relaxed);
                    return;
                };
                if let Some(b) = self.buckets.get_mut(&frame_id) {
                    if b.parity.is_none() {
                        b.parity = Some(plain);
                        recover_with_parity(b);
                        if b.received >= b.slice_cnt {
                            self.stats.fec.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
                self.try_deliver(frame_id);
            }
            T_HELLO_ACK => {
                if !verify_ctrl_if_present(&self.ctrl_key, buf, n) {
                    debug!("UDP HELLO_ACK HMAC 校验失败，已忽略");
                    return;
                }
                // 服务端（重）握手成功 → 解码器要从关键帧起跑
                self.request_idr();
            }
            T_PONG => {
                if !verify_ctrl_if_present(&self.ctrl_key, buf, n) {
                    debug!("UDP PONG HMAC 校验失败，已忽略");
                    return;
                }
                self.stats.last_pong_us.store(now_us(), Ordering::Relaxed);
                if payload_len >= 8 && n >= HEADER_LEN + 8 {
                    let t1 = pts_us;
                    let t2 = u64::from_le_bytes([
                        buf[HEADER_LEN],
                        buf[HEADER_LEN + 1],
                        buf[HEADER_LEN + 2],
                        buf[HEADER_LEN + 3],
                        buf[HEADER_LEN + 4],
                        buf[HEADER_LEN + 5],
                        buf[HEADER_LEN + 6],
                        buf[HEADER_LEN + 7],
                    ]);
                    let t3 = now_us();
                    if t1 > 0 && t2 > 0 && t3 > t1 {
                        let rtt = t3 - t1;
                        if rtt <= 2_000_000 {
                            self.stats.last_rtt_us.store(rtt, Ordering::Relaxed);
                        }
                        // 起流初期 PING 可能排在关键帧后面，那种几百毫秒的样本会把时钟偏移估歪
                        let best = self.stats.rtt_us.load(Ordering::Relaxed);
                        if rtt <= 150_000 && (best == 0 || rtt < best) {
                            let offset = t2 as i64 - ((t1 + t3) / 2) as i64;
                            self.stats.rtt_us.store(rtt, Ordering::Relaxed);
                            self.stats.clock_offset_us.store(offset, Ordering::Relaxed);
                            self.stats.clock_ready.store(true, Ordering::Relaxed);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// 按 frame_id 顺序交付已凑齐的帧；乱序或丢帧都会让 H.264 参考链错乱。
    fn try_deliver(&mut self, _frame_id: u32) {
        self.flush_in_order();
    }

    fn flush_in_order(&mut self) {
        if self.next_id.is_none() {
            // 起点取「已经凑齐的最早一帧」
            let first = self
                .buckets
                .iter()
                .filter(|(_, b)| b.received >= b.slice_cnt)
                .map(|(k, _)| *k)
                .min();
            match first {
                Some(id) => self.next_id = Some(id),
                None => return,
            }
        }
        loop {
            let Some(id) = self.next_id else { return };
            let ready = self
                .buckets
                .get(&id)
                .map(|b| b.received >= b.slice_cnt)
                .unwrap_or(false);
            if !ready {
                return;
            }
            let Some(b) = self.buckets.remove(&id) else { return };
            self.next_id = Some(id.wrapping_add(1));

            // 参考链已断：非关键帧一律丢弃，等关键帧重建
            if self.need_idr && !b.keyframe {
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            if b.keyframe {
                self.need_idr = false;
            }

            let mut out = Vec::with_capacity(b.total_len);
            let mut complete = true;
            for s in b.slices.iter() {
                match s {
                    Some(s) => out.extend_from_slice(s),
                    None => {
                        complete = false;
                        break;
                    }
                }
            }
            if !complete || out.is_empty() {
                self.need_idr = true;
                self.stats.dropped.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            out.truncate(b.total_len);
            self.stats.frames.fetch_add(1, Ordering::Relaxed);
            if self.stats.clock_ready.load(Ordering::Relaxed) {
                let offset = self.stats.clock_offset_us.load(Ordering::Relaxed);
                let delay = now_us() as i64 - (b.pts_us as i64 + offset);
                if (0..500_000).contains(&delay) {
                    self.delay_sum_us += delay as u64;
                    self.delay_max_us = self.delay_max_us.max(delay as u64);
                    self.delay_n += 1;
                }
            }
            if b.keyframe {
                debug!(frame_id = id, bytes = out.len(), "UDP 关键帧交付");
            }
            let _ = self.frame_tx.send(out);
        }
    }

    /// 单丢包用 XOR 校验片补回来；丢 2 片以上只能要 IDR。
    fn request_idr(&mut self) {
        if let Some(at) = self.last_idr {
            if at.elapsed() < IDR_COOLDOWN {
                return;
            }
        }
        self.last_idr = Some(Instant::now());
        self.want_idr = true;
        self.stats.pings.fetch_add(0, Ordering::Relaxed);
    }

    /// 过期的桶丢掉；关键帧或 P 帧丢了都要重新对齐，统一请 IDR。
    fn expire(&mut self) {
        if self.buckets.is_empty() {
            return;
        }
        let expired: Vec<u32> = self
            .buckets
            .iter()
            .filter(|(_, b)| b.first_seen.elapsed() > BUCKET_TTL)
            .map(|(k, _)| *k)
            .collect();
        if expired.is_empty() {
            return;
        }
        for k in expired {
            self.buckets.remove(&k);
            self.stats.dropped.fetch_add(1, Ordering::Relaxed);
            // 队首那一帧彻底丢了：跳过它，直接交付后面已凑齐的帧
            if Some(k) == self.next_id {
                self.next_id = self.buckets.keys().copied().filter(|x| *x > k).min();
            }
        }
        // 参考链断了，后续 P 帧必须丢弃，等关键帧
        self.need_idr = true;
        self.request_idr();
        self.flush_in_order();
    }

    fn take_delay_avg(&mut self) -> Option<(u64, u64, u64)> {
        if self.delay_n == 0 {
            return None;
        }
        let avg = self.delay_sum_us / self.delay_n;
        let n = self.delay_n;
        let max = self.delay_max_us;
        self.delay_sum_us = 0;
        self.delay_max_us = 0;
        self.delay_n = 0;
        Some((avg / 1000, max / 1000, n))
    }
}

fn recover_with_parity(b: &mut Bucket) {
    let Some(parity) = b.parity.as_ref() else {
        return;
    };
    if b.received + 1 != b.slice_cnt {
        return;
    }
    let Some(missing) = b.slices.iter().position(|s| s.is_none()) else {
        return;
    };
    let mut recovered = parity.clone();
    for (i, s) in b.slices.iter().enumerate() {
        if i == missing {
            continue;
        }
        let Some(s) = s else { return };
        for (j, byte) in s.iter().enumerate() {
            if j < recovered.len() {
                recovered[j] ^= *byte;
            }
        }
    }
    // 最后一片可能是短片，长度要按总长算
    let slice_len = if missing == b.slice_cnt - 1 {
        b.total_len
            .saturating_sub(missing * PLAIN_MAX)
            .clamp(1, PLAIN_MAX)
    } else {
        PLAIN_MAX
    };
    if recovered.len() < slice_len {
        return;
    }
    recovered.truncate(slice_len);
    b.slices[missing] = Some(recovered);
    b.received += 1;
}

fn open_socket(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let domain = if addr.is_ipv6() {
        socket2::Domain::IPV6
    } else {
        socket2::Domain::IPV4
    };
    let s = socket2::Socket::new(domain, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
    // Windows 默认 UDP 接收缓冲 64KB，1080p 一帧就 30KB 左右，突发必丢。
    let _ = s.set_recv_buffer_size(1 << 20);
    let bind: SocketAddr = if addr.is_ipv6() {
        "[::]:0".parse().expect("valid v6 bind addr")
    } else {
        "0.0.0.0:0".parse().expect("valid v4 bind addr")
    };
    s.bind(&bind.into())?;
    s.set_nonblocking(true)?;
    Ok(s.into())
}

async fn send_pkt(sock: &UdpSocket, addr: SocketAddr, connected: bool, buf: &[u8]) -> bool {
    if connected {
        sock.send(buf).await.is_ok()
    } else {
        sock.send_to(buf, addr).await.is_ok()
    }
}

/// 周期发 HELLO 并等 ACK。返回 true 表示对端已把这个源端口记成 peer。
///
/// 以前只发 1 个 HELLO 后干等整个 timeout：公网丢包或早于服务端打洞抵达就会白等 2.5s。
/// 改成每 200ms 重发一次，打洞开孔后最快一个 RTT 即命中。
async fn wait_ack(
    sock: &UdpSocket,
    addr: SocketAddr,
    connected: bool,
    token: &[u8; 8],
    ctrl_key: &[u8; 32],
    timeout: Duration,
) -> bool {
    let hello = build_ctrl_packet(ctrl_key, T_HELLO, 0, 0, token);
    if !send_pkt(sock, addr, connected, &hello).await {
        return false;
    }
    let deadline = Instant::now() + timeout;
    let mut next_send = Instant::now() + HELLO_RETRY_INTERVAL;
    let mut buf = [0u8; 2048];
    loop {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        if now >= next_send {
            let _ = send_pkt(sock, addr, connected, &hello).await;
            next_send = now + HELLO_RETRY_INTERVAL;
        }
        let step = (deadline - now).min(next_send.saturating_duration_since(now));
        match tokio::time::timeout(step, sock.recv_from(&mut buf)).await {
            Ok(Ok((n, _src))) => {
                if n >= HEADER_LEN
                    && buf[0..4] == MAGIC
                    && buf[4] == T_HELLO_ACK
                    && verify_ctrl_if_present(ctrl_key, &buf, n)
                {
                    return true;
                }
            }
            // Windows 上对端回过包后，若它已关闭端口会回 ICMP，内核转成 10054 —— 继续收
            Ok(Err(err)) => {
                debug!("UDP 探测 recv 错误: {err}");
                continue;
            }
            Err(_) => continue,
        }
    }
}

async fn resolve_candidate(host: &str, port: u16) -> Option<SocketAddr> {
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return Some(SocketAddr::new(ip, port));
    }
    tokio::net::lookup_host((host, port))
        .await
        .ok()
        .and_then(|mut it| it.next())
}

/// 按顺序试候选，谁先回 ACK 用谁。探测用的 socket 直接交给接收循环：
/// 换 socket 会改源端口，服务端记的 peer 就失效了。
async fn probe(
    candidates: &[(String, u16)],
    token: &[u8; 8],
    ctrl_key: &[u8; 32],
    evt_tx: &UnboundedSender<UdpEvent>,
) -> Option<(Arc<UdpSocket>, SocketAddr, String, bool)> {
    for (host, port) in candidates {
        let Some(addr) = resolve_candidate(host, *port).await else {
            warn!(%host, port, "UDP 候选地址无法解析");
            continue;
        };
        let std_sock = match open_socket(addr) {
            Ok(s) => s,
            Err(err) => {
                warn!(%host, port, "UDP 候选建 socket 失败: {err}");
                continue;
            }
        };
        let sock = match UdpSocket::from_std(std_sock) {
            Ok(s) => Arc::new(s),
            Err(err) => {
                warn!(%host, port, "UDP socket 交给 tokio 失败: {err}");
                continue;
            }
        };
        if let Ok(local) = sock.local_addr() {
            debug!(%local, "UDP 候选 socket 已建");
        }

        let first_timeout = if addr.is_ipv6() {
            CANDIDATE_V6_TIMEOUT
        } else {
            CANDIDATE_V4_TIMEOUT
        };
        if wait_ack(&sock, addr, false, token, ctrl_key, first_timeout).await {
            info!(candidate = %addr, "UDP 候选命中");
            return Some((sock, addr, addr.to_string(), false));
        }

        // 公网 IPv6：光猫按五元组放行，源地址必须是内核真实会用的那个（隐私扩展下是临时地址）。
        // 先 connect 让内核选源地址，再上报，然后在同一个 socket 上重发 HELLO。
        if addr.is_ipv6() {
            let _ = sock.connect(addr).await;
            if let Ok(local) = sock.local_addr() {
                info!(
                    candidate = %addr,
                    self_addr = %local,
                    "UDP 候选首次无响应，请求服务端打洞"
                );
                let _ = evt_tx.send(UdpEvent::Punch {
                    addr: local.ip().to_string(),
                    port: local.port(),
                });
                tokio::time::sleep(PUNCH_WAIT).await;
                if wait_ack(&sock, addr, true, token, ctrl_key, PUNCH_TIMEOUT).await {
                    info!(candidate = %addr, "UDP 候选打洞后命中");
                    return Some((sock, addr, addr.to_string(), true));
                }
            }
        }
        info!(candidate = %addr, "UDP 候选无响应");
    }
    None
}

/// 通道主入口：握手成功后一直收到进程结束。
pub async fn run(
    candidates: Vec<(String, u16)>,
    token: [u8; 8],
    stats: Arc<UdpStats>,
    frame_tx: UnboundedSender<Vec<u8>>,
    evt_tx: UnboundedSender<UdpEvent>,
) {
    let ctrl_key = derive_ctrl_key(&token);
    let Some((sock, peer, label, connected)) = probe(&candidates, &token, &ctrl_key, &evt_tx).await else {
        let _ = evt_tx.send(UdpEvent::Down {
            reason: "候选全部无响应".to_string(),
        });
        return;
    };
    let local_port = sock.local_addr().map(|a| a.port()).unwrap_or(0);
    stats.active.store(true, Ordering::Relaxed);
    let _ = evt_tx.send(UdpEvent::Up {
        peer: label.clone(),
        local_port,
    });
    info!(peer = %label, local_port, "UDP 视频通道已启动");

    let mut rx = Rx::new(stats.clone(), frame_tx, derive_cipher(&token), ctrl_key);
    // 握手完成后立刻要一个关键帧：ACK 之前发的帧解码器用不了
    rx.request_idr();

    let mut buf = vec![0u8; 2048];
    let mut ping_tick = tokio::time::interval(PING_INTERVAL);
    let mut expiry_tick = tokio::time::interval(Duration::from_millis(50));
    let mut stats_tick = tokio::time::interval(Duration::from_secs(1));
    let mut ping_seq: u32 = 1;
    let mut bye_sent = false;

    loop {
        tokio::select! {
            r = sock.recv_from(&mut buf) => {
                match r {
                    Ok((n, _src)) => {
                        stats.packets.fetch_add(1, Ordering::Relaxed);
                        rx.handle(&buf, n);
                    }
                    Err(err) => {
                        // 10054 = 对端关端口引发的 ICMP，通道未必坏，继续收
                        debug!("UDP 接收错误: {err}");
                    }
                }
            }
            _ = ping_tick.tick() => {
                if rx.want_idr {
                    let pkt = build_ctrl_packet(&ctrl_key, T_IDR_REQ, ping_seq, 0, &[]);
                    ping_seq = ping_seq.wrapping_add(1);
                    let _ = send_pkt(&sock, peer, connected, &pkt).await;
                    rx.want_idr = false;
                } else {
                    let pkt = build_ctrl_packet(&ctrl_key, T_PING, ping_seq, now_us(), &[]);
                    ping_seq = ping_seq.wrapping_add(1);
                    let _ = send_pkt(&sock, peer, connected, &pkt).await;
                    stats.pings.fetch_add(1, Ordering::Relaxed);
                }
            }
            _ = expiry_tick.tick() => {
                rx.expire();
            }
            _ = stats_tick.tick() => {
                let packets = stats.packets.load(Ordering::Relaxed);
                let frames = stats.frames.load(Ordering::Relaxed);
                let dropped = stats.dropped.load(Ordering::Relaxed);
                let fec = stats.fec.load(Ordering::Relaxed);
                let rtt_ms = stats.rtt_us.load(Ordering::Relaxed) / 1000;
                let delay = rx.take_delay_avg();
                match delay {
                    Some((avg, max, n)) => info!(
                        packets, frames, dropped, fec, rtt_ms, avg_ms = avg, max_ms = max, n,
                        "UDP 视频通道统计"
                    ),
                    None => info!(
                        packets, frames, dropped, fec, rtt_ms, "UDP 视频通道统计"
                    ),
                }
                // 3 秒收不到 PONG 说明链路断了：交给外层回退 WebRTC
                let last = stats.last_pong_us.load(Ordering::Relaxed);
                if last != 0 && now_us().saturating_sub(last) > 3_000_000 {
                    warn!("UDP 链路 3s 无 PONG，回退 WebRTC");
                    let bye = build_ctrl_packet(&ctrl_key, T_BYE, ping_seq, 0, &[]);
                    let _ = send_pkt(&sock, peer, connected, &bye).await;
                    bye_sent = true;
                    break;
                }
            }
        }
    }

    if !bye_sent {
        let bye = build_ctrl_packet(&ctrl_key, T_BYE, ping_seq, 0, &[]);
        let _ = send_pkt(&sock, peer, connected, &bye).await;
    }
    stats.active.store(false, Ordering::Relaxed);
    let _ = evt_tx.send(UdpEvent::Down {
        reason: "通道结束".to_string(),
    });
    info!("UDP 视频通道已停止");
}
