pub mod power;
pub mod vigem;
pub mod win32_input;

pub use power::{execute_power_action, PowerActionKind};
pub use vigem::{probe_vigem_availability, GamepadRumbleEvent, VigemAvailability, VigemXboxController};
pub use win32_input::{
    enable_per_monitor_v2_dpi_awareness, map_normalized_to_virtual_desk, InputInjector,
    Win32InputInjector,
};
