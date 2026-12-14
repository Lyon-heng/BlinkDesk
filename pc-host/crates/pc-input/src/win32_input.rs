use parking_lot::RwLock;
use pc_capture::{DisplayDescriptor, VirtualDesktopMetrics};
use pc_core::protocol::{KeyEventData, MouseButton, PointerAction, PointerFrame};
use std::mem::size_of;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_MENU, VK_RETURN,
    VK_SHIFT, VK_TAB,
};

pub trait InputInjector: Send + Sync {
    fn update_topology(&self, metrics: VirtualDesktopMetrics);
    fn inject_pointer(&self, frame: &PointerFrame) -> Result<(), String>;
    fn inject_key(&self, key: &KeyEventData) -> Result<(), String>;
    fn inject_text(&self, text: &str) -> Result<(), String>;
    fn inject_shortcut(&self, preset: &str) -> Result<(), String>;
    fn release_all_modifiers(&self);
}

/// Must be called on the main thread before any window/DXGI/GetSystemMetrics calls.
pub fn enable_per_monitor_v2_dpi_awareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Maps normalized [0.0, 1.0] monitor coordinates into Windows SendInput
/// MOUSEEVENTF_VIRTUALDESK [0, 65535] physical coordinates.
pub fn map_normalized_to_virtual_desk(
    norm_x: f32,
    norm_y: f32,
    monitor: &DisplayDescriptor,
    virtual_desktop: &VirtualDesktopMetrics,
) -> (i32, i32) {
    let u = norm_x.clamp(0.0, 1.0) as f64;
    let v = norm_y.clamp(0.0, 1.0) as f64;

    let phys_x = monitor.phys_x as f64 + u * (monitor.phys_width.saturating_sub(1) as f64);
    let phys_y = monitor.phys_y as f64 + v * (monitor.phys_height.saturating_sub(1) as f64);

    let vw = virtual_desktop.width.saturating_sub(1).max(1) as f64;
    let vh = virtual_desktop.height.saturating_sub(1).max(1) as f64;

    let dx = ((phys_x - virtual_desktop.x as f64) * 65535.0 / vw)
        .round()
        .clamp(0.0, 65535.0) as i32;
    let dy = ((phys_y - virtual_desktop.y as f64) * 65535.0 / vh)
        .round()
        .clamp(0.0, 65535.0) as i32;

    (dx, dy)
}

pub struct Win32InputInjector {
    topology: RwLock<Option<VirtualDesktopMetrics>>,
    last_abs_move_seq: AtomicU32,
}

impl Win32InputInjector {
    pub fn new(initial: Option<VirtualDesktopMetrics>) -> Self {
        Self {
            topology: RwLock::new(initial),
            last_abs_move_seq: AtomicU32::new(0),
        }
    }

    /// Rejects stale out-of-order `MOVE` packets when using an unordered DataChannel
    /// (`pointerDc`), while accepting wrap-around or fresh session sequence restarts.
    pub fn should_accept_abs_move_seq(last_seq: &AtomicU32, seq: u32) -> bool {
        if seq == 0 {
            return true;
        }
        loop {
            let prev = last_seq.load(Ordering::Acquire);
            if prev != 0 {
                let behind = prev.wrapping_sub(seq);
                if behind < 1024 {
                    return false;
                }
            }
            if last_seq
                .compare_exchange_weak(prev, seq, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
    }

    fn secure_pipe_client() -> &'static parking_lot::Mutex<
        pc_core::secure_desktop::win32::SecureDesktopPipeClient,
    > {
        static CLIENT: std::sync::OnceLock<
            parking_lot::Mutex<pc_core::secure_desktop::win32::SecureDesktopPipeClient>,
        > = std::sync::OnceLock::new();
        CLIENT.get_or_init(|| {
            parking_lot::Mutex::new(
                pc_core::secure_desktop::win32::SecureDesktopPipeClient::new(
                    pc_core::secure_desktop::SECURE_DESKTOP_PIPE_NAME,
                ),
            )
        })
    }

    fn send_inputs_via_secure_pipe(inputs: &[INPUT]) -> Result<(), String> {
        use pc_core::secure_desktop::{
            SecureDesktopRequest, SecureDesktopResponse, SerializedInputEvent,
        };
        let mut items = Vec::with_capacity(inputs.len());
        for inp in inputs {
            if inp.r#type == INPUT_MOUSE {
                let mi = unsafe { inp.Anonymous.mi };
                items.push(SerializedInputEvent::Mouse {
                    dx: mi.dx,
                    dy: mi.dy,
                    mouse_data: mi.mouseData,
                    flags: mi.dwFlags.0,
                });
            } else if inp.r#type == INPUT_KEYBOARD {
                let ki = unsafe { inp.Anonymous.ki };
                items.push(SerializedInputEvent::Key {
                    vk: ki.wVk.0,
                    scan: ki.wScan,
                    flags: ki.dwFlags.0,
                });
            }
        }
        let resp = Self::secure_pipe_client()
            .lock()
            .request(&SecureDesktopRequest::SendInputs { inputs: items })
            .map_err(|e| format!("secure desktop input pipe unavailable: {e}"))?;
        match resp {
            SecureDesktopResponse::Ack => Ok(()),
            SecureDesktopResponse::DesktopUnavailable(m) => {
                Err(format!("secure desktop unavailable for input: {m}"))
            }
            SecureDesktopResponse::Error(m) => Err(format!("secure desktop input failed: {m}")),
            _ => Err("unexpected response from secure desktop input pipe".to_string()),
        }
    }

    fn trigger_sas_via_secure_pipe() -> Result<(), String> {
        use pc_core::secure_desktop::{SecureDesktopRequest, SecureDesktopResponse};
        let resp = Self::secure_pipe_client()
            .lock()
            .request(&SecureDesktopRequest::TriggerSas)
            .map_err(|e| {
                format!(
                    "CTRL_ALT_DEL requires BlinkDesk Windows Service (pc-service.exe --install): {e}"
                )
            })?;
        match resp {
            SecureDesktopResponse::Ack => Ok(()),
            SecureDesktopResponse::DesktopUnavailable(m) => {
                Err(format!("CTRL_ALT_DEL unavailable: {m}"))
            }
            SecureDesktopResponse::Error(m) => Err(format!("CTRL_ALT_DEL failed: {m}")),
            _ => Err("unexpected response for CTRL_ALT_DEL".to_string()),
        }
    }

    fn send_inputs(inputs: &[INPUT]) -> Result<(), String> {
        if inputs.is_empty() {
            return Ok(());
        }
        if pc_core::secure_desktop::win32::is_input_desktop_locked_or_secure() {
            return Self::send_inputs_via_secure_pipe(inputs);
        }
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent != inputs.len() as u32 {
            match Self::send_inputs_via_secure_pipe(inputs) {
                Ok(()) => Ok(()),
                Err(pipe_err) => Err(format!(
                    "SendInput sent {sent}/{} events (possible UIPI privilege block; {pipe_err})",
                    inputs.len()
                )),
            }
        } else {
            Ok(())
        }
    }

    fn make_key_input(vk: VIRTUAL_KEY, scan: u16, is_down: bool, is_extended: bool) -> INPUT {
        let mut flags = Default::default();
        if !is_down {
            flags |= KEYEVENTF_KEYUP;
        }
        if is_extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        // 补全硬件扫描码（DirectInput / 游戏 / 部分全屏应用依赖 wScan）
        let resolved_scan = if scan == 0 && vk.0 != 0 {
            unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 }
        } else {
            scan
        };
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: resolved_scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }
}

impl InputInjector for Win32InputInjector {
    fn update_topology(&self, metrics: VirtualDesktopMetrics) {
        *self.topology.write() = Some(metrics);
    }

    fn inject_pointer(&self, frame: &PointerFrame) -> Result<(), String> {
        let mut mouse_data: u32 = 0;

        let (dx, dy, flags) = match frame.action {
            PointerAction::RelativeMove => (
                frame.norm_x.round() as i32,
                frame.norm_y.round() as i32,
                MOUSEEVENTF_MOVE,
            ),
            PointerAction::RelativeDown => {
                let btn_flag = match frame.button {
                    MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                    MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                    MouseButton::X1 => {
                        mouse_data = 1;
                        MOUSEEVENTF_XDOWN
                    }
                    MouseButton::X2 => {
                        mouse_data = 2;
                        MOUSEEVENTF_XDOWN
                    }
                    MouseButton::None => return Ok(()),
                };
                (0, 0, btn_flag)
            }
            PointerAction::RelativeUp => {
                let btn_flag = match frame.button {
                    MouseButton::Left => MOUSEEVENTF_LEFTUP,
                    MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                    MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                    MouseButton::X1 => {
                        mouse_data = 1;
                        MOUSEEVENTF_XUP
                    }
                    MouseButton::X2 => {
                        mouse_data = 2;
                        MOUSEEVENTF_XUP
                    }
                    MouseButton::None => return Ok(()),
                };
                (0, 0, btn_flag)
            }
            _ => {
                let guard = self.topology.read();
                let topo = guard
                    .as_ref()
                    .ok_or_else(|| "virtual desktop topology not initialized".to_string())?;
                let monitor = topo
                    .displays
                    .iter()
                    .find(|d| d.index == frame.monitor_index)
                    .or_else(|| topo.displays.first())
                    .ok_or_else(|| "no displays available".to_string())?;

                let (abs_x, abs_y) =
                    map_normalized_to_virtual_desk(frame.norm_x, frame.norm_y, monitor, topo);
                let mut f = MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK | MOUSEEVENTF_MOVE;

                match frame.action {
                    PointerAction::Move => {
                        if !Self::should_accept_abs_move_seq(&self.last_abs_move_seq, frame.client_seq) {
                            return Ok(());
                        }
                    }
                    PointerAction::Down => {
                        f |= match frame.button {
                            MouseButton::Left => MOUSEEVENTF_LEFTDOWN,
                            MouseButton::Right => MOUSEEVENTF_RIGHTDOWN,
                            MouseButton::Middle => MOUSEEVENTF_MIDDLEDOWN,
                            MouseButton::X1 => {
                                mouse_data = 1;
                                MOUSEEVENTF_XDOWN
                            }
                            MouseButton::X2 => {
                                mouse_data = 2;
                                MOUSEEVENTF_XDOWN
                            }
                            MouseButton::None => Default::default(),
                        };
                    }
                    PointerAction::Up => {
                        f |= match frame.button {
                            MouseButton::Left => MOUSEEVENTF_LEFTUP,
                            MouseButton::Right => MOUSEEVENTF_RIGHTUP,
                            MouseButton::Middle => MOUSEEVENTF_MIDDLEUP,
                            MouseButton::X1 => {
                                mouse_data = 1;
                                MOUSEEVENTF_XUP
                            }
                            MouseButton::X2 => {
                                mouse_data = 2;
                                MOUSEEVENTF_XUP
                            }
                            MouseButton::None => Default::default(),
                        };
                    }
                    PointerAction::Wheel => {
                        f |= MOUSEEVENTF_WHEEL;
                        mouse_data = (frame.wheel_delta as i32) as u32;
                    }
                    PointerAction::HWheel => {
                        f |= MOUSEEVENTF_HWHEEL;
                        mouse_data = (frame.wheel_delta as i32) as u32;
                    }
                    PointerAction::RelativeMove
                    | PointerAction::RelativeDown
                    | PointerAction::RelativeUp => {}
                }
                (abs_x, abs_y, f)
            }
        };

        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        Self::send_inputs(&[input])
    }

    fn inject_key(&self, key: &KeyEventData) -> Result<(), String> {
        let mut inputs = Vec::with_capacity(1 + key.modifiers.len() * 2);
        let mods: Vec<VIRTUAL_KEY> = key
            .modifiers
            .iter()
            .filter_map(|m| match m.trim().to_ascii_uppercase().as_str() {
                "CTRL" | "CONTROL" => Some(VK_CONTROL),
                "SHIFT" => Some(VK_SHIFT),
                "ALT" | "MENU" => Some(VK_MENU),
                "WIN" | "LWIN" => Some(VK_LWIN),
                _ => None,
            })
            .collect();

        if key.is_down {
            for &m in &mods {
                inputs.push(Self::make_key_input(m, 0, true, m == VK_LWIN));
            }
        }
        inputs.push(Self::make_key_input(
            VIRTUAL_KEY(key.vk_code),
            key.scan_code,
            key.is_down,
            key.is_extended,
        ));
        if !key.is_down {
            for &m in mods.iter().rev() {
                inputs.push(Self::make_key_input(m, 0, false, m == VK_LWIN));
            }
        }
        Self::send_inputs(&inputs)
    }

    fn inject_text(&self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let mut inputs = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            match unit {
                0x000D => {} // normalize CRLF via LF
                0x000A => {
                    inputs.push(Self::make_key_input(VK_RETURN, 0, true, false));
                    inputs.push(Self::make_key_input(VK_RETURN, 0, false, false));
                }
                0x0009 => {
                    inputs.push(Self::make_key_input(VK_TAB, 0, true, false));
                    inputs.push(Self::make_key_input(VK_TAB, 0, false, false));
                }
                code_unit => {
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: code_unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    inputs.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: code_unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
            }
        }
        if inputs.is_empty() {
            Ok(())
        } else {
            Self::send_inputs(&inputs)
        }
    }

    fn release_all_modifiers(&self) {
        let releases = [
            Self::make_key_input(VK_CONTROL, 0, false, false),
            Self::make_key_input(VK_SHIFT, 0, false, false),
            Self::make_key_input(VK_MENU, 0, false, false),
            Self::make_key_input(VK_LWIN, 0, false, true),
        ];
        let _ = Self::send_inputs(&releases);
    }

    fn inject_shortcut(&self, preset: &str) -> Result<(), String> {
        let seq: Vec<INPUT> = match preset {
            "WIN_D" => vec![
                Self::make_key_input(VK_LWIN, 0, true, true),
                Self::make_key_input(VIRTUAL_KEY(0x44), 0, true, false),
                Self::make_key_input(VIRTUAL_KEY(0x44), 0, false, false),
                Self::make_key_input(VK_LWIN, 0, false, true),
            ],
            "WIN_L" => vec![
                Self::make_key_input(VK_LWIN, 0, true, true),
                Self::make_key_input(VIRTUAL_KEY(0x4C), 0, true, false),
                Self::make_key_input(VIRTUAL_KEY(0x4C), 0, false, false),
                Self::make_key_input(VK_LWIN, 0, false, true),
            ],
            "ALT_TAB" => vec![
                Self::make_key_input(VK_MENU, 0, true, false),
                Self::make_key_input(VK_TAB, 0, true, false),
                Self::make_key_input(VK_TAB, 0, false, false),
                Self::make_key_input(VK_MENU, 0, false, false),
            ],
            "TASK_MGR" => vec![
                Self::make_key_input(VK_CONTROL, 0, true, false),
                Self::make_key_input(VK_SHIFT, 0, true, false),
                Self::make_key_input(VK_ESCAPE, 0, true, false),
                Self::make_key_input(VK_ESCAPE, 0, false, false),
                Self::make_key_input(VK_SHIFT, 0, false, false),
                Self::make_key_input(VK_CONTROL, 0, false, false),
            ],
            "ESC" => vec![
                Self::make_key_input(VK_ESCAPE, 0, true, false),
                Self::make_key_input(VK_ESCAPE, 0, false, false),
            ],
            "CTRL_ALT_DEL" => {
                return Self::trigger_sas_via_secure_pipe();
            }
            other => return Err(format!("unsupported shortcut preset: {other}")),
        };
        Self::send_inputs(&seq)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_dpi_and_negative_secondary_monitor_mapping() {
        // Primary: 4K 3840x2160 at (0,0) 150% DPI
        // Secondary: 1920x1080 positioned to the LEFT at (-1920, 0) 100% DPI
        // Virtual desktop: x=-1920, y=0, width=5760, height=2160
        let topo = VirtualDesktopMetrics {
            x: -1920,
            y: 0,
            width: 5760,
            height: 2160,
            displays: vec![
                DisplayDescriptor {
                    index: 0,
                    device_name: "DISPLAY1".into(),
                    is_primary: true,
                    is_virtual: false,
                    phys_x: 0,
                    phys_y: 0,
                    phys_width: 3840,
                    phys_height: 2160,
                    scale_factor: 1.5,
                },
                DisplayDescriptor {
                    index: 1,
                    device_name: "DISPLAY2".into(),
                    is_primary: false,
                    is_virtual: false,
                    phys_x: -1920,
                    phys_y: 0,
                    phys_width: 1920,
                    phys_height: 1080,
                    scale_factor: 1.0,
                },
            ],
        };

        // Top-left of secondary monitor (norm 0,0) -> virtual (0, 0)
        let (dx0, dy0) = map_normalized_to_virtual_desk(0.0, 0.0, &topo.displays[1], &topo);
        assert_eq!((dx0, dy0), (0, 0));

        // Bottom-right of primary monitor (norm 1,1) -> virtual (65535, 65535)
        let (dx1, dy1) = map_normalized_to_virtual_desk(1.0, 1.0, &topo.displays[0], &topo);
        assert_eq!((dx1, dy1), (65535, 65535));

        // Left edge of primary monitor (phys_x=0) -> 1920 / 5759 * 65535 ≈ 21849
        let (dx_edge, _) = map_normalized_to_virtual_desk(0.0, 0.5, &topo.displays[0], &topo);
        assert!((dx_edge - 21849).abs() <= 1, "got {dx_edge}");
    }

    #[test]
    fn unordered_pointer_move_sequence_drops_stale_packets_only() {
        let last = AtomicU32::new(0);
        assert!(Win32InputInjector::should_accept_abs_move_seq(&last, 10));
        assert!(Win32InputInjector::should_accept_abs_move_seq(&last, 12));
        // Out-of-order late arrival behind 12 is ignored
        assert!(!Win32InputInjector::should_accept_abs_move_seq(&last, 11));
        assert!(!Win32InputInjector::should_accept_abs_move_seq(&last, 12));
        // Fresh reconnect resetting client_seq back to 1 (far outside 1024 reorder window -> accepted if prev >= 1025,
        // or seq=1 after big jump)
        let last_hi = AtomicU32::new(5000);
        assert!(Win32InputInjector::should_accept_abs_move_seq(&last_hi, 1));
    }
}
