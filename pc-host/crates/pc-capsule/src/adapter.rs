use parking_lot::Mutex;
use pc_core::bridge::{
    CapsuleDeviceIdentity, CapsuleHostBridge, RemoteServiceState, RemoteSessionSummary, TrayMenuItem,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const CAPSULE_HOST_PIPE: &str = r"\\.\pipe\agile_capsule_host_bus";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload")]
pub enum CapsuleHostEvent {
    DeviceIdentityAnnounce {
        identity: CapsuleDeviceIdentity,
    },
    DisplayCodeUpdated {
        display_code: String,
    },
    StateChanged {
        state: RemoteServiceState,
        session: Option<RemoteSessionSummary>,
    },
    TrayActionsRegistered {
        actions: Vec<TrayMenuItem>,
    },
    ToastNotification {
        title: String,
        body: String,
    },
}

/// Sink trait allowing Agile Capsule host (Named Pipe, FFI callback, or test spy)
/// to receive events from the P2P Remote PC module.
pub trait CapsuleEventSink: Send + Sync {
    fn emit(&self, event: CapsuleHostEvent);
}

/// CapsuleHostBridge implementation wired into Agile Capsule's shared tray, daemon state,
/// and device identity manager.
pub struct AgileCapsuleIpcBridge {
    identity: Mutex<CapsuleDeviceIdentity>,
    sink: Arc<dyn CapsuleEventSink>,
}

impl AgileCapsuleIpcBridge {
    pub fn new(identity: CapsuleDeviceIdentity, sink: Arc<dyn CapsuleEventSink>) -> Self {
        Self {
            identity: Mutex::new(identity),
            sink,
        }
    }
}

impl CapsuleHostBridge for AgileCapsuleIpcBridge {
    fn get_device_identity(&self) -> CapsuleDeviceIdentity {
        self.identity.lock().clone()
    }

    fn publish_service_state(&self, state: RemoteServiceState, session: Option<RemoteSessionSummary>) {
        self.sink.emit(CapsuleHostEvent::StateChanged { state, session });
    }

    fn register_tray_actions(&self, actions: Vec<TrayMenuItem>) {
        self.sink
            .emit(CapsuleHostEvent::TrayActionsRegistered { actions });
    }

    fn notify_user_toast(&self, title: &str, body: &str) {
        self.sink.emit(CapsuleHostEvent::ToastNotification {
            title: title.to_string(),
            body: body.to_string(),
        });
    }
}
