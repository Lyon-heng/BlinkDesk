use std::time::Duration;

use pc_core::protocol::GamepadFrame;
use tokio::sync::mpsc::UnboundedSender;
use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};

use crate::gui::InputEvent;

const STICK_DEADZONE: i16 = 2_600;

/// 轮询本机 XInput 手柄（有线 Xbox 手柄、2.4G 接收器、兼容 XInput 的第三方手柄）。
pub fn spawn(tx: UnboundedSender<InputEvent>) {
    std::thread::Builder::new()
        .name("xinput-poll".to_string())
        .spawn(move || {
            let mut seq = 0u16;
            let mut last_signature = u64::MAX;
            loop {
                std::thread::sleep(Duration::from_millis(8));
                let mut state = XINPUT_STATE::default();
                let result = unsafe { XInputGetState(0, &mut state) };
                if result != 0 {
                    last_signature = u64::MAX;
                    continue;
                }
                let pad = state.Gamepad;
                let buttons = pad.wButtons.0 as u16;
                let lx = deadzone(pad.sThumbLX);
                let ly = deadzone(pad.sThumbLY);
                let rx = deadzone(pad.sThumbRX);
                let ry = deadzone(pad.sThumbRY);
                let signature = (buttons as u64)
                    | ((pad.bLeftTrigger as u64) << 16)
                    | ((pad.bRightTrigger as u64) << 24)
                    | ((lx as u16 as u64) << 32)
                    | ((ly as u16 as u64) << 40)
                    | ((rx as u16 as u64) << 48)
                    | ((ry as u16 as u64) << 56);
                if signature == last_signature {
                    continue;
                }
                last_signature = signature;
                seq = seq.wrapping_add(1);
                let frame = GamepadFrame {
                    controller_index: 0,
                    buttons,
                    left_trigger: pad.bLeftTrigger,
                    right_trigger: pad.bRightTrigger,
                    thumb_lx: lx,
                    thumb_ly: ly,
                    thumb_rx: rx,
                    thumb_ry: ry,
                    seq,
                };
                if tx.send(InputEvent::Gamepad(frame)).is_err() {
                    break;
                }
            }
        })
        .expect("spawn xinput poller");
}

fn deadzone(value: i16) -> i16 {
    if value.abs() < STICK_DEADZONE {
        0
    } else {
        value
    }
}
