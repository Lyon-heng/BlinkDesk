mod desktop_helper;

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::sync::mpsc;
use std::time::Duration;
use tracing::{error, info, warn};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, STILL_ACTIVE};
use windows::Win32::Security::{
    DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ALL_ACCESS,
};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::RemoteDesktop::{
    WTSEnumerateProcessesW, WTSFreeMemory, WTSGetActiveConsoleSessionId, WTSQueryUserToken,
    WTS_CURRENT_SERVER_HANDLE, WTS_PROCESS_INFOW,
};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
    CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
};
use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
use windows_service::service_dispatcher;
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

const SERVICE_NAME: &str = "P2PRemotePCService";
const SERVICE_DISPLAY_NAME: &str = "Agile Capsule P2P Remote PC Service";
const CREATE_NO_WINDOW: u32 = 0x08000000;

/// 以 LocalSystem 身份放行入站防火墙，否则跨机 WebRTC 的 UDP 候选会被拦截，
/// 表现为手机/电脑能连上信令、但画面一直黑屏。
fn ensure_firewall_rules() {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    let agent = exe_dir.join("pc-agent.exe");
    let signaling = exe_dir.join("signaling-server.exe");
    // 控制端同样要接收远端 WebRTC UDP；缺少这条规则时对端画面会被本机防火墙丢弃，
    // 表现为信令连上、ICE 失败或连接后黑屏。
    let client = exe_dir.join("pc-client.exe");

    add_firewall_rule(
        "P2P Remote PC Agent",
        &[
            "dir=in".into(),
            "action=allow".into(),
            format!("program=\"{}\"", agent.display()),
            "enable=yes".into(),
            "profile=any".into(),
        ],
    );
    add_firewall_rule(
        "P2P Remote PC Signaling",
        &[
            "dir=in".into(),
            "action=allow".into(),
            format!("program=\"{}\"", signaling.display()),
            "enable=yes".into(),
            "profile=any".into(),
        ],
    );
    add_firewall_rule(
        "P2P Remote PC Client",
        &[
            "dir=in".into(),
            "action=allow".into(),
            format!("program=\"{}\"", client.display()),
            "enable=yes".into(),
            "profile=any".into(),
        ],
    );
    add_firewall_rule(
        "P2P Remote PC Signaling TCP 8443",
        &[
            "dir=in".into(),
            "action=allow".into(),
            "protocol=TCP".into(),
            "localport=8443".into(),
        ],
    );
    add_firewall_rule(
        "P2P Remote PC Discovery UDP 48899",
        &[
            "dir=in".into(),
            "action=allow".into(),
            "protocol=UDP".into(),
            "localport=48899".into(),
        ],
    );
}

fn add_firewall_rule(name: &str, parts: &[String]) {
    // 同名规则可能指向旧安装目录（升级 / 更换路径后失效），先删后加保证程序路径始终正确。
    let _ = Command::new("netsh")
        .args(["advfirewall", "firewall", "delete", "rule", &format!("name={name}")])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    let mut args: Vec<String> = vec![
        "advfirewall".into(),
        "firewall".into(),
        "add".into(),
        "rule".into(),
        format!("name={name}"),
    ];
    args.extend(parts.iter().cloned());
    let result = Command::new("netsh")
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    match result {
        Ok(status) if status.success() => info!(rule = name, "Firewall rule ensured"),
        Ok(status) => warn!(rule = name, code = status.code(), "Failed to add firewall rule"),
        Err(err) => warn!(rule = name, %err, "Failed to run netsh for firewall rule"),
    }
}

windows_service::define_windows_service!(ffi_service_main, service_main);

fn init_service_logging(file_name: &str) {
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone)]
    struct SyncFileMakeWriter(Arc<Mutex<std::fs::File>>);
    struct SyncFileWriter(Arc<Mutex<std::fs::File>>);

    impl Write for SyncFileWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let mut f = self.0.lock().map_err(|_| std::io::ErrorKind::Other)?;
            f.write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            let mut f = self.0.lock().map_err(|_| std::io::ErrorKind::Other)?;
            f.flush()
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for SyncFileMakeWriter {
        type Writer = SyncFileWriter;
        fn make_writer(&'a self) -> Self::Writer {
            SyncFileWriter(self.0.clone())
        }
    }

    let exe_log_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("logs")));
    let fallback_dir = PathBuf::from(r"C:\ProgramData\BlinkDesk\logs");
    let log_dir = exe_log_dir
        .filter(|d| std::fs::create_dir_all(d).is_ok())
        .unwrap_or_else(|| {
            let _ = std::fs::create_dir_all(&fallback_dir);
            fallback_dir
        });
    let log_path = log_dir.join(file_name);
    if let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let _ = tracing_subscriber::fmt()
            .with_writer(SyncFileMakeWriter(Arc::new(Mutex::new(file))))
            .with_ansi(false)
            .try_init();
    }
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--desktop-helper") {
        init_service_logging("pc-desktop-helper.log");
        return desktop_helper::run_desktop_helper();
    }
    if args.iter().any(|a| a == "--install") {
        return install_service();
    }
    if args.iter().any(|a| a == "--uninstall") {
        return uninstall_service();
    }

    service_dispatcher::start(SERVICE_NAME, ffi_service_main)?;
    Ok(())
}

fn install_service() -> anyhow::Result<()> {
    desktop_helper::ensure_software_sas_policy();
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )?;
    let exe_path = std::env::current_exe()?;
    let service_info = ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(SERVICE_DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe_path,
        launch_arguments: vec![],
        dependencies: vec![],
        account_name: None, // LocalSystem
        account_password: None,
    };
    let svc = match manager.open_service(
        SERVICE_NAME,
        ServiceAccess::QUERY_STATUS
            | ServiceAccess::CHANGE_CONFIG
            | ServiceAccess::START
            | ServiceAccess::STOP,
    ) {
        Ok(existing) => {
            if let Ok(st) = existing.query_status() {
                if st.current_state != ServiceState::Stopped {
                    let _ = existing.stop();
                    for _ in 0..25 {
                        std::thread::sleep(Duration::from_millis(200));
                        if existing
                            .query_status()
                            .is_ok_and(|s| s.current_state == ServiceState::Stopped)
                        {
                            break;
                        }
                    }
                }
            }
            existing.change_config(&service_info)?;
            existing
        }
        Err(_) => manager.create_service(
            &service_info,
            ServiceAccess::CHANGE_CONFIG | ServiceAccess::START,
        )?,
    };
    let _ = svc.set_description(
        "Session 0 watchdog, Secure Desktop (Lock Screen/UAC) helper, and user-session launcher for BlinkDesk",
    );
    if let Err(err) = svc.start(&[] as &[&str]) {
        // Ignore ALREADY_RUNNING race
        let msg = err.to_string();
        if !msg.contains("1056") {
            return Err(err.into());
        }
    }
    println!("Service {SERVICE_NAME} installed and started (AutoStart).");
    Ok(())
}

fn uninstall_service() -> anyhow::Result<()> {
    let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
    let svc = manager.open_service(SERVICE_NAME, ServiceAccess::STOP | ServiceAccess::DELETE)?;
    let _ = svc.stop();
    svc.delete()?;
    println!("Service {SERVICE_NAME} uninstalled.");
    Ok(())
}

fn is_agent_running_in_session(session_id: u32) -> bool {
    unsafe {
        let mut ptr: *mut WTS_PROCESS_INFOW = null_mut();
        let mut count: u32 = 0;
        if WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut ptr, &mut count).is_err()
            || ptr.is_null()
        {
            return false;
        }
        let entries = std::slice::from_raw_parts(ptr, count as usize);
        let found = entries.iter().any(|info| {
            if info.SessionId != session_id || info.pProcessName.is_null() {
                return false;
            }
            let mut len = 0usize;
            while *info.pProcessName.0.add(len) != 0 {
                len += 1;
            }
            let name = String::from_utf16_lossy(std::slice::from_raw_parts(
                info.pProcessName.0,
                len,
            ));
            name.eq_ignore_ascii_case("pc-agent.exe")
        });
        WTSFreeMemory(ptr as *mut _);
        found
    }
}

fn service_main(_arguments: Vec<OsString>) {
    let _guard = init_service_logging("pc-service.log");
    if let Err(err) = run_service() {
        error!("service loop exited with error: {err}");
    }
}

enum ServiceSignal {
    Stop,
    Wake,
}

fn run_service() -> anyhow::Result<()> {
    let (stop_tx, stop_rx) = mpsc::channel();
    let wake_tx = stop_tx.clone();

    let status_handle = service_control_handler::register(SERVICE_NAME, move |control_event| {
        match control_event {
            ServiceControl::Stop | ServiceControl::Shutdown => {
                let _ = stop_tx.send(ServiceSignal::Stop);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::SessionChange(_) => {
                let _ = wake_tx.send(ServiceSignal::Wake);
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        }
    })?;

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Running,
        controls_accepted: ServiceControlAccept::STOP
            | ServiceControlAccept::SHUTDOWN
            | ServiceControlAccept::SESSION_CHANGE,
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;

    ensure_firewall_rules();
    desktop_helper::ensure_software_sas_policy();

    let self_exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pc-service.exe"));
    let agent_exe = resolve_agent_path();
    let mut helper_child: Option<desktop_helper::DesktopHelperChild> = None;
    let mut child_process: Option<HANDLE> = None;
    let mut active_session_id: u32 = u32::MAX;

    loop {
        let current_session = unsafe { WTSGetActiveConsoleSessionId() };
        if current_session != 0xFFFF_FFFF {
            let need_helper = helper_child.as_ref().is_none_or(|h| {
                h.session_id != current_session || !h.is_alive()
            });
            if need_helper {
                helper_child = None;
                match desktop_helper::spawn_desktop_helper_in_session(&self_exe, current_session) {
                    Ok(h) => {
                        info!(
                            session_id = current_session,
                            "Spawned pc-service --desktop-helper in active console session"
                        );
                        helper_child = Some(h);
                    }
                    Err(err) => {
                        warn!(
                            session_id = current_session,
                            "Failed to spawn secure desktop helper: {err}"
                        );
                    }
                }
            }

            let need_spawn = match child_process {
                None => true,
                Some(proc_handle) => {
                    let mut exit_code: u32 = 0;
                    let still_alive = unsafe {
                        GetExitCodeProcess(proc_handle, &mut exit_code).is_ok()
                            && exit_code == STILL_ACTIVE.0 as u32
                    };
                    if !still_alive || current_session != active_session_id {
                        unsafe {
                            let _ = CloseHandle(proc_handle);
                        }
                        child_process = None;
                        true
                    } else {
                        false
                    }
                }
            };

            if need_spawn && !is_agent_running_in_session(current_session) {
                match spawn_agent_in_session(&agent_exe, current_session) {
                    Ok(proc_handle) => {
                        info!(session_id = current_session, "Spawned pc-agent in active console session");
                        child_process = Some(proc_handle);
                        active_session_id = current_session;
                    }
                    Err(err) => {
                        warn!(session_id = current_session, "Failed to spawn pc-agent: {err}");
                    }
                }
            } else if need_spawn {
                // Existing user-launched pc-agent.exe is already running in this session;
                // sync active_session_id without spawning duplicate instances.
                active_session_id = current_session;
            }
        }

        match stop_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(ServiceSignal::Stop) => break,
            Ok(ServiceSignal::Wake) => {
                // Drain extra wake notifications and loop immediately
                while let Ok(sig) = stop_rx.try_recv() {
                    if matches!(sig, ServiceSignal::Stop) {
                        drop(helper_child.take());
                        if let Some(proc_handle) = child_process.take() {
                            unsafe {
                                let _ = TerminateProcess(proc_handle, 0);
                                let _ = WaitForSingleObject(proc_handle, 3000);
                                let _ = CloseHandle(proc_handle);
                            }
                        }
                        status_handle.set_service_status(ServiceStatus {
                            service_type: ServiceType::OWN_PROCESS,
                            current_state: ServiceState::Stopped,
                            controls_accepted: ServiceControlAccept::empty(),
                            exit_code: ServiceExitCode::Win32(0),
                            checkpoint: 0,
                            wait_hint: Duration::default(),
                            process_id: None,
                        })?;
                        return Ok(());
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(helper_child.take());

    if let Some(proc_handle) = child_process {
        unsafe {
            // 必须显式结束 pc-agent：它是在用户会话里用 CreateProcessAsUser 起的，
            // 不随服务一起退出。以前只 Wait 不 Terminate，服务一重启就会留下一个旧 agent，
            // 新服务再起一个 → 同一 device_id 两个进程抢信令，行为随机（改了版本也像没生效）。
            let _ = TerminateProcess(proc_handle, 0);
            let _ = WaitForSingleObject(proc_handle, 3000);
            let _ = CloseHandle(proc_handle);
        }
    }

    status_handle.set_service_status(ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: ServiceState::Stopped,
        controls_accepted: ServiceControlAccept::empty(),
        exit_code: ServiceExitCode::Win32(0),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    })?;
    Ok(())
}

fn resolve_agent_path() -> PathBuf {
    let mut p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("pc-agent.exe"));
    p.set_file_name("pc-agent.exe");
    p
}

fn spawn_agent_in_session(agent_path: &PathBuf, session_id: u32) -> anyhow::Result<HANDLE> {
    let mut user_token = HANDLE::default();
    unsafe {
        WTSQueryUserToken(session_id, &mut user_token)?;
    }

    let mut primary_token = HANDLE::default();
    let dup_res = unsafe {
        DuplicateTokenEx(
            user_token,
            TOKEN_ALL_ACCESS,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary_token,
        )
    };
    unsafe {
        let _ = CloseHandle(user_token);
    }
    dup_res?;

    let mut env_block: *mut std::ffi::c_void = null_mut();
    unsafe {
        CreateEnvironmentBlock(&mut env_block, primary_token, false)?;
    }

    let mut desktop_w: Vec<u16> = "winsta0\\default\0".encode_utf16().collect();
    let mut cmd_w: Vec<u16> = format!("\"{}\" --minimized\0", agent_path.display())
        .encode_utf16()
        .collect();

    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop_w.as_mut_ptr()),
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();

    let create_res = unsafe {
        CreateProcessAsUserW(
            primary_token,
            PCWSTR::null(),
            PWSTR(cmd_w.as_mut_ptr()),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            Some(env_block),
            PCWSTR::null(),
            &si,
            &mut pi,
        )
    };

    unsafe {
        let _ = DestroyEnvironmentBlock(env_block);
        let _ = CloseHandle(primary_token);
    }
    create_res?;

    unsafe {
        let _ = CloseHandle(pi.hThread);
    }
    Ok(pi.hProcess)
}
