#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod clipboard;
mod gui;
mod lan_discovery;
mod local_signaling;
mod pair;
mod session;
mod tray;
mod udp_video;

use gui::{run_desktop_gui, GuiUserAction, InitialGuiData};
use parking_lot::Mutex;
use pc_capsule::{CapsuleInboundCommand, NamedPipeCapsuleBridgeClient};
use pc_capture::{
    attach_virtual_display, detach_virtual_display, query_vdd_status, HybridDesktopCapturer,
    VddDriverState, VddStatusSnapshot,
};
use pc_core::auth::{HostAuthState, VerifyOutcome};
use pc_core::bridge::{CapsuleDeviceIdentity, CapsuleHostBridge, RemoteServiceState};
use pc_core::config::{detect_local_lan_ips, AgentConfig};
use pc_core::protocol::HostCapabilities;
use pc_input::{enable_per_monitor_v2_dpi_awareness, InputInjector, Win32InputInjector};
use pc_webrtc::{RtcPeerSession, SignalingConfig, SignalingEvent, WsSignalingClient};
use session::{spawn_streaming_pipeline, ActiveStreamHandle};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{info, warn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tray::{StandaloneTrayBridge, TrayUiCommand};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND};
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentProcess, ProcessPowerThrottling, SetPriorityClass,
    SetProcessInformation, ABOVE_NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
};
use windows::Win32::UI::Shell::{SetCurrentProcessExplicitAppUserModelID, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, PostMessageW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW, WM_APP,
};

const WM_APP_ACTIVATE_EXISTING: u32 = WM_APP + 10;

fn resolve_config_path() -> PathBuf {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--config") {
        if let Some(p) = args.get(pos + 1) {
            return PathBuf::from(p);
        }
    }
    let mut exe_dir = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    exe_dir.set_file_name("agent.toml");
    exe_dir
}

fn read_windows_machine_seed() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WINDOWS-HOST".to_string())
}

fn init_logging(cfg: &AgentConfig) -> tracing_appender::non_blocking::WorkerGuard {
    let log_dir = {
        let mut p = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        p.set_file_name(&cfg.log_dir);
        p
    };
    let file_appender = tracing_appender::rolling::daily(log_dir, "pc-agent.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);

    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(&cfg.log_level));

    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stdout))
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(non_blocking),
        )
        .init();

    guard
}

enum RuntimeControlMsg {
    RotatePassword,
    ReconnectUrl(String),
    DisconnectSession(String),
    DisplayTopologyChanged,
    ToggleVirtualDisplay,
    CreateVirtualDisplay,
    DetachAllVirtualDisplays,
    CycleVddResolution,
    ToggleVddFps,
    ToggleVddPrivacy,
    ToggleAutoVdd,
    InstallVddDriver,
    EnableVddDriver,
    UninstallVddDriver,
    RefreshVddStatus,
    TailscaleLogin,
    TailscaleLogout,
    SetLanPasswordless(bool),
    RebootPc,
    QuitCleanup,
}

const VDD_PRESETS: &[(u32, u32)] = &[
    (1920, 1080),
    (2560, 1440),
    (2560, 1600),
    (1600, 900),
    (3840, 2160),
];

fn push_vdd_status_to_ui(bridge: &StandaloneTrayBridge, cfg: &AgentConfig, snap: &VddStatusSnapshot) {
    bridge.send_ui_command(TrayUiCommand::UpdateVddStatus {
        summary: snap.summary_text(),
        installed: snap.driver_state != VddDriverState::NotInstalled,
        disabled: matches!(
            snap.driver_state,
            VddDriverState::Disabled | VddDriverState::RestartRequired | VddDriverState::Problem(_)
        ),
        restart_required: matches!(snap.driver_state, VddDriverState::RestartRequired),
        attached: snap.virtual_monitor_attached,
        count: snap.virtual_display_count,
        privacy_mode: cfg.virtual_display_privacy_mode,
        auto_vdd: cfg.auto_virtual_display,
        width: cfg.virtual_display_width,
        height: cfg.virtual_display_height,
        fps: cfg.virtual_display_fps,
    });
}

fn resolve_vdd_manage_script() -> Option<PathBuf> {
    // Prefer the native IddCx manager; fall back to the legacy Parsec script.
    const NAMES: [&str; 2] = ["vdd_native_manage.ps1", "vdd_manage.ps1"];

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for name in NAMES {
                let candidate = dir.join(name);
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for name in NAMES {
            for cand in [
                cwd.join(name),
                cwd.join("scripts").join(name),
                cwd.join("..").join("scripts").join(name),
            ] {
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
    }
    None
}

fn launch_vdd_script_uac(action: &str) -> anyhow::Result<()> {
    let script = resolve_vdd_manage_script()
        .ok_or_else(|| anyhow::anyhow!("未找到虚拟屏管理脚本"))?;
    let args = format!(
        "-NoProfile -ExecutionPolicy Bypass -File \"{}\" -Action {} -Silent\0",
        script.display(),
        action
    );
    let args_w: Vec<u16> = args.encode_utf16().collect();
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("runas"),
            w!("powershell.exe"),
            PCWSTR(args_w.as_ptr()),
            PCWSTR::null(),
            SW_SHOW,
        );
    }
    Ok(())
}

fn disable_background_power_and_timer_throttling() {
    unsafe {
        let proc_h = GetCurrentProcess();
        let _ = SetPriorityClass(proc_h, ABOVE_NORMAL_PRIORITY_CLASS);
        // Defeat Windows 11 EcoQoS & background 15.6ms timer coalescing while games are focused.
        let mut throttle = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
            StateMask: 0,
        };
        let _ = SetProcessInformation(
            proc_h,
            ProcessPowerThrottling,
            &mut throttle as *mut _ as *const std::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// 同一用户会话内只允许一个 pc-agent 实例。
/// 两个实例同 device_id 抢信令会导致后注册的实例退出时把注册表条目一起删掉，
/// 表现为「本机显示正常、手机提示设备未注册」。
fn acquire_single_instance() -> Option<HANDLE> {
    unsafe {
        let handle = CreateMutexW(None, true, w!("Local\\P2PRemotePC.Agent.Singleton")).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(handle);
            return None;
        }
        Some(handle)
    }
}

fn activate_existing_instance() -> bool {
    unsafe {
        if let Ok(existing) = FindWindowW(w!("P2PRemotePCMainWindow"), PCWSTR::null()) {
            if !existing.0.is_null() {
                let _ = ShowWindow(existing, SW_SHOW);
                let _ = ShowWindow(existing, SW_RESTORE);
                let _ = SetForegroundWindow(existing);
                let _ = PostMessageW(
                    existing,
                    WM_APP_ACTIVATE_EXISTING,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
                return true;
            }
        }
    }
    false
}

fn main() -> anyhow::Result<()> {
    // 与 pc-client 共享同一个 AppUserModelID，使主窗口与多个远程控制窗口在 Windows 任务栏自动叠合分组。
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("AgileCapsule.P2PRemotePC"));
    }
    enable_per_monitor_v2_dpi_awareness();
    disable_background_power_and_timer_throttling();

    let start_minimized = std::env::args().any(|a| a == "--minimized");
    let cfg_path = resolve_config_path();
    let mut cfg = AgentConfig::load_or_create(&cfg_path)?;
    let _log_guard = init_logging(&cfg);
    // release 是无控制台的 windows 子系统：panic 必须落盘，否则 tokio 后台任务（如 DTLS 握手）静默崩溃无迹可寻。
    std::panic::set_hook(Box::new(|info| {
        tracing::error!("pc-agent panic: {info}");
    }));
    // 确保 rustls 0.23 进程级 CryptoProvider 已安装，避免 workspace 特性统一同时带入 ring 与 aws-lc-rs 时 DTLS 握手 panic。
    pc_webrtc::ensure_rustls_crypto_provider();

    let Some(_instance_guard) = acquire_single_instance() else {
        // When launched silently (e.g. --minimized by service watchdog or autostart),
        // never pop up or focus an already-running (possibly hidden-to-tray) window.
        let activated = if start_minimized {
            false
        } else {
            activate_existing_instance()
        };
        info!(
            activated,
            start_minimized,
            "another pc-agent instance is already running in this session; exiting"
        );
        return Ok(());
    };

    let ws_url = std::env::var("SIGNALING_WS_URL").unwrap_or_else(|_| cfg.signaling_ws_url.clone());
    let _local_signaling_guard =
        local_signaling::ensure_local_signaling_started(&ws_url, cfg.auto_start_local_signaling);
    let env_pwd = std::env::var("REMOTE_PC_PASSWORD").ok().filter(|s| !s.trim().is_empty());
    let initial_pwd = env_pwd
        .clone()
        .or_else(|| cfg.resolved_fixed_password())
        .unwrap_or_else(HostAuthState::generate_temp_password);
    if env_pwd.is_none() && cfg.resolved_fixed_password().is_none() {
        if let Ok(enc) = pc_core::auth::dpapi_protect_string(&initial_pwd) {
            cfg.fixed_password = Some(enc);
            let _ = cfg.save(&cfg_path);
        }
    }

    let mut identity_path = cfg_path.clone();
    identity_path.set_file_name("identity.key");
    let mut auth_init = HostAuthState::load_or_create(&identity_path, &initial_pwd)?;
    let initial_pwd_for_loop = initial_pwd.clone();
    if let Some(explicit_id) = cfg.device_id.clone() {
        if !explicit_id.trim().is_empty() {
            auth_init.device_id = explicit_id;
        }
    }

    let probe_cap = HybridDesktopCapturer::new(0);
    let topo = probe_cap.enumerate_displays();
    drop(probe_cap);
    let lan_ips = detect_local_lan_ips();
    let primary_mon = topo.displays.first();
    let primary_res = primary_mon.map(|d| format!("{}x{}", d.phys_width, d.phys_height));
    let scale_factor = primary_mon.map(|d| d.scale_factor);
    let h265_opt_in = std::env::var("PCREMOTE_ENABLE_H265").as_deref() == Ok("1")
        && cfg.prefer_nvenc_h265
        && pc_encoder::fallback::probe_h265_hw_available();
    let hw_summary = format!(
        "内网 IP: {} | 屏幕: {} ({}%) | 编码: {}",
        lan_ips.join(", "),
        primary_res.as_deref().unwrap_or("Unknown"),
        (scale_factor.unwrap_or(1.0) * 100.0).round() as u32,
        if h265_opt_in {
            "GPU 硬件 H.265/H.264 (自动软编兜底)"
        } else {
            "GPU 硬件 H.264 低延迟 (自动软编兜底)"
        }
    );

    let auth_state = Arc::new(Mutex::new(auth_init));
    let auth_snap = auth_state.lock();
    let device_id_str = auth_snap.device_id.clone();
    let pair_code = HostAuthState::generate_pair_code();
    let phone_ws_url = derive_phone_ws_url(&ws_url, &lan_ips);

    // 局域网发现：默认对外应答，便于同网段客户端一键发现本机。
    let lan_secret = auth_snap.lan_passwordless_secret();
    let discovery_state = Arc::new(lan_discovery::DiscoveryState::new(lan_discovery::HostAnnounce {
        device_id: device_id_str.clone(),
        name: read_windows_machine_seed(),
        pair_code: pair_code.clone(),
        ws_port: lan_discovery::local_signaling_port(&ws_url),
        passwordless: cfg.lan_passwordless,
        lan_secret: if cfg.lan_passwordless {
            Some(lan_secret)
        } else {
            None
        },
        version: env!("CARGO_PKG_VERSION").to_string(),
    }));
    if cfg.lan_discovery_enabled {
        lan_discovery::spawn_responder(discovery_state.clone());
    }

    info!(
        device_id = %device_id_str,
        %pair_code,
        %phone_ws_url,
        ?lan_ips,
        ?primary_res,
        ?scale_factor,
        config_path = %cfg_path.display(),
        "BlinkDesk Desktop App starting"
    );

    let bridge = Arc::new(StandaloneTrayBridge::new(CapsuleDeviceIdentity {
        device_id: device_id_str.clone(),
        display_code: device_id_str.clone(),
        device_name: read_windows_machine_seed(),
        ed25519_pub_key_b64: auth_snap.pub_key_ed25519_b64(),
    }));

    let sig_cfg = SignalingConfig {
        ws_url: ws_url.clone(),
        device_id: device_id_str.clone(),
        pair_code: Some(pair_code.clone()),
        secret: String::new(),
        pwd_salt_hex: Some(auth_snap.pwd_salt_hex()),
        ed25519_pub_key_b64: Some(auth_snap.pub_key_ed25519_b64()),
        identity_fingerprint: Some(auth_snap.identity_fingerprint()),
        device_name: read_windows_machine_seed(),
        os_version: "Windows 10/11".to_string(),
        capabilities: HostCapabilities {
            codecs: if h265_opt_in {
                vec!["H265".to_string(), "H264".to_string()]
            } else {
                vec!["H264".to_string()]
            },
            max_fps: cfg.max_fps as u32,
            monitors: topo.displays.len().max(1) as u32,
            lan_ips,
            primary_resolution: primary_res,
            scale_factor,
        },
    };
    drop(auth_snap);

    let ui_rx = bridge
        .take_ui_receiver()
        .ok_or_else(|| anyhow::anyhow!("ui receiver already taken"))?;
    let tray_handle = match bridge.init_tray_on_ui_thread() {
        Ok(h) => Some(h),
        Err(err) => {
            warn!("tray initialization failed: {err}");
            None
        }
    };

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let rt_handle = rt.handle().clone();
    let ts_http_port = local_signaling::local_signaling_http_port(&ws_url);
    let ts_bridge_poll = bridge.clone();
    rt_handle.spawn(async move {
        let mut last_snap: Option<local_signaling::TailscaleStatusDto> = None;
        loop {
            if let Some(snap) = local_signaling::query_tailscale_status(ts_http_port).await {
                if last_snap.as_ref() != Some(&snap) {
                    last_snap = Some(snap.clone());
                    ts_bridge_poll.send_ui_command(TrayUiCommand::UpdateTailscaleStatus {
                        enabled: snap.enabled,
                        state: snap.state,
                        auth_url: snap.auth_url,
                        ip4: snap.ip4,
                        ws_url: snap.ws_url,
                        error: snap.error,
                    });
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });

    let (capsule_client, mut capsule_cmd_rx) =
        NamedPipeCapsuleBridgeClient::connect_in_background(cfg.agile_capsule_pipe.clone(), &rt_handle);
    bridge.attach_capsule_sink(Arc::new(capsule_client));

    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<RuntimeControlMsg>(32);
    let ctrl_tx_vdd = ctrl_tx.clone();

    let auth_loop = auth_state.clone();
    let bridge_loop = bridge.clone();
    let cfg_shared = Arc::new(Mutex::new(cfg.clone()));
    let cfg_loop_ref = cfg_shared.clone();
    let cfg_path_loop = cfg_path.clone();
    let dev_id_loop = device_id_str.clone();
    let sig_cfg_mut = Arc::new(Mutex::new(sig_cfg));
    let discovery_loop = discovery_state.clone();
    let initial_vdd = query_vdd_status();

    rt.spawn(async move {
        let init_sig = sig_cfg_mut.lock().clone();
        let (ws_client, mut sig_rx) = WsSignalingClient::connect(init_sig);
        let injector = Arc::new(Win32InputInjector::new(Some(topo)));
        let mut active_peer: Option<Arc<RtcPeerSession>> = None;
    let mut active_stream: Option<ActiveStreamHandle> = None;
    let mut authorized_session_id: Option<String> = None;
    let mut session_auto_attached_vdd = false;
    let mut current_pwd_loop = initial_pwd_for_loop;

        loop {
            tokio::select! {
                Some(rt_msg) = ctrl_rx.recv() => {
                    match rt_msg {
                        RuntimeControlMsg::RotatePassword => {
                            let new_pwd = HostAuthState::generate_temp_password();
                            let new_salt_hex = {
                                let mut a = auth_loop.lock();
                                if a.set_password(&new_pwd).is_ok() {
                                    Some(a.pwd_salt_hex())
                                } else {
                                    None
                                }
                            };
                            if let Some(salt_hex) = new_salt_hex {
                                current_pwd_loop = new_pwd.clone();
                                {
                                    let mut cfg_guard = cfg_loop_ref.lock();
                                    if cfg_guard.fixed_password.is_some() {
                                        if let Ok(enc) = pc_core::auth::dpapi_protect_string(&new_pwd) {
                                            cfg_guard.fixed_password = Some(enc);
                                            let _ = cfg_guard.save(&cfg_path_loop);
                                        }
                                    }
                                }
                                let _ = ws_client.update_zk_salt_and_reregister(salt_hex).await;
                                bridge_loop.update_password_ui(&new_pwd);
                                bridge_loop.notify_user_toast("密码已刷新", &format!("新密码: {new_pwd}"));
                            }
                        }
                        RuntimeControlMsg::ReconnectUrl(new_url) => {
                            bridge_loop.publish_service_state(RemoteServiceState::ConnectingSignaling, None);
                            let _ = ws_client.reconnect_to_url(new_url).await;
                        }
                        RuntimeControlMsg::DisconnectSession(reason) => {
                            info!(%reason, "Disconnecting active session from desktop UI");
                            authorized_session_id = None;
                            injector.release_all_modifiers();
                            if let Some(h) = active_stream.take() { h.stop(); }
                            if let Some(p) = active_peer.take() { p.close().await; }
                            bridge_loop.send_ui_command(TrayUiCommand::UpdateActiveStreamScreen(None));
                            if session_auto_attached_vdd {
                                session_auto_attached_vdd = false;
                                let _ = tokio::task::spawn_blocking(detach_virtual_display).await;
                                let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                                let cfg_snap = cfg_loop_ref.lock().clone();
                                push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            }
                            bridge_loop.publish_service_state(RemoteServiceState::StandbyReady, None);
                        }
                        RuntimeControlMsg::DisplayTopologyChanged => {
                            if let Some(h) = active_stream.as_ref() {
                                h.refresh_topology();
                            }
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            let cfg_snap = cfg_loop_ref.lock().clone();
                            push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                        }
                        RuntimeControlMsg::ToggleVirtualDisplay => {
                            let cfg_snap = cfg_loop_ref.lock().clone();
                            let snap_now = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            if snap_now.driver_state == VddDriverState::NotInstalled {
                                if let Err(e) = launch_vdd_script_uac("install") {
                                    bridge_loop.notify_user_toast("安装虚拟屏失败", &e.to_string());
                                } else {
                                    bridge_loop.notify_user_toast("正在安装虚拟显示器", "请在弹出的 UAC 窗口确认；首次安装需重启电脑一次生效");
                                }
                            } else if snap_now.driver_state != VddDriverState::Active {
                                if let Err(e) = launch_vdd_script_uac("enable") {
                                    bridge_loop.notify_user_toast("启用虚拟屏失败", &e.to_string());
                                } else {
                                    bridge_loop.notify_user_toast("正在启用虚拟显示器", "请在弹出的 UAC 窗口确认");
                                }
                            } else if snap_now.virtual_monitor_attached {
                                match tokio::task::spawn_blocking(detach_virtual_display).await {
                                    Ok(Ok(after)) => {
                                        session_auto_attached_vdd = false;
                                        push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                        if let Some(h) = active_stream.as_ref() { h.refresh_topology(); }
                                        bridge_loop.notify_user_toast("虚拟显示器已关闭", "已恢复物理显示器拓扑");
                                    }
                                    Ok(Err(e)) => bridge_loop.notify_user_toast("关闭虚拟屏失败", &e.to_string()),
                                    Err(e) => bridge_loop.notify_user_toast("关闭虚拟屏失败", &e.to_string()),
                                }
                            } else {
                                let w = cfg_snap.virtual_display_width;
                                let h = cfg_snap.virtual_display_height;
                                let fps = cfg_snap.virtual_display_fps;
                                let priv_mode = cfg_snap.virtual_display_privacy_mode;
                                match tokio::task::spawn_blocking(move || attach_virtual_display(w, h, fps, priv_mode)).await {
                                    Ok(Ok(after)) => {
                                        push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                        if let Some(st) = active_stream.as_ref() { st.refresh_topology(); }
                                        bridge_loop.notify_user_toast("虚拟显示器已开启", &format!("{w}×{h} @ {fps}Hz"));
                                    }
                                    Ok(Err(e)) => bridge_loop.notify_user_toast("开启虚拟屏失败", &e.to_string()),
                                    Err(e) => bridge_loop.notify_user_toast("开启虚拟屏失败", &e.to_string()),
                                }
                            }
                        }
                        RuntimeControlMsg::CreateVirtualDisplay => {
                            let cfg_snap = cfg_loop_ref.lock().clone();
                            let w = cfg_snap.virtual_display_width;
                            let h = cfg_snap.virtual_display_height;
                            let fps = cfg_snap.virtual_display_fps;
                            match tokio::task::spawn_blocking(move || pc_capture::vdd::create_virtual_display(w, h, fps)).await {
                                Ok(Ok((after, _))) => {
                                    push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                    if let Some(st) = active_stream.as_ref() { st.refresh_topology(); }
                                    bridge_loop.notify_user_toast(
                                        "已新建虚拟显示器",
                                        &format!("第 {}/3 块 · {w}×{h} @ {fps}Hz", after.virtual_display_count),
                                    );
                                }
                                Ok(Err(e)) => bridge_loop.notify_user_toast("新建虚拟屏失败", &e.to_string()),
                                Err(e) => bridge_loop.notify_user_toast("新建虚拟屏失败", &e.to_string()),
                            }
                        }
                        RuntimeControlMsg::DetachAllVirtualDisplays => {
                            let cfg_snap = cfg_loop_ref.lock().clone();
                            match tokio::task::spawn_blocking(detach_virtual_display).await {
                                Ok(Ok(after)) => {
                                    session_auto_attached_vdd = false;
                                    push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                    if let Some(h) = active_stream.as_ref() { h.refresh_topology(); }
                                    bridge_loop.notify_user_toast("虚拟显示器已关闭", "已恢复物理显示器拓扑");
                                }
                                Ok(Err(e)) => bridge_loop.notify_user_toast("关闭虚拟屏失败", &e.to_string()),
                                Err(e) => bridge_loop.notify_user_toast("关闭虚拟屏失败", &e.to_string()),
                            }
                        }
                        RuntimeControlMsg::CycleVddResolution => {
                            let cfg_snap = {
                                let mut c = cfg_loop_ref.lock();
                                let cur_idx = VDD_PRESETS
                                    .iter()
                                    .position(|&(w, h)| w == c.virtual_display_width && h == c.virtual_display_height)
                                    .unwrap_or(0);
                                let (nw, nh) = VDD_PRESETS[(cur_idx + 1) % VDD_PRESETS.len()];
                                c.virtual_display_width = nw;
                                c.virtual_display_height = nh;
                                let _ = c.save(&cfg_path_loop);
                                c.clone()
                            };
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            if snap.virtual_monitor_attached {
                                let w = cfg_snap.virtual_display_width;
                                let h = cfg_snap.virtual_display_height;
                                let fps = cfg_snap.virtual_display_fps;
                                let priv_mode = cfg_snap.virtual_display_privacy_mode;
                                match tokio::task::spawn_blocking(move || attach_virtual_display(w, h, fps, priv_mode)).await {
                                    Ok(Ok(after)) => {
                                        push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                        if let Some(st) = active_stream.as_ref() { st.refresh_topology(); }
                                    }
                                    Ok(Err(e)) => {
                                        push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                                        bridge_loop.notify_user_toast("切换分辨率失败", &e.to_string());
                                    }
                                    Err(_) => push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap),
                                }
                            } else {
                                push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            }
                            bridge_loop.notify_user_toast("虚拟屏分辨率预设", &format!("{}×{}", cfg_snap.virtual_display_width, cfg_snap.virtual_display_height));
                        }
                        RuntimeControlMsg::ToggleVddFps => {
                            let cfg_snap = {
                                let mut c = cfg_loop_ref.lock();
                                c.virtual_display_fps = match c.virtual_display_fps {
                                    0..=60 => 120,
                                    61..=120 => 144,
                                    121..=144 => 240,
                                    _ => 60,
                                };
                                // 同步更新被控端默认帧率上限，避免虚拟屏开了 120/144/240Hz 但推流仍停留在 60fps
                                c.max_fps = c.virtual_display_fps.clamp(30, 240) as u8;
                                let _ = c.save(&cfg_path_loop);
                                c.clone()
                            };
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            if snap.virtual_monitor_attached {
                                let w = cfg_snap.virtual_display_width;
                                let h = cfg_snap.virtual_display_height;
                                let fps = cfg_snap.virtual_display_fps;
                                let priv_mode = cfg_snap.virtual_display_privacy_mode;
                                if let Ok(Ok(after)) = tokio::task::spawn_blocking(move || attach_virtual_display(w, h, fps, priv_mode)).await {
                                    push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                } else {
                                    push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                                }
                            } else {
                                push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            }
                            bridge_loop.notify_user_toast("虚拟屏刷新率", &format!("{} Hz", cfg_snap.virtual_display_fps));
                        }
                        RuntimeControlMsg::ToggleVddPrivacy => {
                            let cfg_snap = {
                                let mut c = cfg_loop_ref.lock();
                                c.virtual_display_privacy_mode = !c.virtual_display_privacy_mode;
                                let _ = c.save(&cfg_path_loop);
                                c.clone()
                            };
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            if snap.virtual_monitor_attached {
                                if cfg_snap.virtual_display_privacy_mode {
                                    let w = cfg_snap.virtual_display_width;
                                    let h = cfg_snap.virtual_display_height;
                                    let fps = cfg_snap.virtual_display_fps;
                                    match tokio::task::spawn_blocking(move || attach_virtual_display(w, h, fps, true)).await {
                                        Ok(Ok(after)) => push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after),
                                        Ok(Err(e)) => {
                                            push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                                            bridge_loop.notify_user_toast("隐私模式切换失败", &e.to_string());
                                        }
                                        Err(_) => push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap),
                                    }
                                } else {
                                    let _ = tokio::task::spawn_blocking(|| attach_virtual_display(1920, 1080, 60, false)).await;
                                    // Re-enable extend topology cleanly
                                    let after = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                                    push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &after);
                                }
                            } else {
                                push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            }
                            bridge_loop.notify_user_toast(
                                "仅虚拟屏隐私模式",
                                if cfg_snap.virtual_display_privacy_mode { "已开启（物理显示器将在远控时熄屏）" } else { "已关闭（扩展屏模式）" },
                            );
                        }
                        RuntimeControlMsg::ToggleAutoVdd => {
                            let cfg_snap = {
                                let mut c = cfg_loop_ref.lock();
                                c.auto_virtual_display = !c.auto_virtual_display;
                                let _ = c.save(&cfg_path_loop);
                                c.clone()
                            };
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            bridge_loop.notify_user_toast(
                                "随远控自动开启虚拟屏",
                                if cfg_snap.auto_virtual_display { "已开启（连接时自动建立并断开恢复）" } else { "已关闭" },
                            );
                        }
                        RuntimeControlMsg::InstallVddDriver
                        | RuntimeControlMsg::EnableVddDriver
                        | RuntimeControlMsg::UninstallVddDriver => {
                            let act_name = match rt_msg {
                                RuntimeControlMsg::InstallVddDriver => "install",
                                RuntimeControlMsg::EnableVddDriver => "enable",
                                _ => "uninstall",
                            };
                            if let Err(e) = launch_vdd_script_uac(act_name) {
                                bridge_loop.notify_user_toast("驱动操作失败", &e.to_string());
                            } else {
                                let tip = match act_name {
                                    "install" => "请在 UAC 确认安装；首次安装需重启电脑一次才能启用虚拟屏",
                                    "enable" => "请在弹出的 UAC 窗口确认启用虚拟显示器适配器",
                                    _ => "请在弹出的 UAC 窗口确认卸载虚拟显示器驱动",
                                };
                                bridge_loop.notify_user_toast("等待管理员授权", tip);
                                let b_poll = bridge_loop.clone();
                                let c_poll = cfg_loop_ref.clone();
                                tokio::spawn(async move {
                                    for delay_s in [3u64, 6, 10] {
                                        tokio::time::sleep(std::time::Duration::from_secs(delay_s)).await;
                                        let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                                        let cfg_snap = c_poll.lock().clone();
                                        push_vdd_status_to_ui(&b_poll, &cfg_snap, &snap);
                                    }
                                });
                            }
                        }
                        RuntimeControlMsg::RefreshVddStatus => {
                            let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                            let cfg_snap = cfg_loop_ref.lock().clone();
                            push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                        }
                        RuntimeControlMsg::TailscaleLogin => {
                            let b_ts = bridge_loop.clone();
                            tokio::spawn(async move {
                                match local_signaling::trigger_tailscale_login(ts_http_port).await {
                                    Some(snap) => {
                                        if !snap.auth_url.is_empty() {
                                            let url = snap.auth_url.clone();
                                            let _ = tokio::task::spawn_blocking(move || gui::open_browser_url(&url)).await;
                                            b_ts.notify_user_toast("Tailscale 登录", "已在浏览器打开授权页，请登录您的 Tailscale 账号");
                                        } else if snap.state == "Running" {
                                            b_ts.notify_user_toast("Tailscale 已在线", &format!("公网虚拟 IP: {}", snap.ip4));
                                        } else if !snap.error.is_empty() {
                                            b_ts.notify_user_toast("Tailscale 登录失败", &snap.error);
                                        }
                                        b_ts.send_ui_command(TrayUiCommand::UpdateTailscaleStatus {
                                            enabled: snap.enabled,
                                            state: snap.state,
                                            auth_url: snap.auth_url,
                                            ip4: snap.ip4,
                                            ws_url: snap.ws_url,
                                            error: snap.error,
                                        });
                                    }
                                    None => {
                                        b_ts.notify_user_toast("Tailscale 不可用", "本地信令服务未响应，请确认启用本机信令");
                                    }
                                }
                            });
                        }
                        RuntimeControlMsg::TailscaleLogout => {
                            let b_ts = bridge_loop.clone();
                            tokio::spawn(async move {
                                if let Some(snap) = local_signaling::trigger_tailscale_logout(ts_http_port).await {
                                    b_ts.send_ui_command(TrayUiCommand::UpdateTailscaleStatus {
                                        enabled: snap.enabled,
                                        state: snap.state,
                                        auth_url: snap.auth_url,
                                        ip4: snap.ip4,
                                        ws_url: snap.ws_url,
                                        error: snap.error,
                                    });
                                    b_ts.notify_user_toast("Tailscale 已注销", "可随时点击「登录组网」重新绑定");
                                }
                            });
                        }
                        RuntimeControlMsg::SetLanPasswordless(enabled) => {
                            {
                                let mut guard = cfg_loop_ref.lock();
                                guard.lan_passwordless = enabled;
                                let _ = guard.save(&cfg_path_loop);
                            }
                            let secret = auth_loop.lock().lan_passwordless_secret();
                            discovery_loop.set_passwordless(enabled, secret);
                            if enabled {
                                bridge_loop.notify_user_toast(
                                    "局域网免密已开启",
                                    "同网段设备检测到本机后可直接连接；请仅在可信网络使用",
                                );
                            } else {
                                bridge_loop.notify_user_toast("局域网免密已关闭", "连接仍需输入验证码");
                            }
                        }
                        RuntimeControlMsg::RebootPc => {
                            bridge_loop.notify_user_toast("正在重启电脑", "10 秒后重启，让虚拟屏驱动生效");
                            let _ = std::process::Command::new("shutdown")
                                .args(["/r", "/t", "10", "/c", "BlinkDesk: activate virtual display driver"])
                                .spawn();
                        }
                        RuntimeControlMsg::QuitCleanup => {
                            let _ = detach_virtual_display();
                            break;
                        }
                    }
                }
                Some(cmd) = capsule_cmd_rx.recv() => {
                    match cmd {
                        CapsuleInboundCommand::RotatePassword
                        | CapsuleInboundCommand::TrayActionClicked { .. } => {
                            let new_pwd = HostAuthState::generate_temp_password();
                            let new_salt_hex = {
                                let mut a = auth_loop.lock();
                                if a.set_password(&new_pwd).is_ok() {
                                    Some(a.pwd_salt_hex())
                                } else {
                                    None
                                }
                            };
                            if let Some(salt_hex) = new_salt_hex {
                                let _ = ws_client.update_zk_salt_and_reregister(salt_hex).await;
                                bridge_loop.update_password_ui(&new_pwd);
                            }
                        }
                        CapsuleInboundCommand::DisconnectSession { reason } => {
                            info!(%reason, "Disconnecting session via Agile Capsule IPC");
                            authorized_session_id = None;
                            injector.release_all_modifiers();
                            if let Some(h) = active_stream.take() { h.stop(); }
                            if let Some(p) = active_peer.take() { p.close().await; }
                            bridge_loop.send_ui_command(TrayUiCommand::UpdateActiveStreamScreen(None));
                            bridge_loop.publish_service_state(RemoteServiceState::StandbyReady, None);
                        }
                        CapsuleInboundCommand::Shutdown => break,
                    }
                }
                ev_opt = sig_rx.recv() => {
                    let Some(ev) = ev_opt else { break; };
                    match ev {
                        SignalingEvent::Registered { device_id, .. } => {
                            info!(%device_id, "Host registered on signaling server");
                            bridge_loop.update_display_code(&device_id);
                            bridge_loop.publish_service_state(RemoteServiceState::StandbyReady, None);
                        }
                        SignalingEvent::SessionReady(ready) => {
                            if let Some(h) = active_stream.take() { h.stop(); }
                            if let Some(p) = active_peer.take() { p.close().await; }
                            bridge_loop.send_ui_command(TrayUiCommand::UpdateActiveStreamScreen(None));
                            if ready.session_token.is_empty() {
                                continue;
                            }

                            // Verify client Argon2id + HMAC proof locally when server relays a ZK challenge
                            if ready.auth_verifying {
                                let req_id = if ready.session_req_id.is_empty() {
                                    ready.session_id.clone()
                                } else {
                                    ready.session_req_id.clone()
                                };
                                let lan_secret_opt = if cfg_loop_ref.lock().lan_passwordless {
                                    Some(auth_loop.lock().lan_passwordless_secret())
                                } else {
                                    None
                                };
                                let outcome = auth_loop.lock().verify_client_proof_with_lan(
                                    &ready.nonce_hex,
                                    &req_id,
                                    &ready.client_id,
                                    &ready.client_proof_hex,
                                    lan_secret_opt.as_deref(),
                                );
                                match outcome {
                                    VerifyOutcome::Accepted { host_proof_hex } => {
                                        info!(session_id = %ready.session_id, client = %ready.client_id, "ZK mutual auth proof accepted");
                                        // Persist the paired connection password (DPAPI-encrypted) once a phone connects so restarts keep working seamlessly.
                                        {
                                            let mut cfg_guard = cfg_loop_ref.lock();
                                            if cfg_guard.fixed_password.is_none() {
                                                if let Ok(enc) = pc_core::auth::dpapi_protect_string(&current_pwd_loop) {
                                                    cfg_guard.fixed_password = Some(enc);
                                                    let _ = cfg_guard.save(&cfg_path_loop);
                                                }
                                            }
                                        }
                                        let _ = ws_client
                                            .send_host_auth_confirm(
                                                &ready.session_id,
                                                true,
                                                Some(host_proof_hex),
                                                Some(ready.nonce_hex.clone()),
                                                None,
                                            )
                                            .await;
                                    }
                                    VerifyOutcome::RejectedInvalid { remaining_attempts } => {
                                        let msg = format!("连接密码错误（剩余重试次数：{remaining_attempts}）");
                                        warn!(session_id = %ready.session_id, remaining_attempts, "ZK auth rejected");
                                        bridge_loop.notify_user_toast("鉴权被拒绝", &msg);
                                        let _ = ws_client
                                            .send_host_auth_confirm(&ready.session_id, false, None, None, Some(msg))
                                            .await;
                                        continue;
                                    }
                                    VerifyOutcome::LockedOut { retry_after_sec } => {
                                        let msg = format!("密码连续错误 5 次，已锁定 {retry_after_sec} 秒");
                                        warn!(session_id = %ready.session_id, retry_after_sec, "ZK auth locked out");
                                        bridge_loop.notify_user_toast("安全锁定", &msg);
                                        let _ = ws_client
                                            .send_host_auth_confirm(&ready.session_id, false, None, None, Some(msg))
                                            .await;
                                        continue;
                                    }
                                }
                            }

                            authorized_session_id = Some(ready.session_id.clone());
                            let cfg_session = cfg_loop_ref.lock().clone();
                            let snap_now = tokio::task::spawn_blocking(query_vdd_status)
                                .await
                                .unwrap_or_else(|_| query_vdd_status());
                            let is_headless = snap_now.physical_monitor_count == 0;
                            let mut preferred_vdd_name = snap_now.virtual_display_name.clone();
                            if (is_headless || cfg_session.auto_virtual_display)
                                && !snap_now.virtual_monitor_attached
                            {
                                if snap_now.driver_state == VddDriverState::Active {
                                    let w = cfg_session.virtual_display_width;
                                    let h = cfg_session.virtual_display_height;
                                    let fps = cfg_session.virtual_display_fps;
                                    let priv_mode = cfg_session.virtual_display_privacy_mode && !is_headless;
                                    if let Ok(Ok(after)) = tokio::task::spawn_blocking(move || {
                                        attach_virtual_display(w, h, fps, priv_mode)
                                    })
                                    .await
                                    {
                                        session_auto_attached_vdd = true;
                                        preferred_vdd_name = after.virtual_display_name.clone();
                                        push_vdd_status_to_ui(&bridge_loop, &cfg_session, &after);
                                    }
                                } else if is_headless {
                                    bridge_loop.notify_user_toast(
                                        "检测到无物理显示器主机",
                                        "请先安装并启用 ParsecVDD 虚拟屏驱动",
                                    );
                                }
                            }
                            let (peer_tx, peer_rx) = mpsc::channel(256);
                            let use_h265 = std::env::var("PCREMOTE_ENABLE_H265").as_deref() == Ok("1")
                                && cfg_session.prefer_nvenc_h265
                                && pc_encoder::fallback::probe_h265_hw_available();
                            match RtcPeerSession::create_with_preference(
                                ready,
                                ws_client.clone(),
                                peer_tx,
                                use_h265,
                            )
                            .await
                            {
                                Ok(peer) => {
                                    // 固定播放延迟：让画面延迟稳在一个值上，而不是随抖动上下跳
                                    peer.set_playout_delay_ms(cfg_session.playout_delay_ms);
                                    let tx_vdd_cb = ctrl_tx_vdd.clone();
                                    let vdd_changed_cb: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                                        let _ = tx_vdd_cb.try_send(RuntimeControlMsg::DisplayTopologyChanged);
                                    });
                                    let bridge_screen_cb = bridge_loop.clone();
                                    let stream_screen_cb: Arc<dyn Fn(String) + Send + Sync> =
                                        Arc::new(move |label| {
                                            bridge_screen_cb.send_ui_command(
                                                TrayUiCommand::UpdateActiveStreamScreen(Some(label)),
                                            );
                                        });
                                    let handle = spawn_streaming_pipeline(
                                        rt_handle.clone(),
                                        peer.clone(),
                                        peer_rx,
                                        injector.clone(),
                                        dev_id_loop.clone(),
                                        cfg_session,
                                        preferred_vdd_name,
                                        Some(vdd_changed_cb),
                                        Some(stream_screen_cb),
                                    );
                                    active_peer = Some(peer);
                                    active_stream = Some(handle);
                                }
                                Err(e) => warn!("Failed to create WebRTC peer session: {e}"),
                            }
                        }
                        SignalingEvent::RemoteSdpOffer { session_id, sdp } => {
                            if authorized_session_id.as_deref() != Some(session_id.as_str()) {
                                continue;
                            }
                            if let Some(peer) = active_peer.as_ref() {
                                if peer.session_id == session_id {
                                    if let Err(e) = peer.handle_remote_offer(sdp).await {
                                        warn!("handle_remote_offer failed: {e}");
                                    }
                                }
                            }
                        }
                        SignalingEvent::RemoteIceCandidate { session_id, candidate } => {
                            if authorized_session_id.as_deref() != Some(session_id.as_str()) {
                                continue;
                            }
                            if let Some(peer) = active_peer.as_ref() {
                                if peer.session_id == session_id {
                                    let _ = peer.add_remote_ice(candidate).await;
                                }
                            }
                        }
                        SignalingEvent::SessionClosed { session_id, reason } => {
                            info!(%session_id, %reason, "Session closed");
                            authorized_session_id = None;
                            injector.release_all_modifiers();
                            if let Some(h) = active_stream.take() { h.stop(); }
                            if let Some(p) = active_peer.take() { p.close().await; }
                            bridge_loop.send_ui_command(TrayUiCommand::UpdateActiveStreamScreen(None));
                            if session_auto_attached_vdd {
                                session_auto_attached_vdd = false;
                                let _ = tokio::task::spawn_blocking(detach_virtual_display).await;
                                let snap = tokio::task::spawn_blocking(query_vdd_status).await.unwrap_or_else(|_| query_vdd_status());
                                let cfg_snap = cfg_loop_ref.lock().clone();
                                push_vdd_status_to_ui(&bridge_loop, &cfg_snap, &snap);
                            }
                            bridge_loop.publish_service_state(RemoteServiceState::StandbyReady, None);
                        }
                        SignalingEvent::Disconnected => {
                            bridge_loop.publish_service_state(RemoteServiceState::ConnectingSignaling, None);
                        }
                    }
                }
            }
        }
    });

    // Run native Windows Desktop GUI + Tray message loop on main thread
    let cfg_path_ui = cfg_path.clone();
    let cfg_ui_shared = cfg_shared.clone();
    let cfg_init_snap = cfg;
    let ctrl_tx_ui = ctrl_tx.clone();
    run_desktop_gui(
        InitialGuiData {
            device_id: device_id_str,
            pair_code,
            password: initial_pwd,
            ws_url,
            phone_ws_url,
            hw_summary,
            start_minimized,
            vdd_summary: initial_vdd.summary_text(),
            vdd_installed: initial_vdd.driver_state != VddDriverState::NotInstalled,
            vdd_disabled: matches!(
                initial_vdd.driver_state,
                VddDriverState::Disabled | VddDriverState::RestartRequired | VddDriverState::Problem(_)
            ),
            vdd_attached: initial_vdd.virtual_monitor_attached,
            vdd_count: initial_vdd.virtual_display_count,
            vdd_privacy_mode: cfg_init_snap.virtual_display_privacy_mode,
            vdd_auto: cfg_init_snap.auto_virtual_display,
            vdd_width: cfg_init_snap.virtual_display_width,
            vdd_height: cfg_init_snap.virtual_display_height,
            vdd_fps: cfg_init_snap.virtual_display_fps,
            lan_passwordless: cfg_init_snap.lan_passwordless,
        },
        ui_rx,
        tray_handle,
        Box::new(move |action| match action {
            GuiUserAction::RotatePassword => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::RotatePassword);
            }
            GuiUserAction::DisconnectSession => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::DisconnectSession("USER_UI".to_string()));
            }
            GuiUserAction::SaveSignalingUrl(new_url) => {
                {
                    let mut c = cfg_ui_shared.lock();
                    c.signaling_ws_url = new_url.clone();
                    let _ = c.save(&cfg_path_ui);
                }
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::ReconnectUrl(new_url));
            }
            GuiUserAction::DisplayTopologyChanged => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::DisplayTopologyChanged);
            }
            GuiUserAction::ToggleVirtualDisplay => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::ToggleVirtualDisplay);
            }
            GuiUserAction::CreateVirtualDisplay => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::CreateVirtualDisplay);
            }
            GuiUserAction::DetachAllVirtualDisplays => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::DetachAllVirtualDisplays);
            }
            GuiUserAction::CycleVddResolution => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::CycleVddResolution);
            }
            GuiUserAction::ToggleVddFps => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::ToggleVddFps);
            }
            GuiUserAction::ToggleVddPrivacy => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::ToggleVddPrivacy);
            }
            GuiUserAction::ToggleAutoVdd => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::ToggleAutoVdd);
            }
            GuiUserAction::InstallVddDriver => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::InstallVddDriver);
            }
            GuiUserAction::EnableVddDriver => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::EnableVddDriver);
            }
            GuiUserAction::UninstallVddDriver => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::UninstallVddDriver);
            }
            GuiUserAction::RebootPc => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::RebootPc);
            }
            GuiUserAction::RefreshVddStatus => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::RefreshVddStatus);
            }
            GuiUserAction::TailscaleLogin => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::TailscaleLogin);
            }
            GuiUserAction::TailscaleLogout => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::TailscaleLogout);
            }
            GuiUserAction::SetLanPasswordless(enabled) => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::SetLanPasswordless(enabled));
            }
            GuiUserAction::Quit => {
                let _ = ctrl_tx_ui.try_send(RuntimeControlMsg::QuitCleanup);
            }
        }),
    )?;

    rt.shutdown_background();
    Ok(())
}

fn derive_phone_ws_url(ws_url: &str, lan_ips: &[String]) -> String {
    let Some(first_lan) = lan_ips.iter().find(|ip| !ip.starts_with("127.")) else {
        return ws_url.to_string();
    };
    if ws_url.contains("://127.0.0.1") {
        ws_url.replacen("://127.0.0.1", &format!("://{first_lan}"), 1)
    } else if ws_url.contains("://localhost") {
        ws_url.replacen("://localhost", &format!("://{first_lan}"), 1)
    } else {
        ws_url.to_string()
    }
}
