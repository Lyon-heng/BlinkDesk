use crate::clipboard::write_win_clipboard_text;
use parking_lot::Mutex;
use pc_capsule::{CapsuleEventSink, CapsuleHostEvent};
use pc_core::bridge::{
    CapsuleDeviceIdentity, CapsuleHostBridge, RemoteServiceState, RemoteSessionSummary, TrayMenuItem,
};
use std::sync::{mpsc, Arc};
use tracing::info;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum TrayUiCommand {
    UpdateTooltip(String),
    UpdateDisplayCode(String),
    UpdatePassword(String),
    UpdateStatusText(String),
    UpdateActiveStreamScreen(Option<String>),
    NotifyToast(String, String),
    UpdateTailscaleStatus {
        enabled: bool,
        state: String,
        auth_url: String,
        ip4: String,
        ws_url: String,
        error: String,
    },
    UpdateVddStatus {
        summary: String,
        installed: bool,
        disabled: bool,
        restart_required: bool,
        attached: bool,
        count: usize,
        privacy_mode: bool,
        auto_vdd: bool,
        width: u32,
        height: u32,
        fps: u32,
    },
}

/// 返回与设计稿同源的 32x32 RGBA 托盘图标（深色圆角底板 + 白色屏幕框 + 信号绿手机前景）。
pub fn create_remote_pc_icon_rgba() -> (Vec<u8>, u32, u32) {
    let raw = include_bytes!("../assets/tray_32.rgba");
    (raw.to_vec(), 32, 32)
}

pub struct StandaloneTrayBridge {
    identity: Mutex<CapsuleDeviceIdentity>,
    ui_tx: mpsc::Sender<TrayUiCommand>,
    ui_rx: Mutex<Option<mpsc::Receiver<TrayUiCommand>>>,
    capsule_sink: Mutex<Option<Arc<dyn CapsuleEventSink>>>,
}

pub struct TrayIconHandle {
    tray: TrayIcon,
    status_item: MenuItem,
}

impl StandaloneTrayBridge {
    pub fn new(identity: CapsuleDeviceIdentity) -> Self {
        let (ui_tx, ui_rx) = mpsc::channel();
        Self {
            identity: Mutex::new(identity),
            ui_tx,
            ui_rx: Mutex::new(Some(ui_rx)),
            capsule_sink: Mutex::new(None),
        }
    }

    pub fn take_ui_receiver(&self) -> Option<mpsc::Receiver<TrayUiCommand>> {
        self.ui_rx.lock().take()
    }

    pub fn attach_capsule_sink(&self, sink: Arc<dyn CapsuleEventSink>) {
        let id = self.identity.lock().clone();
        sink.emit(CapsuleHostEvent::DeviceIdentityAnnounce { identity: id });
        *self.capsule_sink.lock() = Some(sink);
    }

    pub fn init_tray_on_ui_thread(&self) -> anyhow::Result<TrayIconHandle> {
        let menu = Menu::new();
        let id_snap = self.identity.lock().clone();
        let open_item = MenuItem::with_id("open", "打开 BlinkDesk 控制台", true, None);
        let copy_invite_item = MenuItem::with_id("copy_invite", "复制手机连接口令", true, None);
        let vdd_item = MenuItem::with_id("toggle_vdd", "开启/关闭虚拟显示器", true, None);
        let status_item =
            MenuItem::with_id("status", format!("状态: 待命中 · {}", id_snap.device_id), false, None);
        let rotate_item = MenuItem::with_id("rotate_pwd", "换一个连接密码", true, None);
        let disconnect_item = MenuItem::with_id("disconnect", "断开当前远程会话", true, None);
        let quit_item = MenuItem::with_id("quit", "退出程序", true, None);

        menu.append(&open_item)?;
        menu.append(&copy_invite_item)?;
        menu.append(&vdd_item)?;
        menu.append(&status_item)?;
        menu.append(&rotate_item)?;
        menu.append(&disconnect_item)?;
        menu.append(&quit_item)?;

        let (rgba, w, h) = create_remote_pc_icon_rgba();
        let icon = Icon::from_rgba(rgba, w, h)?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("BlinkDesk - 待命中")
            .with_icon(icon)
            .build()?;

        Ok(TrayIconHandle { tray, status_item })
    }

    pub fn update_display_code(&self, code: &str) {
        self.identity.lock().display_code = code.to_string();
        let _ = self.ui_tx.send(TrayUiCommand::UpdateDisplayCode(code.to_string()));
        if let Some(sink) = self.capsule_sink.lock().as_ref() {
            sink.emit(CapsuleHostEvent::DisplayCodeUpdated {
                display_code: code.to_string(),
            });
        }
    }

    pub fn update_password_ui(&self, password: &str) {
        let _ = self.ui_tx.send(TrayUiCommand::UpdatePassword(password.to_string()));
    }

    pub fn send_ui_command(&self, cmd: TrayUiCommand) {
        let _ = self.ui_tx.send(cmd);
    }

    pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
        write_win_clipboard_text(text)
    }
}

impl TrayIconHandle {
    pub fn apply_tray_command(&self, cmd: &TrayUiCommand) {
        match cmd {
            TrayUiCommand::UpdateTooltip(tip) => {
                let _ = self.tray.set_tooltip(Some(tip));
            }
            TrayUiCommand::UpdateDisplayCode(code) => {
                self.status_item.set_text(format!("设备 ID: {code}"));
            }
            TrayUiCommand::UpdateStatusText(st) => {
                self.status_item.set_text(format!("状态: {st}"));
            }
            _ => {}
        }
    }

    pub fn poll_menu_or_click(&self) -> Option<String> {
        if let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if matches!(ev, TrayIconEvent::DoubleClick { .. }) {
                return Some("open".to_string());
            }
        }
        MenuEvent::receiver().try_recv().ok().map(|ev| ev.id.0)
    }
}

impl CapsuleHostBridge for StandaloneTrayBridge {
    fn get_device_identity(&self) -> CapsuleDeviceIdentity {
        self.identity.lock().clone()
    }

    fn publish_service_state(&self, state: RemoteServiceState, session: Option<RemoteSessionSummary>) {
        let status_line = match (&state, session.as_ref()) {
            (_, Some(s)) => format!("已连接控制端: {} ({:?}, {}ms)", s.client_name, state, s.rtt_ms),
            (RemoteServiceState::StandbyReady, None) => "在线待命（等待手机端鉴权连接）".to_string(),
            (RemoteServiceState::ConnectingSignaling, None) => "正在连接信令服务器...".to_string(),
            (RemoteServiceState::Stopped, None) => "已停止".to_string(),
            _ => format!("{:?}", state),
        };
        let tooltip = format!("BlinkDesk - {status_line}");

        let _ = self.ui_tx.send(TrayUiCommand::UpdateTooltip(tooltip));
        let _ = self.ui_tx.send(TrayUiCommand::UpdateStatusText(status_line));
        if let Some(sink) = self.capsule_sink.lock().as_ref() {
            sink.emit(CapsuleHostEvent::StateChanged { state, session });
        }
        info!(?state, "published service state");
    }

    fn register_tray_actions(&self, actions: Vec<TrayMenuItem>) {
        info!(count = actions.len(), "tray actions registered");
        if let Some(sink) = self.capsule_sink.lock().as_ref() {
            sink.emit(CapsuleHostEvent::TrayActionsRegistered { actions });
        }
    }

    fn notify_user_toast(&self, title: &str, body: &str) {
        info!(title, body, "toast notification");
        let _ = self.ui_tx.send(TrayUiCommand::NotifyToast(
            title.to_string(),
            body.to_string(),
        ));
        if let Some(sink) = self.capsule_sink.lock().as_ref() {
            sink.emit(CapsuleHostEvent::ToastNotification {
                title: title.to_string(),
                body: body.to_string(),
            });
        }
    }
}
