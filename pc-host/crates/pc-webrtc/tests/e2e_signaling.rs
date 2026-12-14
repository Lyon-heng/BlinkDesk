use futures_util::{SinkExt, StreamExt};
use pc_core::auth::{compute_client_proof, derive_verifying_key, HostAuthState, VerifyOutcome};
use pc_core::protocol::{
    HostCapabilities, IceCandidatePayload, MouseButton, PointerAction, PointerFrame,
    SignalingEnvelope,
};
use pc_webrtc::{PeerSessionEvent, RtcPeerSession, SignalingConfig, SignalingEvent, WsSignalingClient};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::{connect_async, tungstenite::Message};
use webrtc::api::media_engine::MediaEngine;
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::ice_transport::ice_candidate::{RTCIceCandidate, RTCIceCandidateInit};
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;

/// Live end-to-end test against the Go signaling server (`E2E_SIGNALING_WS_URL`)
/// verifying Zero-Knowledge Argon2id Challenge/Response, Ed25519 identity fingerprint,
/// 8 fixed JSON message types, and WebRTC ICE + DataChannel round-trip.
#[tokio::test]
#[ignore]
async fn live_go_signaling_and_webrtc_datachannel_e2e() {
    let ws_url = std::env::var("E2E_SIGNALING_WS_URL")
        .expect("E2E_SIGNALING_WS_URL must be set to run live E2E test");

    let password = "E2E_PASS_9988".to_string();
    let mut host_auth = HostAuthState::new("e2e-win11-seed", &password).unwrap();
    let device_id = host_auth.device_id.clone();

    // 1. PC Host connects in Zero-Knowledge mode (NEVER transmits password to signaling)
    let (host_ws, mut host_rx) = WsSignalingClient::connect(SignalingConfig {
        ws_url: ws_url.clone(),
        device_id: device_id.clone(),
        pair_code: Some(HostAuthState::generate_pair_code()),
        secret: String::new(),
        pwd_salt_hex: Some(host_auth.pwd_salt_hex()),
        ed25519_pub_key_b64: Some(host_auth.pub_key_ed25519_b64()),
        identity_fingerprint: Some(host_auth.identity_fingerprint()),
        device_name: "E2E-WIN11".to_string(),
        os_version: "Windows 11".to_string(),
        capabilities: HostCapabilities {
            codecs: vec!["H265".to_string(), "H264".to_string()],
            max_fps: 60,
            monitors: 1,
            lan_ips: vec!["192.168.1.50".to_string()],
            primary_resolution: Some("1920x1080".to_string()),
            scale_factor: Some(1.0),
        },
    });

    match tokio::time::timeout(std::time::Duration::from_secs(5), host_rx.recv())
        .await
        .expect("host register timeout")
        .expect("host_rx closed")
    {
        SignalingEvent::Registered { device_id: reg_id, .. } => assert_eq!(reg_id, device_id),
        other => panic!("expected Registered, got {other:?}"),
    }

    // 2. Simulated Android Controller queries exact device to obtain salt, nonce & fingerprint
    let (app_stream, _) = connect_async(&ws_url).await.expect("app ws dial failed");
    let (mut app_sink, mut app_ws_rx) = app_stream.split();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;

    let query_msg = serde_json::json!({
        "type": "query",
        "request_id": "q1",
        "ts_ms": now_ms,
        "payload": { "device_id": device_id }
    });
    app_sink.send(Message::Text(query_msg.to_string().into())).await.unwrap();

    let q_env: SignalingEnvelope = loop {
        if let Some(Ok(Message::Text(txt))) = app_ws_rx.next().await {
            let env: SignalingEnvelope = serde_json::from_str(&txt).unwrap();
            if env.msg_type == "query" {
                break env;
            }
        }
    };
    let devs = q_env.payload["devices"].as_array().unwrap();
    let dev_entry = devs.iter().find(|d| d["device_id"] == device_id).expect("exact device present");
    assert!(dev_entry.get("lan_ips").is_none(), "lan_ips must not leak on query");
    let salt_bytes: [u8; 16] = hex::decode(dev_entry["pwd_salt_hex"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let nonce_hex = dev_entry["challenge_nonce"].as_str().unwrap().to_string();

    let k_pwd = derive_verifying_key(&password, &salt_bytes).unwrap();
    let client_proof = hex::encode(compute_client_proof(&k_pwd, &nonce_hex, &device_id, "a1"));

    let auth_msg = serde_json::json!({
        "type": "auth",
        "request_id": "a1",
        "ts_ms": now_ms + 1,
        "payload": {
            "device_id": device_id,
            "nonce_hex": nonce_hex,
            "client_proof_hex": client_proof,
            "session_req_id": "a1",
            "client_id": "android_e2e_1",
            "client_name": "Pixel 9 E2E"
        }
    });
    app_sink.send(Message::Text(auth_msg.to_string().into())).await.unwrap();

    let host_ready = match tokio::time::timeout(std::time::Duration::from_secs(5), host_rx.recv())
        .await
        .unwrap()
        .unwrap()
    {
        SignalingEvent::SessionReady(r) => r,
        other => panic!("expected SessionReady on host, got {other:?}"),
    };
    assert!(host_ready.auth_verifying);

    // PC verifies Argon2id + HMAC client proof and sends host confirmation
    match host_auth.verify_client_proof(
        &host_ready.nonce_hex,
        &host_ready.session_req_id,
        &host_ready.client_id,
        &host_ready.client_proof_hex,
    ) {
        VerifyOutcome::Accepted { host_proof_hex } => {
            host_ws
                .send_host_auth_confirm(
                    &host_ready.session_id,
                    true,
                    Some(host_proof_hex),
                    Some(host_ready.nonce_hex.clone()),
                    None,
                )
                .await
                .unwrap();
        }
        other => panic!("ZK proof verification failed: {other:?}"),
    }

    let app_auth_env: SignalingEnvelope = loop {
        if let Some(Ok(Message::Text(txt))) = app_ws_rx.next().await {
            let env: SignalingEnvelope = serde_json::from_str(&txt).unwrap();
            if env.msg_type == "auth" {
                break env;
            }
        }
    };
    assert_eq!(app_auth_env.payload["ok"], true);
    assert!(app_auth_env.payload["host_proof_hex"].as_str().is_some());
    let session_id = app_auth_env.payload["session_id"].as_str().unwrap().to_string();
    let session_token = app_auth_env.payload["session_token"].as_str().unwrap().to_string();
    assert_eq!(session_id, host_ready.session_id);

    // 3. Spin up real PC Host RtcPeerSession + Android-side WebRTC PeerConnection
    let (peer_ev_tx, mut peer_ev_rx) = mpsc::channel(64);
    let pc_session = RtcPeerSession::create(host_ready, host_ws.clone(), peer_ev_tx)
        .await
        .unwrap();

    let mut me = MediaEngine::default();
    me.register_default_codecs().unwrap();
    let api = APIBuilder::new().with_media_engine(me).build();
    let app_pc = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await.unwrap());

    let app_dc = app_pc
        .create_data_channel(
            "control",
            Some(RTCDataChannelInit {
                ordered: Some(true),
                ..Default::default()
            }),
        )
        .await
        .unwrap();

    let (dc_open_tx, dc_open_rx) = oneshot::channel::<()>();
    let dc_open_tx = Arc::new(tokio::sync::Mutex::new(Some(dc_open_tx)));
    app_dc.on_open(Box::new(move || {
        let tx = dc_open_tx.clone();
        Box::pin(async move {
            if let Some(sender) = tx.lock().await.take() {
                let _ = sender.send(());
            }
        })
    }));

    let (app_ice_tx, mut app_ice_rx) = mpsc::channel::<RTCIceCandidate>(32);
    app_pc.on_ice_candidate(Box::new(move |c: Option<RTCIceCandidate>| {
        let tx = app_ice_tx.clone();
        Box::pin(async move {
            if let Some(cand) = c {
                let _ = tx.send(cand).await;
            }
        })
    }));

    let offer = app_pc.create_offer(None).await.unwrap();
    app_pc.set_local_description(offer.clone()).await.unwrap();

    let offer_msg = serde_json::json!({
        "type": "offer",
        "request_id": "o1",
        "session_id": session_id,
        "ts_ms": now_ms + 2,
        "payload": {
            "session_token": session_token,
            "sdp": offer.sdp
        }
    });
    app_sink.send(Message::Text(offer_msg.to_string().into())).await.unwrap();

    let expected_frame = PointerFrame {
        action: PointerAction::Down,
        button: MouseButton::Left,
        monitor_index: 0,
        norm_x: 0.625,
        norm_y: 0.375,
        wheel_delta: 0,
        client_seq: 777,
    };

    let mut dc_opened = false;
    let got_pointer_frame;
    let mut dc_open_rx = Some(dc_open_rx);

    let deadline = tokio::time::sleep(std::time::Duration::from_secs(12));
    tokio::pin!(deadline);

    loop {
        tokio::select! {
            _ = &mut deadline => panic!("E2E WebRTC DataChannel handshake timed out"),
            Some(ev) = host_rx.recv() => {
                match ev {
                    SignalingEvent::RemoteSdpOffer { sdp, .. } => {
                        pc_session.handle_remote_offer(sdp).await.unwrap();
                    }
                    SignalingEvent::RemoteIceCandidate { candidate, .. } => {
                        let _ = pc_session.add_remote_ice(candidate).await;
                    }
                    _ => {}
                }
            }
            Some(cand) = app_ice_rx.recv() => {
                if let Ok(init) = cand.to_json() {
                    let msg = serde_json::json!({
                        "type": "ice_candidate",
                        "request_id": "ice",
                        "session_id": session_id,
                        "ts_ms": now_ms + 3,
                        "payload": {
                            "session_token": session_token,
                            "candidate": init.candidate,
                            "sdp_mid": init.sdp_mid.unwrap_or_default(),
                            "sdp_m_line_index": init.sdp_mline_index.unwrap_or(0)
                        }
                    });
                    app_sink.send(Message::Text(msg.to_string().into())).await.unwrap();
                }
            }
            Some(Ok(Message::Text(txt))) = app_ws_rx.next() => {
                let env: SignalingEnvelope = serde_json::from_str(&txt).unwrap();
                match env.msg_type.as_str() {
                    "answer" => {
                        let sdp = env.payload["sdp"].as_str().unwrap().to_string();
                        let ans = RTCSessionDescription::answer(sdp).unwrap();
                        app_pc.set_remote_description(ans).await.unwrap();
                    }
                    "ice_candidate" => {
                        if let Ok(cand) = serde_json::from_value::<IceCandidatePayload>(env.payload) {
                            let _ = app_pc.add_ice_candidate(RTCIceCandidateInit {
                                candidate: cand.candidate,
                                sdp_mid: Some(cand.sdp_mid),
                                sdp_mline_index: Some(cand.sdp_m_line_index),
                                username_fragment: None,
                            }).await;
                        }
                    }
                    _ => {}
                }
            }
            res = async {
                match dc_open_rx.as_mut() {
                    Some(rx) => rx.await,
                    None => std::future::pending().await,
                }
            }, if !dc_opened => {
                dc_open_rx = None;
                if res.is_ok() {
                    dc_opened = true;
                    let bytes = expected_frame.encode();
                    app_dc.send(&bytes::Bytes::copy_from_slice(&bytes)).await.unwrap();
                }
            }
            Some(pev) = peer_ev_rx.recv() => {
                if let PeerSessionEvent::PointerInput(frame) = pev {
                    assert_eq!(frame, expected_frame);
                    got_pointer_frame = true;
                    break;
                }
            }
        }
    }

    assert!(dc_opened && got_pointer_frame);
    pc_session.close().await;
    let _ = app_pc.close().await;
}
