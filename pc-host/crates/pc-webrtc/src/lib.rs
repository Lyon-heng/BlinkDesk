pub mod h265_payloader;
pub mod peer;
pub mod signaling_ws;

pub use h265_payloader::{extract_annex_b_nals, H265Payloader};
pub use peer::{FastInputEvent, FastInputHook, PeerCallbacks, PeerSessionEvent, RtcPeerSession};
pub use signaling_ws::{SignalingConfig, SignalingEvent, WsSignalingClient};

/// 确保进程级 rustls CryptoProvider 已安装。
///
/// 当 Cargo workspace 内同时存在 `ring`（webrtc-dtls）与 `aws-lc-rs`（如 pc-client / iroh）时，
/// rustls 0.23 无法自动推断默认后端，webrtc-dtls 在 DTLS 握手创建 `HandshakeConfig::default()`
/// 时会直接 panic，导致 ICE 连上但 DTLS/DataChannel/视频流永远卡死（客户端黑屏）。
/// 若调用方已提前安装其他 provider（如 pc-client 的 aws-lc-rs），此函数不会覆盖。
pub fn ensure_rustls_crypto_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
}
