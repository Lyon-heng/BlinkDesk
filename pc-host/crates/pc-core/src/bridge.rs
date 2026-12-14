use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemoteServiceState {
    Stopped,
    ConnectingSignaling,
    StandbyReady,
    StreamingDirectLan,
    StreamingP2PStun,
    StreamingTurnRelay,
    DegradedSoftwareEncode,
    ErrorAuthLocked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CapsuleDeviceIdentity {
    pub device_id: String,
    pub display_code: String,
    pub device_name: String,
    pub ed25519_pub_key_b64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteSessionSummary {
    pub session_id: String,
    pub client_name: String,
    pub transport_mode: RemoteServiceState,
    pub rtt_ms: u32,
    pub active_codec: String,
    pub connected_at_unix: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrayMenuItem {
    pub action_id: String,
    pub label: String,
    pub enabled: bool,
    pub checked: bool,
}

/// Shared host contract implemented either by Agile Capsule host or standalone tray runner.
pub trait CapsuleHostBridge: Send + Sync {
    fn get_device_identity(&self) -> CapsuleDeviceIdentity;
    fn publish_service_state(&self, state: RemoteServiceState, session: Option<RemoteSessionSummary>);
    fn register_tray_actions(&self, actions: Vec<TrayMenuItem>);
    fn notify_user_toast(&self, title: &str, body: &str);
}

/// Lifecycle and control contract exposed by P2P Remote PC module to Agile Capsule.
pub trait RemoteDesktopModule: Send + Sync {
    fn start(&self, bridge: Arc<dyn CapsuleHostBridge>) -> Result<(), String>;
    fn stop(&self) -> Result<(), String>;
    fn on_tray_action_clicked(&self, action_id: &str);
    fn rotate_temporary_password(&self) -> Result<String, String>;
    fn disconnect_active_session(&self, reason: &str) -> Result<(), String>;
}
