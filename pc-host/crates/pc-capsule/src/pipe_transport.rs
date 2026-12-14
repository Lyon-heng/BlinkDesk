use crate::adapter::{CapsuleEventSink, CapsuleHostEvent};
use serde::{Deserialize, Serialize};
use std::os::windows::io::AsRawHandle;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeServer};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};
use windows::core::w;
use windows::Win32::Foundation::{LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::Pipes::{
    CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::GetCurrentProcessId;

/// Commands sent from Agile Capsule host process to P2P Remote PC Agent over Named Pipe.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "cmd", content = "data")]
pub enum CapsuleInboundCommand {
    TrayActionClicked { action_id: String },
    RotatePassword,
    DisconnectSession { reason: String },
    Shutdown,
}

/// Asynchronous Windows Named Pipe sink + command receiver for `pc-agent` -> Agile Capsule IPC.
pub struct NamedPipeCapsuleBridgeClient {
    outbound_tx: mpsc::Sender<CapsuleHostEvent>,
}

impl NamedPipeCapsuleBridgeClient {
    pub fn connect_in_background(
        pipe_name: String,
        rt_handle: &tokio::runtime::Handle,
    ) -> (Self, mpsc::Receiver<CapsuleInboundCommand>) {
        let (out_tx, mut out_rx) = mpsc::channel::<CapsuleHostEvent>(128);
        let (in_tx, in_rx) = mpsc::channel::<CapsuleInboundCommand>(64);

        rt_handle.spawn(async move {
            let mut backoff_ms = 500u64;
            let mut pending_event: Option<CapsuleHostEvent> = None;

            loop {
                match ClientOptions::new().open(&pipe_name) {
                    Ok(pipe) => {
                        info!(%pipe_name, "Connected to Agile Capsule IPC Named Pipe");
                        backoff_ms = 500;
                        let (reader, mut writer) = tokio::io::split(pipe);
                        let mut lines = BufReader::new(reader).lines();

                        if let Some(ev) = pending_event.take() {
                            if write_json_line(&mut writer, &ev).await.is_err() {
                                pending_event = Some(ev);
                                continue;
                            }
                        }

                        loop {
                            tokio::select! {
                                Some(ev) = out_rx.recv() => {
                                    if write_json_line(&mut writer, &ev).await.is_err() {
                                        pending_event = Some(ev);
                                        break;
                                    }
                                }
                                line_res = lines.next_line() => {
                                    match line_res {
                                        Ok(Some(line)) => {
                                            if let Ok(cmd) = serde_json::from_str::<CapsuleInboundCommand>(&line) {
                                                let _ = in_tx.send(cmd).await;
                                            }
                                        }
                                        Ok(None) | Err(_) => {
                                            warn!(%pipe_name, "Agile Capsule Named Pipe disconnected");
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    Err(err) => {
                        debug!(%pipe_name, "Agile Capsule pipe unavailable ({err}); retrying in {backoff_ms}ms");
                        while out_rx.try_recv().is_ok() {}
                    }
                }

                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
                backoff_ms = (backoff_ms * 2).min(5000);
            }
        });

        (Self { outbound_tx: out_tx }, in_rx)
    }
}

impl CapsuleEventSink for NamedPipeCapsuleBridgeClient {
    fn emit(&self, event: CapsuleHostEvent) {
        let _ = self.outbound_tx.try_send(event);
    }
}

/// Hardened host-side Named Pipe server with restrictive SDDL DACL (SYSTEM + Admins + Owner only)
/// and peer PID verification.
pub struct NamedPipeCapsuleServer;

impl NamedPipeCapsuleServer {
    pub fn bind_first(pipe_name: &str) -> std::io::Result<NamedPipeServer> {
        let name_w: Vec<u16> = format!("{pipe_name}\0").encode_utf16().collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // Restrict access strictly to SYSTEM (SY), Built-in Administrators (BA), and Owner Rights (OW)
        let sddl = w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;OW)");

        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string()))?;

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };

            let handle = CreateNamedPipeW(
                windows::core::PCWSTR(name_w.as_ptr()),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                65536,
                65536,
                0,
                Some(&sa),
            );
            let _ = LocalFree(HLOCAL(sd.0));

            if handle.is_invalid() {
                return Err(std::io::Error::last_os_error());
            }
            NamedPipeServer::from_raw_handle(handle.0 as *mut std::ffi::c_void)
        }
    }

    /// Queries the OS for the connected Named Pipe client PID for process auditing / policy checks.
    pub fn peer_process_id(server: &NamedPipeServer) -> std::io::Result<u32> {
        let mut client_pid: u32 = 0;
        let h = HANDLE(server.as_raw_handle() as *mut _);
        unsafe {
            GetNamedPipeClientProcessId(h, &mut client_pid)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e.to_string()))?;
        }
        Ok(client_pid)
    }

    pub fn current_process_id() -> u32 {
        unsafe { GetCurrentProcessId() }
    }
}

async fn write_json_line<W: AsyncWriteExt + Unpin, T: Serialize>(
    writer: &mut W,
    msg: &T,
) -> std::io::Result<()> {
    let mut line = serde_json::to_string(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    line.push('\n');
    writer.write_all(line.as_bytes()).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::bridge::{CapsuleDeviceIdentity, RemoteServiceState};

    #[tokio::test]
    async fn bidirectional_windows_named_pipe_roundtrip() {
        let pipe_name = format!(r"\\.\pipe\agile_capsule_test_{}", std::process::id());
        let server = NamedPipeCapsuleServer::bind_first(&pipe_name).expect("bind hardened pipe");

        let (client, mut cmd_rx) =
            NamedPipeCapsuleBridgeClient::connect_in_background(pipe_name, &tokio::runtime::Handle::current());

        server.connect().await.expect("accept client");
        let peer_pid = NamedPipeCapsuleServer::peer_process_id(&server).expect("query client PID");
        assert_eq!(peer_pid, NamedPipeCapsuleServer::current_process_id());

        let (srv_reader, mut srv_writer) = tokio::io::split(server);
        let mut srv_lines = BufReader::new(srv_reader).lines();

        client.emit(CapsuleHostEvent::DeviceIdentityAnnounce {
            identity: CapsuleDeviceIdentity {
                device_id: "dev_pipe_01".to_string(),
                display_code: "123456789".to_string(),
                device_name: "TEST-HOST".to_string(),
                ed25519_pub_key_b64: "AAAA".to_string(),
            },
        });
        client.emit(CapsuleHostEvent::StateChanged {
            state: RemoteServiceState::StandbyReady,
            session: None,
        });

        let line1 = srv_lines.next_line().await.unwrap().unwrap();
        let line2 = srv_lines.next_line().await.unwrap().unwrap();
        assert!(line1.contains("DeviceIdentityAnnounce"));
        assert!(line2.contains("StandbyReady"));

        write_json_line(&mut srv_writer, &CapsuleInboundCommand::RotatePassword)
            .await
            .unwrap();
        let recv_cmd = cmd_rx.recv().await.unwrap();
        assert_eq!(recv_cmd, CapsuleInboundCommand::RotatePassword);
    }
}
