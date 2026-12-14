use crate::bridge::{RemoteServiceState, RemoteSessionSummary};
use serde::{Deserialize, Serialize};

pub const PIPE_NAME: &str = r"\\.\pipe\agile_remote_pc_ipc";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum AgentToServiceMsg {
    AgentReady {
        pid: u32,
        session_id: u32,
        device_id: String,
    },
    StateHeartbeat {
        state: RemoteServiceState,
        active_session: Option<RemoteSessionSummary>,
        display_code: Option<String>,
    },
    RequestDesktopSwitch {
        target_desktop: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum ServiceToAgentMsg {
    SessionChanged {
        active_console_session_id: u32,
        is_locked: bool,
    },
    RotatePasswordCommand,
    DisconnectSessionCommand {
        reason: String,
    },
    ShutdownAgent,
}
