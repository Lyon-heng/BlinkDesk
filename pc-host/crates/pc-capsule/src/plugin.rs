use parking_lot::Mutex;
use pc_core::auth::HostAuthState;
use pc_core::bridge::{
    CapsuleHostBridge, RemoteDesktopModule, RemoteServiceState, TrayMenuItem,
};
use pc_core::protocol::HostCapabilities;
use pc_webrtc::{SignalingConfig, WsSignalingClient};
use std::sync::Arc;
use tokio::runtime::Runtime;
use tracing::info;

#[derive(Debug, Clone)]
pub struct PluginRuntimeConfig {
    pub signaling_ws_url: String,
    pub initial_password: Option<String>,
    pub max_fps: u32,
}

struct ActiveRuntime {
    _rt: Runtime,
    _ws_client: WsSignalingClient,
}

/// Agile Capsule embeddable plugin implementing `RemoteDesktopModule`.
pub struct P2PRemotePcPlugin {
    cfg: PluginRuntimeConfig,
    bridge: Mutex<Option<Arc<dyn CapsuleHostBridge>>>,
    auth: Mutex<Option<HostAuthState>>,
    runtime: Mutex<Option<ActiveRuntime>>,
}

impl P2PRemotePcPlugin {
    pub fn new(cfg: PluginRuntimeConfig) -> Self {
        Self {
            cfg,
            bridge: Mutex::new(None),
            auth: Mutex::new(None),
            runtime: Mutex::new(None),
        }
    }

    pub fn current_device_id(&self) -> Option<String> {
        self.auth.lock().as_ref().map(|a| a.device_id.clone())
    }
}

impl RemoteDesktopModule for P2PRemotePcPlugin {
    fn start(&self, bridge: Arc<dyn CapsuleHostBridge>) -> Result<(), String> {
        if self.runtime.lock().is_some() {
            return Err("P2PRemotePcPlugin already started".to_string());
        }

        let identity = bridge.get_device_identity();
        let pwd = self
            .cfg
            .initial_password
            .clone()
            .unwrap_or_else(HostAuthState::generate_temp_password);

        let mut auth_state =
            HostAuthState::new(&identity.device_id, &pwd).map_err(|e| e.to_string())?;
        auth_state.device_id = identity.device_id.clone();

        bridge.register_tray_actions(vec![
            TrayMenuItem {
                action_id: "remote_pc.rotate_password".to_string(),
                label: "刷新远程连接密码".to_string(),
                enabled: true,
                checked: false,
            },
            TrayMenuItem {
                action_id: "remote_pc.disconnect".to_string(),
                label: "断开当前远程会话".to_string(),
                enabled: true,
                checked: false,
            },
        ]);
        bridge.publish_service_state(RemoteServiceState::ConnectingSignaling, None);

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;

        let sig_cfg = SignalingConfig {
            ws_url: self.cfg.signaling_ws_url.clone(),
            device_id: identity.device_id.clone(),
            pair_code: Some(pc_core::auth::HostAuthState::generate_pair_code()),
            secret: String::new(),
            pwd_salt_hex: Some(auth_state.pwd_salt_hex()),
            ed25519_pub_key_b64: Some(auth_state.pub_key_ed25519_b64()),
            identity_fingerprint: Some(auth_state.identity_fingerprint()),
            device_name: identity.device_name,
            os_version: "Windows".to_string(),
            capabilities: HostCapabilities {
                codecs: vec!["H265".to_string(), "H264".to_string()],
                max_fps: self.cfg.max_fps,
                monitors: 1,
                ..Default::default()
            },
        };

        let (ws_client, mut sig_rx) = rt.block_on(async { WsSignalingClient::connect(sig_cfg) });
        let bridge_ev = bridge.clone();
        rt.spawn(async move {
            while let Some(ev) = sig_rx.recv().await {
                match ev {
                    pc_webrtc::SignalingEvent::Registered { device_id, .. } => {
                        info!(%device_id, "Agile Capsule Remote PC registered");
                        bridge_ev.publish_service_state(RemoteServiceState::StandbyReady, None);
                    }
                    pc_webrtc::SignalingEvent::Disconnected => {
                        bridge_ev.publish_service_state(RemoteServiceState::ConnectingSignaling, None);
                    }
                    _ => {}
                }
            }
        });

        *self.bridge.lock() = Some(bridge);
        *self.auth.lock() = Some(auth_state);
        *self.runtime.lock() = Some(ActiveRuntime {
            _rt: rt,
            _ws_client: ws_client,
        });
        Ok(())
    }

    fn stop(&self) -> Result<(), String> {
        let active = self.runtime.lock().take();
        if let Some(rt) = active {
            rt._rt.shutdown_background();
        }
        if let Some(b) = self.bridge.lock().as_ref() {
            b.publish_service_state(RemoteServiceState::Stopped, None);
        }
        Ok(())
    }

    fn on_tray_action_clicked(&self, action_id: &str) {
        match action_id {
            "remote_pc.rotate_password" => {
                let _ = self.rotate_temporary_password();
            }
            "remote_pc.disconnect" => {
                let _ = self.disconnect_active_session("TRAY_DISCONNECT");
            }
            _ => {}
        }
    }

    fn rotate_temporary_password(&self) -> Result<String, String> {
        let new_pwd = HostAuthState::generate_temp_password();
        let mut guard = self.auth.lock();
        let auth = guard
            .as_mut()
            .ok_or_else(|| "plugin not started".to_string())?;
        auth.set_password(&new_pwd).map_err(|e| e.to_string())?;

        if let Some(b) = self.bridge.lock().as_ref() {
            b.notify_user_toast("远程密码已刷新", &format!("新临时密码: {new_pwd}"));
        }
        Ok(new_pwd)
    }

    fn disconnect_active_session(&self, reason: &str) -> Result<(), String> {
        if let Some(b) = self.bridge.lock().as_ref() {
            b.publish_service_state(RemoteServiceState::StandbyReady, None);
            b.notify_user_toast("远程会话已断开", reason);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{AgileCapsuleIpcBridge, CapsuleHostEvent};
    use pc_core::bridge::CapsuleDeviceIdentity;

    struct SpySink {
        events: Mutex<Vec<CapsuleHostEvent>>,
    }

    impl crate::adapter::CapsuleEventSink for SpySink {
        fn emit(&self, event: CapsuleHostEvent) {
            self.events.lock().push(event);
        }
    }

    #[test]
    fn capsule_plugin_lifecycle_and_tray_actions() {
        let sink = Arc::new(SpySink {
            events: Mutex::new(Vec::new()),
        });
        let bridge = Arc::new(AgileCapsuleIpcBridge::new(
            CapsuleDeviceIdentity {
                device_id: "dev_capsule_shared_01".to_string(),
                display_code: "111222333".to_string(),
                device_name: "CAPSULE-PC".to_string(),
                ed25519_pub_key_b64: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".to_string(),
            },
            sink.clone(),
        ));

        let plugin = P2PRemotePcPlugin::new(PluginRuntimeConfig {
            signaling_ws_url: "ws://127.0.0.1:19999/ws".to_string(),
            initial_password: Some("INIT9988".to_string()),
            max_fps: 60,
        });

        plugin.start(bridge).expect("start should succeed");
        assert_eq!(plugin.current_device_id().as_deref(), Some("dev_capsule_shared_01"));

        plugin.on_tray_action_clicked("remote_pc.rotate_password");
        plugin.on_tray_action_clicked("remote_pc.disconnect");
        plugin.stop().expect("stop should succeed");

        let events = sink.events.lock();
        assert!(events.iter().any(|e| matches!(e, CapsuleHostEvent::TrayActionsRegistered { .. })));
        assert!(events.iter().any(|e| matches!(e, CapsuleHostEvent::ToastNotification { .. })));
        assert!(matches!(
            events.last(),
            Some(CapsuleHostEvent::StateChanged {
                state: RemoteServiceState::Stopped,
                ..
            })
        ));
    }
}
