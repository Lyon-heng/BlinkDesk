mod desktop_helper;

use std::collections::HashSet;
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
    WTSGetActiveConsoleSessionId, WTSQueryUserToken,
};
use windows::Win32::System::Threading::{
    CreateProcessAsUserW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
    CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows_service::service::{
    ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
    ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType, SessionChangeReason,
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
    desktop_helper::find_pid_in_session(session_id, "pc-agent.exe").is_some()
}

fn service_main(_arguments: Vec<OsString>) {
    let _guard = init_service_logging("pc-service.log");
    if let Err(err) = run_service() {
        error!("service loop exited with error: {err}");
    }
}

enum ServiceSignal {
    Stop,
    SessionLogon(u32),
    SessionLogoff(u32),
    Wake,
}

struct SessionAgentTracker {
    handled_sessions: HashSet<u32>,
}

impl SessionAgentTracker {
    fn new() -> Self {
        Self {
            handled_sessions: HashSet::new(),
        }
    }

    /// Returns `true` when `pc-service` should auto-spawn `pc-agent.exe` for `session_id`
    /// (at most once per logon session, unless a logoff/logon resets it).
    fn should_spawn(&mut self, session_id: u32, agent_running: bool) -> bool {
        if agent_running {
            self.handled_sessions.insert(session_id);
            false
        } else {
            !self.handled_sessions.contains(&session_id)
        }
    }

    fn mark_spawned(&mut self, session_id: u32) {
        self.handled_sessions.insert(session_id);
    }

    fn reset_session(&mut self, session_id: u32) {
        self.handled_sessions.remove(&session_id);
    }
}

fn close_child_handle(child_process: &mut Option<(u32, HANDLE)>) {
    if let Some((_, proc_handle)) = child_process.take() {
        unsafe {
            let _ = CloseHandle(proc_handle);
        }
    }
}

fn close_dead_child(child_process: &mut Option<(u32, HANDLE)>) {
    if let Some((_, proc_handle)) = *child_process {
        let mut exit_code: u32 = 0;
        let still_alive = unsafe {
            GetExitCodeProcess(proc_handle, &mut exit_code).is_ok()
                && exit_code == STILL_ACTIVE.0 as u32
        };
        if !still_alive {
            close_child_handle(child_process);
        }
    }
}

fn terminate_child_process(child_process: &mut Option<(u32, HANDLE)>) {
    if let Some((_, proc_handle)) = child_process.take() {
        unsafe {
            // 必须显式结束 pc-agent：它是在用户会话里用 CreateProcessAsUser 起的，
            // 不随服务一起退出。以前只 Wait 不 Terminate，服务一重启就会留下一个旧 agent，
            // 新服务再起一个 → 同一 device_id 两个进程抢信令，行为随机（改了版本也像没生效）。
            let _ = TerminateProcess(proc_handle, 0);
            let _ = WaitForSingleObject(proc_handle, 3000);
            let _ = CloseHandle(proc_handle);
        }
    }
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
            ServiceControl::SessionChange(param) => {
                let sig = match param.reason {
                    SessionChangeReason::SessionLogon => {
                        ServiceSignal::SessionLogon(param.notification.session_id)
                    }
                    SessionChangeReason::SessionLogoff
                    | SessionChangeReason::SessionTerminate => {
                        ServiceSignal::SessionLogoff(param.notification.session_id)
                    }
                    _ => ServiceSignal::Wake,
                };
                let _ = wake_tx.send(sig);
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
    let mut child_process: Option<(u32, HANDLE)> = None;
    // 每个登录会话仅在首次（服务启动或用户重新登录）时自动拉起一次 pc-agent；
    // 用户主动退出或从后台结束进程后不再反复重启，避免无法彻底关闭。
    let mut tracker = SessionAgentTracker::new();

    loop {
        close_dead_child(&mut child_process);

        let current_session = unsafe { WTSGetActiveConsoleSessionId() };
        if current_session != 0xFFFF_FFFF {
            let mut agent_running = is_agent_running_in_session(current_session);

            if tracker.should_spawn(current_session, agent_running) {
                match spawn_agent_in_session(&agent_exe, current_session) {
                    Ok(proc_handle) => {
                        info!(
                            session_id = current_session,
                            "Spawned pc-agent in active console session"
                        );
                        close_child_handle(&mut child_process);
                        child_process = Some((current_session, proc_handle));
                        tracker.mark_spawned(current_session);
                        agent_running = true;
                    }
                    Err(err) => {
                        warn!(
                            session_id = current_session,
                            "Failed to spawn pc-agent: {err}"
                        );
                    }
                }
            }

            if agent_running {
                let need_helper = helper_child.as_ref().is_none_or(|h| {
                    h.session_id != current_session || !h.is_alive()
                });
                if need_helper {
                    helper_child = None;
                    match desktop_helper::spawn_desktop_helper_in_session(&self_exe, current_session)
                    {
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
            } else if helper_child.is_some() {
                info!(
                    session_id = current_session,
                    "pc-agent is not running; stopping desktop helper"
                );
                helper_child = None;
            }
        } else {
            helper_child = None;
        }

        let mut should_stop = false;
        match stop_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(first_sig) => {
                for sig in std::iter::once(first_sig).chain(stop_rx.try_iter()) {
                    match sig {
                        ServiceSignal::Stop => {
                            should_stop = true;
                            break;
                        }
                        ServiceSignal::SessionLogon(sid) | ServiceSignal::SessionLogoff(sid) => {
                            tracker.reset_session(sid);
                        }
                        ServiceSignal::Wake => {}
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if should_stop {
            break;
        }
    }

    drop(helper_child.take());
    terminate_child_process(&mut child_process);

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

#[cfg(test)]
mod tests {
    use super::SessionAgentTracker;

    #[test]
    fn spawns_once_per_session_and_stays_closed_after_exit() {
        let mut tracker = SessionAgentTracker::new();

        // First boot in session 1: should spawn, then mark spawned.
        assert!(tracker.should_spawn(1, false));
        tracker.mark_spawned(1);

        // Running normally, then user closes app (tray/GUI quit or Task Manager): must not respawn.
        assert!(!tracker.should_spawn(1, true));
        assert!(!tracker.should_spawn(1, false));

        // User manually relaunches later and closes again: still must not auto-respawn.
        assert!(!tracker.should_spawn(1, true));
        assert!(!tracker.should_spawn(1, false));
    }

    #[test]
    fn user_launched_agent_is_not_respawned_after_close() {
        let mut tracker = SessionAgentTracker::new();

        // User started pc-agent before service tick observed it.
        assert!(!tracker.should_spawn(2, true));
        // User closes pc-agent in background: must stay closed.
        assert!(!tracker.should_spawn(2, false));
    }

    #[test]
    fn retries_until_spawn_succeeds_and_resets_on_logoff_or_logon() {
        let mut tracker = SessionAgentTracker::new();

        // Pre-login failure does not mark session handled, so next tick retries.
        assert!(tracker.should_spawn(1, false));
        assert!(tracker.should_spawn(1, false));

        // Once spawned, stays suppressed after exit until logoff/logon.
        tracker.mark_spawned(1);
        assert!(!tracker.should_spawn(1, false));

        tracker.reset_session(1);
        assert!(tracker.should_spawn(1, false));
    }
}
