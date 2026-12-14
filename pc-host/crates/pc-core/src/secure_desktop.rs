use bytes::{Buf, BufMut, BytesMut};
use std::io;

pub const SECURE_DESKTOP_PIPE_NAME: &str = r"\\.\pipe\blinkdesk_secure_desktop";

const MAX_REQUEST_BYTES: usize = 1024 * 1024;
const MAX_RESPONSE_BYTES: usize = 64 * 1024 * 1024;

const REQ_PING: u8 = 1;
const REQ_CAPTURE_REGION: u8 = 2;
const REQ_SEND_INPUTS: u8 = 3;
const REQ_TRIGGER_SAS: u8 = 4;

const RESP_PONG: u8 = 1;
const RESP_FRAME: u8 = 2;
const RESP_ACK: u8 = 3;
const RESP_UNAVAILABLE: u8 = 4;
const RESP_ERROR: u8 = 5;

const INPUT_KIND_MOUSE: u8 = 1;
const INPUT_KIND_KEY: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SerializedInputEvent {
    Mouse {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        flags: u32,
    },
    Key {
        vk: u16,
        scan: u16,
        flags: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecureDesktopRequest {
    Ping,
    CaptureRegion {
        monitor_index: u8,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        compose_cursor: bool,
    },
    SendInputs {
        inputs: Vec<SerializedInputEvent>,
    },
    TriggerSas,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecureDesktopResponse {
    Pong {
        is_secure_desktop: bool,
        desktop_name: String,
    },
    Frame {
        width: u32,
        height: u32,
        timestamp_us: u64,
        bgra: Vec<u8>,
    },
    Ack,
    DesktopUnavailable(String),
    Error(String),
}

impl SecureDesktopRequest {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut buf = BytesMut::new();
        match self {
            Self::Ping => {
                buf.put_u8(REQ_PING);
            }
            Self::CaptureRegion {
                monitor_index,
                x,
                y,
                width,
                height,
                compose_cursor,
            } => {
                buf.put_u8(REQ_CAPTURE_REGION);
                buf.put_u8(*monitor_index);
                buf.put_i32_le(*x);
                buf.put_i32_le(*y);
                buf.put_u32_le(*width);
                buf.put_u32_le(*height);
                buf.put_u8(u8::from(*compose_cursor));
            }
            Self::SendInputs { inputs } => {
                if inputs.len() > 4096 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "too many input events in single batch",
                    ));
                }
                buf.put_u8(REQ_SEND_INPUTS);
                buf.put_u32_le(inputs.len() as u32);
                for ev in inputs {
                    match ev {
                        SerializedInputEvent::Mouse {
                            dx,
                            dy,
                            mouse_data,
                            flags,
                        } => {
                            buf.put_u8(INPUT_KIND_MOUSE);
                            buf.put_i32_le(*dx);
                            buf.put_i32_le(*dy);
                            buf.put_u32_le(*mouse_data);
                            buf.put_u32_le(*flags);
                        }
                        SerializedInputEvent::Key { vk, scan, flags } => {
                            buf.put_u8(INPUT_KIND_KEY);
                            buf.put_u16_le(*vk);
                            buf.put_u16_le(*scan);
                            buf.put_u32_le(*flags);
                        }
                    }
                }
            }
            Self::TriggerSas => {
                buf.put_u8(REQ_TRIGGER_SAS);
            }
        }
        Ok(buf.to_vec())
    }

    pub fn decode(mut raw: &[u8]) -> io::Result<Self> {
        if raw.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty request"));
        }
        let op = raw.get_u8();
        match op {
            REQ_PING => Ok(Self::Ping),
            REQ_CAPTURE_REGION => {
                if raw.remaining() < 18 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated CaptureRegion request",
                    ));
                }
                let monitor_index = raw.get_u8();
                let x = raw.get_i32_le();
                let y = raw.get_i32_le();
                let width = raw.get_u32_le();
                let height = raw.get_u32_le();
                let compose_cursor = raw.get_u8() != 0;
                Ok(Self::CaptureRegion {
                    monitor_index,
                    x,
                    y,
                    width,
                    height,
                    compose_cursor,
                })
            }
            REQ_SEND_INPUTS => {
                if raw.remaining() < 4 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated SendInputs count",
                    ));
                }
                let count = raw.get_u32_le() as usize;
                if count > 4096 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "excessive SendInputs count",
                    ));
                }
                let mut inputs = Vec::with_capacity(count);
                for _ in 0..count {
                    if raw.is_empty() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "truncated input event",
                        ));
                    }
                    let kind = raw.get_u8();
                    match kind {
                        INPUT_KIND_MOUSE => {
                            if raw.remaining() < 16 {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "truncated mouse event",
                                ));
                            }
                            let dx = raw.get_i32_le();
                            let dy = raw.get_i32_le();
                            let mouse_data = raw.get_u32_le();
                            let flags = raw.get_u32_le();
                            inputs.push(SerializedInputEvent::Mouse {
                                dx,
                                dy,
                                mouse_data,
                                flags,
                            });
                        }
                        INPUT_KIND_KEY => {
                            if raw.remaining() < 8 {
                                return Err(io::Error::new(
                                    io::ErrorKind::InvalidData,
                                    "truncated key event",
                                ));
                            }
                            let vk = raw.get_u16_le();
                            let scan = raw.get_u16_le();
                            let flags = raw.get_u32_le();
                            inputs.push(SerializedInputEvent::Key { vk, scan, flags });
                        }
                        other => {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!("unknown input kind {other}"),
                            ));
                        }
                    }
                }
                Ok(Self::SendInputs { inputs })
            }
            REQ_TRIGGER_SAS => Ok(Self::TriggerSas),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown secure desktop request opcode {other}"),
            )),
        }
    }
}

impl SecureDesktopResponse {
    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut buf = BytesMut::new();
        match self {
            Self::Pong {
                is_secure_desktop,
                desktop_name,
            } => {
                let bytes = desktop_name.as_bytes();
                buf.put_u8(RESP_PONG);
                buf.put_u8(u8::from(*is_secure_desktop));
                buf.put_u32_le(bytes.len() as u32);
                buf.extend_from_slice(bytes);
            }
            Self::Frame {
                width,
                height,
                timestamp_us,
                bgra,
            } => {
                buf.reserve(1 + 16 + bgra.len());
                buf.put_u8(RESP_FRAME);
                buf.put_u32_le(*width);
                buf.put_u32_le(*height);
                buf.put_u64_le(*timestamp_us);
                buf.put_u32_le(bgra.len() as u32);
                buf.extend_from_slice(bgra);
            }
            Self::Ack => {
                buf.put_u8(RESP_ACK);
            }
            Self::DesktopUnavailable(msg) => {
                let bytes = msg.as_bytes();
                buf.put_u8(RESP_UNAVAILABLE);
                buf.put_u32_le(bytes.len() as u32);
                buf.extend_from_slice(bytes);
            }
            Self::Error(msg) => {
                let bytes = msg.as_bytes();
                buf.put_u8(RESP_ERROR);
                buf.put_u32_le(bytes.len() as u32);
                buf.extend_from_slice(bytes);
            }
        }
        Ok(buf.to_vec())
    }

    pub fn decode(mut raw: &[u8]) -> io::Result<Self> {
        if raw.is_empty() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "empty response"));
        }
        let op = raw.get_u8();
        match op {
            RESP_PONG => {
                if raw.remaining() < 5 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated Pong response",
                    ));
                }
                let is_secure_desktop = raw.get_u8() != 0;
                let len = raw.get_u32_le() as usize;
                if raw.remaining() < len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated Pong name",
                    ));
                }
                let desktop_name = String::from_utf8_lossy(&raw[..len]).into_owned();
                Ok(Self::Pong {
                    is_secure_desktop,
                    desktop_name,
                })
            }
            RESP_FRAME => {
                if raw.remaining() < 20 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated Frame header",
                    ));
                }
                let width = raw.get_u32_le();
                let height = raw.get_u32_le();
                let timestamp_us = raw.get_u64_le();
                let len = raw.get_u32_le() as usize;
                if len > MAX_RESPONSE_BYTES || raw.remaining() < len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid Frame payload length",
                    ));
                }
                Ok(Self::Frame {
                    width,
                    height,
                    timestamp_us,
                    bgra: raw[..len].to_vec(),
                })
            }
            RESP_ACK => Ok(Self::Ack),
            RESP_UNAVAILABLE | RESP_ERROR => {
                if raw.remaining() < 4 {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "truncated error message len",
                    ));
                }
                let len = raw.get_u32_le() as usize;
                if len > MAX_REQUEST_BYTES || raw.remaining() < len {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid error message len",
                    ));
                }
                let msg = String::from_utf8_lossy(&raw[..len]).into_owned();
                if op == RESP_UNAVAILABLE {
                    Ok(Self::DesktopUnavailable(msg))
                } else {
                    Ok(Self::Error(msg))
                }
            }
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unknown secure desktop response opcode {other}"),
            )),
        }
    }
}

#[cfg(windows)]
pub mod win32 {
    use super::*;
    use std::ffi::c_void;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, GetLastError, LocalFree, ERROR_ACCESS_DENIED, ERROR_PIPE_CONNECTED, HANDLE,
        HLOCAL, INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL,
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
        OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
    };
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
        WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, SetThreadDesktop,
        DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, HDESK, UOI_NAME,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const DESKTOP_READOBJECTS: u32 = 0x0001;
    const DESKTOP_CREATEWINDOW: u32 = 0x0002;
    const DESKTOP_CREATEMENU: u32 = 0x0004;
    const DESKTOP_HOOKCONTROL: u32 = 0x0008;
    const DESKTOP_WRITEOBJECTS: u32 = 0x0080;
    const DESKTOP_SWITCHDESKTOP: u32 = 0x0100;
    const DESKTOP_GENERIC_ALL_RIGHTS: u32 = DESKTOP_READOBJECTS
        | DESKTOP_CREATEWINDOW
        | DESKTOP_CREATEMENU
        | DESKTOP_HOOKCONTROL
        | DESKTOP_WRITEOBJECTS
        | DESKTOP_SWITCHDESKTOP;

    pub struct OwnedDesktop(HDESK);

    // SAFETY: HDESK is a Win32 kernel handle wrapped for exclusive ownership on a dedicated worker thread.
    unsafe impl Send for OwnedDesktop {}

    impl Drop for OwnedDesktop {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseDesktop(self.0);
                }
            }
        }
    }

    pub fn query_desktop_name(hdesk: HDESK) -> io::Result<String> {
        let mut buf = [0u16; 128];
        let mut needed: u32 = 0;
        let ok = unsafe {
            GetUserObjectInformationW(
                HANDLE(hdesk.0),
                UOI_NAME,
                Some(buf.as_mut_ptr() as *mut c_void),
                (buf.len() * std::mem::size_of::<u16>()) as u32,
                Some(&mut needed),
            )
        };
        if ok.is_err() {
            return Err(io::Error::last_os_error());
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(String::from_utf16_lossy(&buf[..end]))
    }

    /// Queries the current input desktop name if accessible to the caller.
    pub fn current_input_desktop_name() -> io::Result<String> {
        let hdesk = unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS),
            )
        }
        .map_err(|_| io::Error::last_os_error())?;
        let name = query_desktop_name(hdesk);
        unsafe {
            let _ = CloseDesktop(hdesk);
        }
        name
    }

    /// Returns `true` when the active console input desktop is `Winlogon` / UAC / locked
    /// (either `OpenInputDesktop` returns `ERROR_ACCESS_DENIED` to a non-SYSTEM caller, or its name
    /// is not `"Default"`).
    pub fn is_input_desktop_locked_or_secure() -> bool {
        match unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS),
            )
        } {
            Ok(hdesk) => {
                let name = query_desktop_name(hdesk);
                unsafe {
                    let _ = CloseDesktop(hdesk);
                }
                match name {
                    Ok(n) => !n.eq_ignore_ascii_case("Default"),
                    Err(_) => true,
                }
            }
            Err(_) => {
                let err = unsafe { GetLastError() };
                err == ERROR_ACCESS_DENIED || err.0 != 0
            }
        }
    }

    /// Returns `true` if the `blinkdesk_secure_desktop` named pipe is currently hosted by `pc-service`.
    pub fn is_secure_desktop_pipe_available() -> bool {
        let name_w: Vec<u16> = format!("{SECURE_DESKTOP_PIPE_NAME}\0").encode_utf16().collect();
        unsafe {
            if WaitNamedPipeW(PCWSTR(name_w.as_ptr()), 1).as_bool() {
                return true;
            }
            let err = GetLastError();
            // ERROR_SEM_TIMEOUT (121) or ERROR_PIPE_BUSY (231) means the pipe exists, just busy.
            err.0 == 121 || err.0 == 231
        }
    }

    /// Switches a windowless worker thread to the current console input desktop (`Default` or `Winlogon`).
    pub fn sync_thread_to_input_desktop(
        cached_name: &mut Option<String>,
        cached_desk: &mut Option<OwnedDesktop>,
    ) -> io::Result<String> {
        let hdesk = unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(0x000F_01FF), // DESKTOP_ALL_ACCESS
            )
            .or_else(|_| {
                OpenInputDesktop(
                    DESKTOP_CONTROL_FLAGS(0),
                    false,
                    DESKTOP_ACCESS_FLAGS(DESKTOP_GENERIC_ALL_RIGHTS),
                )
            })
            .or_else(|_| {
                OpenInputDesktop(
                    DESKTOP_CONTROL_FLAGS(0),
                    false,
                    DESKTOP_ACCESS_FLAGS(0x0200_0000), // MAXIMUM_ALLOWED
                )
            })
        }
        .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;
        let name = match query_desktop_name(hdesk) {
            Ok(n) => n,
            Err(e) => {
                unsafe {
                    let _ = CloseDesktop(hdesk);
                }
                return Err(e);
            }
        };

        if cached_name.as_deref() == Some(name.as_str()) {
            unsafe {
                let _ = CloseDesktop(hdesk);
            }
            return Ok(name);
        }

        if let Err(e) = unsafe { SetThreadDesktop(hdesk) } {
            unsafe {
                let _ = CloseDesktop(hdesk);
            }
            return Err(io::Error::new(io::ErrorKind::Other, e.to_string()));
        }

        // Replace only after SetThreadDesktop succeeds so the old desktop handle closes safely.
        *cached_desk = Some(OwnedDesktop(hdesk));
        *cached_name = Some(name.clone());
        Ok(name)
    }

    pub struct OwnedPipeHandle(HANDLE);

    // SAFETY: Win32 pipe HANDLE transferred exclusively between owning threads.
    unsafe impl Send for OwnedPipeHandle {}

    impl Drop for OwnedPipeHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    impl OwnedPipeHandle {
        pub fn disconnect_server(&self) {
            unsafe {
                let _ = FlushFileBuffers(self.0);
                let _ = DisconnectNamedPipe(self.0);
            }
        }

        pub fn connect_server(&self) -> io::Result<()> {
            let res = unsafe { ConnectNamedPipe(self.0, None) };
            match res {
                Ok(()) => Ok(()),
                Err(e) => {
                    if unsafe { GetLastError() } == ERROR_PIPE_CONNECTED {
                        Ok(())
                    } else {
                        Err(io::Error::new(io::ErrorKind::Other, e.to_string()))
                    }
                }
            }
        }

        pub fn verify_same_session_client(&self) -> io::Result<u32> {
            let mut client_pid = 0u32;
            unsafe {
                GetNamedPipeClientProcessId(self.0, &mut client_pid)
                    .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;
            }
            let mut client_session = 0u32;
            let mut self_session = 0u32;
            unsafe {
                ProcessIdToSessionId(client_pid, &mut client_session)
                    .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;
                ProcessIdToSessionId(GetCurrentProcessId(), &mut self_session)
                    .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;
            }
            if client_session == self_session {
                return Ok(client_pid);
            }
            if client_session == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("rejecting Session 0 pipe client pid={client_pid}"),
                ));
            }
            // Allow BlinkDesk host processes across interactive/disconnected sessions
            // (e.g. pc-agent in an RDP/switched session querying the console Winlogon helper).
            let allowed_exe = unsafe {
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, client_pid)
                    .ok()
                    .and_then(|proc_h| {
                        let mut buf = [0u16; 512];
                        let mut len = buf.len() as u32;
                        let ok = QueryFullProcessImageNameW(
                            proc_h,
                            PROCESS_NAME_WIN32,
                            windows::core::PWSTR(buf.as_mut_ptr()),
                            &mut len,
                        )
                        .is_ok();
                        let _ = CloseHandle(proc_h);
                        if ok {
                            let path = String::from_utf16_lossy(&buf[..len as usize]);
                            let lower = path.to_ascii_lowercase();
                            Some(
                                lower.ends_with("\\pc-agent.exe")
                                    || lower.ends_with("\\p2premotepc.exe"),
                            )
                        } else {
                            None
                        }
                    })
                    .unwrap_or(false)
            };
            if allowed_exe {
                return Ok(client_pid);
            }
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "rejecting cross-session pipe client pid={client_pid} session={client_session} (expected {self_session})"
                ),
            ))
        }

        fn read_exact_bytes(&self, mut dst: &mut [u8]) -> io::Result<()> {
            while !dst.is_empty() {
                let mut read = 0u32;
                let res = unsafe { ReadFile(self.0, Some(dst), Some(&mut read), None) };
                if let Err(e) = res {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, e.to_string()));
                }
                if read == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "pipe closed by peer",
                    ));
                }
                dst = &mut dst[read as usize..];
            }
            Ok(())
        }

        fn write_all_bytes(&self, mut src: &[u8]) -> io::Result<()> {
            while !src.is_empty() {
                let mut written = 0u32;
                let res = unsafe { WriteFile(self.0, Some(src), Some(&mut written), None) };
                if let Err(e) = res {
                    return Err(io::Error::new(io::ErrorKind::BrokenPipe, e.to_string()));
                }
                if written == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "pipe wrote 0 bytes",
                    ));
                }
                src = &src[written as usize..];
            }
            Ok(())
        }

        pub fn write_frame(&self, payload: &[u8]) -> io::Result<()> {
            let len = u32::try_from(payload.len())
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame too large"))?;
            self.write_all_bytes(&len.to_le_bytes())?;
            self.write_all_bytes(payload)
        }

        pub fn read_frame(&self, max_len: usize) -> io::Result<Vec<u8>> {
            let mut len_buf = [0u8; 4];
            self.read_exact_bytes(&mut len_buf)?;
            let len = u32::from_le_bytes(len_buf) as usize;
            if len == 0 || len > max_len {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid frame length {len} (max {max_len})"),
                ));
            }
            let mut payload = vec![0u8; len];
            self.read_exact_bytes(&mut payload)?;
            Ok(payload)
        }

        pub fn read_request(&self) -> io::Result<SecureDesktopRequest> {
            let raw = self.read_frame(MAX_REQUEST_BYTES)?;
            SecureDesktopRequest::decode(&raw)
        }

        pub fn write_response(&self, resp: &SecureDesktopResponse) -> io::Result<()> {
            let raw = resp.encode()?;
            self.write_frame(&raw)
        }
    }

    pub fn bind_secure_desktop_pipe_instance(
        pipe_name: &str,
        first_instance: bool,
    ) -> io::Result<OwnedPipeHandle> {
        let name_w: Vec<u16> = format!("{pipe_name}\0").encode_utf16().collect();
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // Allow SYSTEM (SY), Built-in Administrators (BA), and Interactive users (IU) on local desktop.
        let sddl = w!("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;IU)");
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl,
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
            .map_err(|e| io::Error::new(io::ErrorKind::PermissionDenied, e.to_string()))?;

            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };

            let open_mode = if first_instance {
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                PIPE_ACCESS_DUPLEX
            };

            let handle = CreateNamedPipeW(
                PCWSTR(name_w.as_ptr()),
                open_mode,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                PIPE_UNLIMITED_INSTANCES,
                256 * 1024,
                256 * 1024,
                2000,
                Some(&sa),
            );
            let _ = LocalFree(HLOCAL(sd.0));

            if handle.is_invalid() {
                return Err(io::Error::last_os_error());
            }
            Ok(OwnedPipeHandle(handle))
        }
    }

    pub fn connect_secure_desktop_pipe(
        pipe_name: &str,
        wait_timeout_ms: u32,
    ) -> io::Result<OwnedPipeHandle> {
        let name_w: Vec<u16> = format!("{pipe_name}\0").encode_utf16().collect();
        unsafe {
            let handle = CreateFileW(
                PCWSTR(name_w.as_ptr()),
                FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            );
            match handle {
                Ok(h) if h != INVALID_HANDLE_VALUE => return Ok(OwnedPipeHandle(h)),
                _ => {}
            }
            if wait_timeout_ms > 0 {
                let _ = WaitNamedPipeW(PCWSTR(name_w.as_ptr()), wait_timeout_ms);
                let h = CreateFileW(
                    PCWSTR(name_w.as_ptr()),
                    FILE_GENERIC_READ.0 | FILE_GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
                .map_err(|_| io::Error::last_os_error())?;
                if h == INVALID_HANDLE_VALUE {
                    return Err(io::Error::last_os_error());
                }
                return Ok(OwnedPipeHandle(h));
            }
            Err(io::Error::last_os_error())
        }
    }

    pub struct SecureDesktopPipeClient {
        pipe_name: String,
        conn: Option<OwnedPipeHandle>,
    }

    impl SecureDesktopPipeClient {
        pub fn new(pipe_name: impl Into<String>) -> Self {
            Self {
                pipe_name: pipe_name.into(),
                conn: None,
            }
        }

        pub fn request(&mut self, req: &SecureDesktopRequest) -> io::Result<SecureDesktopResponse> {
            let encoded = req.encode()?;
            let mut last_err: Option<io::Error> = None;
            for _attempt in 0..2 {
                if self.conn.is_none() {
                    self.conn = Some(connect_secure_desktop_pipe(&self.pipe_name, 150)?);
                }
                let pipe = self.conn.as_ref().expect("pipe connected");
                match pipe.write_frame(&encoded) {
                    Ok(()) => match pipe.read_frame(MAX_RESPONSE_BYTES) {
                        Ok(raw) => return SecureDesktopResponse::decode(&raw),
                        Err(e) => {
                            last_err = Some(io::Error::new(
                                e.kind(),
                                format!("pipe read_frame failed: {e}"),
                            ));
                        }
                    },
                    Err(e) => {
                        last_err = Some(io::Error::new(
                            e.kind(),
                            format!("pipe write_frame failed: {e}"),
                        ));
                    }
                }
                self.conn = None;
            }
            Err(last_err.unwrap_or_else(|| {
                io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "secure desktop pipe request failed",
                )
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_response_roundtrip() {
        let reqs = [
            SecureDesktopRequest::Ping,
            SecureDesktopRequest::CaptureRegion {
                monitor_index: 1,
                x: -1920,
                y: 0,
                width: 1920,
                height: 1080,
                compose_cursor: true,
            },
            SecureDesktopRequest::SendInputs {
                inputs: vec![
                    SerializedInputEvent::Mouse {
                        dx: 32768,
                        dy: 16384,
                        mouse_data: 0,
                        flags: 0x8001,
                    },
                    SerializedInputEvent::Key {
                        vk: 0x41,
                        scan: 0x1e,
                        flags: 0,
                    },
                ],
            },
            SecureDesktopRequest::TriggerSas,
        ];
        for r in reqs {
            let raw = r.encode().unwrap();
            let dec = SecureDesktopRequest::decode(&raw).unwrap();
            assert_eq!(r, dec);
        }

        let resps = [
            SecureDesktopResponse::Pong {
                is_secure_desktop: true,
                desktop_name: "Winlogon".to_string(),
            },
            SecureDesktopResponse::Frame {
                width: 2,
                height: 2,
                timestamp_us: 123456,
                bgra: vec![1, 2, 3, 4, 5, 6, 7, 8],
            },
            SecureDesktopResponse::Ack,
            SecureDesktopResponse::DesktopUnavailable("locked".to_string()),
            SecureDesktopResponse::Error("boom".to_string()),
        ];
        for resp in resps {
            let raw = resp.encode().unwrap();
            let dec = SecureDesktopResponse::decode(&raw).unwrap();
            assert_eq!(resp, dec);
        }
    }

    #[cfg(windows)]
    #[test]
    fn named_pipe_roundtrip_same_session() {
        let pipe_name = format!(r"\\.\pipe\blinkdesk_sec_test_{}", std::process::id());
        let server = win32::bind_secure_desktop_pipe_instance(&pipe_name, true).unwrap();

        let srv_thread = std::thread::spawn(move || {
            server.connect_server().unwrap();
            let _pid = server.verify_same_session_client().unwrap();
            let req = server.read_request().unwrap();
            assert_eq!(req, SecureDesktopRequest::Ping);
            server
                .write_response(&SecureDesktopResponse::Pong {
                    is_secure_desktop: false,
                    desktop_name: "Default".to_string(),
                })
                .unwrap();
        });

        let mut client = win32::SecureDesktopPipeClient::new(pipe_name);
        let resp = client.request(&SecureDesktopRequest::Ping).unwrap();
        assert_eq!(
            resp,
            SecureDesktopResponse::Pong {
                is_secure_desktop: false,
                desktop_name: "Default".to_string(),
            }
        );
        srv_thread.join().unwrap();
    }
}
