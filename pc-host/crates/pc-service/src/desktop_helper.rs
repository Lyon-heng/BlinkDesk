use anyhow::{bail, Context, Result};
use pc_core::secure_desktop::win32::{
    bind_secure_desktop_pipe_instance, current_input_desktop_name, sync_thread_to_input_desktop,
    OwnedDesktop, OwnedPipeHandle,
};
use pc_core::secure_desktop::{
    SecureDesktopRequest, SecureDesktopResponse, SerializedInputEvent, SECURE_DESKTOP_PIPE_NAME,
};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::mpsc;
use std::time::Instant;
use tracing::{debug, info, warn};
use windows::core::{s, w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, ERROR_SUCCESS, HANDLE, STILL_ACTIVE};
use windows::Win32::Security::{
    AdjustTokenPrivileges, DuplicateTokenEx, LookupPrivilegeValueW, SecurityImpersonation,
    SetTokenInformation, TokenPrimary, TokenSessionId, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_ALL_ACCESS, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegQueryValueExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE,
    KEY_READ, KEY_WRITE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_VALUE_TYPE,
};
use windows::Win32::System::RemoteDesktop::{
    WTSEnumerateProcessesW, WTSFreeMemory, WTS_CURRENT_SERVER_HANDLE, WTS_PROCESS_INFOW,
};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
    TerminateProcess, WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT,
    PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    MOUSEEVENTF_MOVE, MOUSEINPUT, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};

struct CaptureJob {
    monitor_index: u8,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    compose_cursor: bool,
    reply: mpsc::SyncSender<SecureDesktopResponse>,
}

enum InputJob {
    SendInputs {
        inputs: Vec<SerializedInputEvent>,
        reply: mpsc::SyncSender<SecureDesktopResponse>,
    },
    TriggerSas {
        reply: mpsc::SyncSender<SecureDesktopResponse>,
    },
}

/// Ensures Windows Group Policy `SoftwareSASGeneration` allows `LocalSystem` services to inject
/// `Ctrl+Alt+Del` (SAS) while preserving any existing Ease-of-Access setting.
pub fn ensure_software_sas_policy() {
    let subkey = w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System");
    let value_name = w!("SoftwareSASGeneration");
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
        .is_err()
        {
            return;
        }

        let mut val: u32 = 0;
        let mut val_type = REG_VALUE_TYPE::default();
        let mut val_len = size_of::<u32>() as u32;
        let queried = RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut val_type),
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut val_len),
        );

        let desired = match queried {
            err if err == ERROR_SUCCESS && val_type == REG_DWORD => match val {
                0 => Some(1u32),
                2 => Some(3u32),
                _ => None, // Already permits services (1 or 3)
            },
            _ => Some(1u32),
        };

        if let Some(new_val) = desired {
            let bytes = new_val.to_le_bytes();
            let _ = RegSetValueExW(hkey, value_name, 0, REG_DWORD, Some(&bytes));
        }
        let _ = RegCloseKey(hkey);
    }
}

fn trigger_windows_sas() -> Result<()> {
    type SendSasFn = unsafe extern "system" fn(BOOL);
    unsafe {
        let lib = LoadLibraryW(w!("sas.dll")).context("LoadLibraryW(sas.dll) failed")?;
        let proc = GetProcAddress(lib, s!("SendSAS"))
            .context("GetProcAddress(SendSAS) failed in sas.dll")?;
        let send_sas: SendSasFn = std::mem::transmute(proc);
        send_sas(BOOL(0));
    }
    Ok(())
}

fn spawn_desktop_capture_subworker() -> mpsc::Sender<CaptureJob> {
    let (tx, rx) = mpsc::channel::<CaptureJob>();
    std::thread::Builder::new()
        .name("sec-desk-cap-worker".to_string())
        .spawn(move || {
            let gdi = pc_capture::GdiBitBltCapturer::new();
            let mut cached_name: Option<String> = None;
            let mut cached_desk: Option<OwnedDesktop> = None;
            let start = Instant::now();

            match sync_thread_to_input_desktop(&mut cached_name, &mut cached_desk) {
                Ok(name) => {
                    info!(desktop = %name, "Capture worker attached to input desktop");
                    unsafe {
                        SetThreadExecutionState(
                            ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED,
                        );
                    }
                    if !name.eq_ignore_ascii_case("Default") {
                        // Non-zero relative move wakes display from DPMS sleep without dismissing lock UI
                        let wake = [
                            INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx: 1,
                                        dy: 0,
                                        mouseData: 0,
                                        dwFlags: MOUSEEVENTF_MOVE,
                                        time: 0,
                                        dwExtraInfo: 0,
                                    },
                                },
                            },
                            INPUT {
                                r#type: INPUT_MOUSE,
                                Anonymous: INPUT_0 {
                                    mi: MOUSEINPUT {
                                        dx: -1,
                                        dy: 0,
                                        mouseData: 0,
                                        dwFlags: MOUSEEVENTF_MOVE,
                                        time: 0,
                                        dwExtraInfo: 0,
                                    },
                                },
                            },
                        ];
                        unsafe {
                            let _ = SendInput(&wake, size_of::<INPUT>() as i32);
                        }
                    }
                }
                Err(err) => {
                    warn!("Capture worker SetThreadDesktop failed: {err}");
                    while let Ok(job) = rx.recv() {
                        let _ = job.reply.send(SecureDesktopResponse::DesktopUnavailable(
                            err.to_string(),
                        ));
                    }
                    return;
                }
            }

            while let Ok(job) = rx.recv() {
                pc_capture::set_compose_cursor(job.compose_cursor);
                let (mx, my, mw, mh) = if job.width == 0 || job.height == 0 {
                    let topo = gdi.fallback_topology();
                    topo.displays
                        .iter()
                        .find(|d| d.index == job.monitor_index)
                        .or_else(|| topo.displays.first())
                        .map(|d| (d.phys_x, d.phys_y, d.phys_width, d.phys_height))
                        .unwrap_or((0, 0, 1920, 1080))
                } else {
                    (job.x, job.y, job.width, job.height)
                };

                let resp = match gdi.capture_region_detailed(job.monitor_index, mx, my, mw, mh) {
                    Ok(cpu) => SecureDesktopResponse::Frame {
                        width: cpu.width,
                        height: cpu.height,
                        timestamp_us: start.elapsed().as_micros() as u64,
                        bgra: cpu.bgra,
                    },
                    Err(err_msg) => {
                        warn!("GDI capture_region_detailed failed: {err_msg}");
                        let _ = job
                            .reply
                            .send(SecureDesktopResponse::DesktopUnavailable(err_msg));
                        break;
                    }
                };
                let _ = job.reply.send(resp);
            }
        })
        .expect("spawn desktop capture subworker");
    tx
}

fn spawn_capture_worker() -> mpsc::Sender<CaptureJob> {
    let (tx, rx) = mpsc::channel::<CaptureJob>();
    std::thread::Builder::new()
        .name("sec-desk-capture".to_string())
        .spawn(move || {
            let mut active_desktop: Option<String> = None;
            let mut worker_tx: Option<mpsc::Sender<CaptureJob>> = None;

            while let Ok(job) = rx.recv() {
                let cur_name = match current_input_desktop_name() {
                    Ok(n) => n,
                    Err(err) => {
                        warn!("OpenInputDesktop failed in capture dispatcher: {err}");
                        active_desktop = None;
                        worker_tx = None;
                        let _ = job
                            .reply
                            .send(SecureDesktopResponse::DesktopUnavailable(err.to_string()));
                        continue;
                    }
                };

                if active_desktop.as_deref() != Some(cur_name.as_str()) || worker_tx.is_none() {
                    active_desktop = Some(cur_name);
                    worker_tx = Some(spawn_desktop_capture_subworker());
                }

                if let Some(sub_tx) = worker_tx.as_ref() {
                    if let Err(mpsc::SendError(returned_job)) = sub_tx.send(job) {
                        // Subworker exited (e.g. DesktopLocked reset): respawn cleanly once.
                        let fresh = spawn_desktop_capture_subworker();
                        if let Err(mpsc::SendError(j2)) = fresh.send(returned_job) {
                            let _ = j2.reply.send(SecureDesktopResponse::DesktopUnavailable(
                                "capture worker exited".to_string(),
                            ));
                            worker_tx = None;
                        } else {
                            worker_tx = Some(fresh);
                        }
                    }
                }
            }
        })
        .expect("spawn secure desktop capture dispatcher");
    tx
}

fn to_win32_inputs(events: &[SerializedInputEvent]) -> Vec<INPUT> {
    events
        .iter()
        .map(|ev| match ev {
            SerializedInputEvent::Mouse {
                dx,
                dy,
                mouse_data,
                flags,
            } => INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: *dx,
                        dy: *dy,
                        mouseData: *mouse_data,
                        dwFlags: MOUSE_EVENT_FLAGS(*flags),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
            SerializedInputEvent::Key { vk, scan, flags } => INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(*vk),
                        wScan: *scan,
                        dwFlags: KEYBD_EVENT_FLAGS(*flags),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            },
        })
        .collect()
}

fn spawn_desktop_input_subworker() -> mpsc::Sender<InputJob> {
    let (tx, rx) = mpsc::channel::<InputJob>();
    std::thread::Builder::new()
        .name("sec-desk-in-worker".to_string())
        .spawn(move || {
            let mut cached_name: Option<String> = None;
            let mut cached_desk: Option<OwnedDesktop> = None;
            if let Err(err) = sync_thread_to_input_desktop(&mut cached_name, &mut cached_desk) {
                warn!("Input worker SetThreadDesktop failed: {err}");
                while let Ok(job) = rx.recv() {
                    let reply = match job {
                        InputJob::SendInputs { reply, .. } | InputJob::TriggerSas { reply } => reply,
                    };
                    let _ = reply.send(SecureDesktopResponse::DesktopUnavailable(err.to_string()));
                }
                return;
            }
            info!(desktop = ?cached_name, "Input worker attached to input desktop");

            while let Ok(job) = rx.recv() {
                match job {
                    InputJob::SendInputs { inputs, reply } => {
                        if inputs.is_empty() {
                            let _ = reply.send(SecureDesktopResponse::Ack);
                            continue;
                        }
                        let win_inputs = to_win32_inputs(&inputs);
                        let sent = unsafe { SendInput(&win_inputs, size_of::<INPUT>() as i32) };
                        if sent == win_inputs.len() as u32 {
                            let _ = reply.send(SecureDesktopResponse::Ack);
                        } else {
                            let err = format!(
                                "helper SendInput sent {sent}/{} events",
                                win_inputs.len()
                            );
                            warn!("{err}");
                            let _ = reply.send(SecureDesktopResponse::Error(err));
                            break;
                        }
                    }
                    InputJob::TriggerSas { reply } => {
                        let resp = match trigger_windows_sas() {
                            Ok(()) => SecureDesktopResponse::Ack,
                            Err(err) => {
                                warn!("SendSAS failed: {err}");
                                SecureDesktopResponse::Error(err.to_string())
                            }
                        };
                        let _ = reply.send(resp);
                    }
                }
            }
        })
        .expect("spawn desktop input subworker");
    tx
}

fn spawn_input_worker() -> mpsc::Sender<InputJob> {
    let (tx, rx) = mpsc::channel::<InputJob>();
    std::thread::Builder::new()
        .name("sec-desk-input".to_string())
        .spawn(move || {
            let mut active_desktop: Option<String> = None;
            let mut worker_tx: Option<mpsc::Sender<InputJob>> = None;

            while let Ok(job) = rx.recv() {
                if matches!(job, InputJob::TriggerSas { .. }) {
                    let cur = current_input_desktop_name().ok();
                    if active_desktop != cur || worker_tx.is_none() {
                        active_desktop = cur;
                        worker_tx = Some(spawn_desktop_input_subworker());
                    }
                } else {
                    let cur_name = match current_input_desktop_name() {
                        Ok(n) => n,
                        Err(err) => {
                            warn!("OpenInputDesktop failed in input dispatcher: {err}");
                            active_desktop = None;
                            worker_tx = None;
                            let reply = match job {
                                InputJob::SendInputs { reply, .. }
                                | InputJob::TriggerSas { reply } => reply,
                            };
                            let _ = reply.send(SecureDesktopResponse::DesktopUnavailable(
                                err.to_string(),
                            ));
                            continue;
                        }
                    };
                    if active_desktop.as_deref() != Some(cur_name.as_str()) || worker_tx.is_none() {
                        active_desktop = Some(cur_name);
                        worker_tx = Some(spawn_desktop_input_subworker());
                    }
                }

                if let Some(sub_tx) = worker_tx.as_ref() {
                    if let Err(mpsc::SendError(returned_job)) = sub_tx.send(job) {
                        let fresh = spawn_desktop_input_subworker();
                        if let Err(mpsc::SendError(j2)) = fresh.send(returned_job) {
                            let reply = match j2 {
                                InputJob::SendInputs { reply, .. }
                                | InputJob::TriggerSas { reply } => reply,
                            };
                            let _ = reply.send(SecureDesktopResponse::DesktopUnavailable(
                                "input worker exited".to_string(),
                            ));
                            worker_tx = None;
                        } else {
                            worker_tx = Some(fresh);
                        }
                    }
                }
            }
        })
        .expect("spawn secure desktop input dispatcher");
    tx
}

fn handle_pipe_client(
    pipe: OwnedPipeHandle,
    cap_tx: mpsc::Sender<CaptureJob>,
    in_tx: mpsc::Sender<InputJob>,
) {
    match pipe.verify_same_session_client() {
        Ok(pid) => debug!(client_pid = pid, "Accepted secure desktop pipe client"),
        Err(err) => {
            warn!("Rejected secure desktop pipe client: {err}");
            if pipe.read_request().is_ok() {
                let _ = pipe.write_response(&SecureDesktopResponse::Error(err.to_string()));
            }
            pipe.disconnect_server();
            return;
        }
    }

    loop {
        let req = match pipe.read_request() {
            Ok(r) => r,
            Err(err) => {
                debug!("Secure desktop pipe client closed/read error: {err}");
                break;
            }
        };

        let resp = match req {
            SecureDesktopRequest::Ping => {
                match pc_core::secure_desktop::win32::current_input_desktop_name() {
                    Ok(name) => SecureDesktopResponse::Pong {
                        is_secure_desktop: !name.eq_ignore_ascii_case("Default"),
                        desktop_name: name,
                    },
                    Err(e) => SecureDesktopResponse::DesktopUnavailable(e.to_string()),
                }
            }
            SecureDesktopRequest::CaptureRegion {
                monitor_index,
                x,
                y,
                width,
                height,
                compose_cursor,
            } => {
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                if cap_tx
                    .send(CaptureJob {
                        monitor_index,
                        x,
                        y,
                        width,
                        height,
                        compose_cursor,
                        reply: reply_tx,
                    })
                    .is_err()
                {
                    SecureDesktopResponse::Error("capture worker exited".to_string())
                } else {
                    reply_rx.recv().unwrap_or_else(|_| {
                        SecureDesktopResponse::Error("capture worker dropped reply".to_string())
                    })
                }
            }
            SecureDesktopRequest::SendInputs { inputs } => {
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                if in_tx
                    .send(InputJob::SendInputs {
                        inputs,
                        reply: reply_tx,
                    })
                    .is_err()
                {
                    SecureDesktopResponse::Error("input worker exited".to_string())
                } else {
                    reply_rx.recv().unwrap_or_else(|_| {
                        SecureDesktopResponse::Error("input worker dropped reply".to_string())
                    })
                }
            }
            SecureDesktopRequest::TriggerSas => {
                let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                if in_tx.send(InputJob::TriggerSas { reply: reply_tx }).is_err() {
                    SecureDesktopResponse::Error("input worker exited".to_string())
                } else {
                    reply_rx.recv().unwrap_or_else(|_| {
                        SecureDesktopResponse::Error("input worker dropped reply".to_string())
                    })
                }
            }
        };

        if let Err(err) = pipe.write_response(&resp) {
            warn!("Secure desktop pipe write_response failed: {err}");
            break;
        }
    }

    pipe.disconnect_server();
}

/// Entry point for `pc-service.exe --desktop-helper` running as `LocalSystem` in the active console session.
pub fn run_desktop_helper() -> Result<()> {
    std::panic::set_hook(Box::new(|panic_info| {
        tracing::error!("pc-service --desktop-helper panic: {panic_info}");
    }));
    pc_input::enable_per_monitor_v2_dpi_awareness();
    info!("BlinkDesk Secure Desktop helper starting");

    let cap_tx = spawn_capture_worker();
    let in_tx = spawn_input_worker();

    let mut first_instance = true;
    loop {
        let server = match bind_secure_desktop_pipe_instance(SECURE_DESKTOP_PIPE_NAME, first_instance)
        {
            Ok(s) => {
                first_instance = false;
                s
            }
            Err(err) => {
                warn!("Failed to create secure desktop pipe instance: {err}");
                std::thread::sleep(std::time::Duration::from_millis(500));
                continue;
            }
        };

        if let Err(err) = server.connect_server() {
            debug!("ConnectNamedPipe failed: {err}");
            continue;
        }

        let cap_c = cap_tx.clone();
        let in_c = in_tx.clone();
        std::thread::spawn(move || handle_pipe_client(server, cap_c, in_c));
    }
}

pub struct DesktopHelperChild {
    process: HANDLE,
    _job: HANDLE,
    pub session_id: u32,
}

unsafe impl Send for DesktopHelperChild {}

impl DesktopHelperChild {
    pub fn is_alive(&self) -> bool {
        if self.process.is_invalid() {
            return false;
        }
        let mut code = 0u32;
        unsafe { GetExitCodeProcess(self.process, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32 }
    }

    pub fn terminate_and_wait(&mut self) {
        if !self.process.is_invalid() {
            unsafe {
                let _ = TerminateProcess(self.process, 0);
                let _ = WaitForSingleObject(self.process, 3000);
                let _ = CloseHandle(self.process);
            }
            self.process = HANDLE::default();
        }
        if !self._job.is_invalid() {
            unsafe {
                let _ = CloseHandle(self._job);
            }
            self._job = HANDLE::default();
        }
    }
}

impl Drop for DesktopHelperChild {
    fn drop(&mut self) {
        self.terminate_and_wait();
    }
}

fn enable_privilege(token: HANDLE, name: PCWSTR) {
    unsafe {
        let mut luid = Default::default();
        if LookupPrivilegeValueW(None, name, &mut luid).is_ok() {
            let tp = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
    }
}

pub fn find_pid_in_session(session_id: u32, exe_name: &str) -> Option<u32> {
    unsafe {
        let mut ptr: *mut WTS_PROCESS_INFOW = std::ptr::null_mut();
        let mut count: u32 = 0;
        if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut ptr, &mut count).is_err()
            || ptr.is_null()
        {
            return None;
        }
        let entries = std::slice::from_raw_parts(ptr, count as usize);
        let pid = entries.iter().find_map(|info| {
            if info.SessionId != session_id || info.pProcessName.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *info.pProcessName.0.add(len) != 0 {
                len += 1;
            }
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                info.pProcessName.0,
                len,
            ));
            if name.eq_ignore_ascii_case(exe_name) {
                Some(info.ProcessId)
            } else {
                None
            }
        });
        WTSFreeMemory(ptr as *mut _);
        pid
    }
}

fn duplicate_winlogon_primary_token(session_id: u32) -> Option<HANDLE> {
    unsafe {
        let pid = find_pid_in_session(session_id, "winlogon.exe")?;
        let proc_h = OpenProcess(PROCESS_QUERY_INFORMATION, false, pid).ok()?;
        let mut tok = HANDLE::default();
        let tok_res = OpenProcessToken(
            proc_h,
            TOKEN_ALL_ACCESS | TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut tok,
        );
        let _ = CloseHandle(proc_h);
        if tok_res.is_err() {
            return None;
        }
        let mut primary = HANDLE::default();
        let dup_res = DuplicateTokenEx(
            tok,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        );
        let _ = CloseHandle(tok);
        if dup_res.is_ok() {
            Some(primary)
        } else {
            None
        }
    }
}

/// Spawns `pc-service.exe --desktop-helper` in `session_id` using `winlogon.exe`'s interactive
/// `LocalSystem` primary token (falling back to Session 0 `LocalSystem` token with `TokenSessionId`)
/// so it can switch between `WinSta0\Default` and `WinSta0\Winlogon`.
pub fn spawn_desktop_helper_in_session(
    service_exe: &Path,
    session_id: u32,
) -> Result<DesktopHelperChild> {
    if !service_exe.exists() {
        bail!("service executable not found: {}", service_exe.display());
    }

    unsafe {
        let mut self_token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ALL_ACCESS | TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut self_token,
        )
        .context("OpenProcessToken(GetCurrentProcess)")?;

        enable_privilege(self_token, w!("SeTcbPrivilege"));
        enable_privilege(self_token, w!("SeAssignPrimaryTokenPrivilege"));
        enable_privilege(self_token, w!("SeIncreaseQuotaPrivilege"));

        let primary_token = if let Some(wl_tok) = duplicate_winlogon_primary_token(session_id) {
            let _ = CloseHandle(self_token);
            info!(session_id, "Using winlogon.exe primary token for desktop helper");
            wl_tok
        } else {
            let mut fallback_tok = HANDLE::default();
            let dup_res = DuplicateTokenEx(
                self_token,
                TOKEN_ALL_ACCESS,
                None,
                SecurityImpersonation,
                TokenPrimary,
                &mut fallback_tok,
            );
            let _ = CloseHandle(self_token);
            dup_res.context("DuplicateTokenEx(LocalSystem)")?;
            if let Err(err) = SetTokenInformation(
                fallback_tok,
                TokenSessionId,
                &session_id as *const u32 as *const c_void,
                size_of::<u32>() as u32,
            ) {
                let _ = CloseHandle(fallback_tok);
                return Err(anyhow::anyhow!(
                    "SetTokenInformation(TokenSessionId={session_id}) failed: {err}"
                ));
            }
            fallback_tok
        };

        let mut env_block: *mut c_void = std::ptr::null_mut();
        let _ = CreateEnvironmentBlock(&mut env_block, primary_token, false);

        let mut desktop_w: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
        let mut cmd_w: Vec<u16> = format!("\"{}\" --desktop-helper\0", service_exe.display())
            .encode_utf16()
            .collect();

        let mut si = STARTUPINFOW::default();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        si.lpDesktop = PWSTR(desktop_w.as_mut_ptr());
        let mut pi = PROCESS_INFORMATION::default();

        let job = CreateJobObjectW(None, None).unwrap_or_default();
        if !job.is_invalid() {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const c_void,
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
        }

        let create_res = CreateProcessAsUserW(
            primary_token,
            PCWSTR::null(),
            PWSTR(cmd_w.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
            if env_block.is_null() { None } else { Some(env_block) },
            PCWSTR::null(),
            &si,
            &mut pi,
        );

        if !env_block.is_null() {
            let _ = DestroyEnvironmentBlock(env_block);
        }
        let _ = CloseHandle(primary_token);

        if let Err(err) = create_res {
            if !job.is_invalid() {
                let _ = CloseHandle(job);
            }
            return Err(anyhow::anyhow!(
                "CreateProcessAsUserW(--desktop-helper, session={session_id}) failed: {err}"
            ));
        }

        if !job.is_invalid() {
            let _ = AssignProcessToJobObject(job, pi.hProcess);
        }
        let _ = CloseHandle(pi.hThread);

        Ok(DesktopHelperChild {
            process: pi.hProcess,
            _job: job,
            session_id,
        })
    }
}
