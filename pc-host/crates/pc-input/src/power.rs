use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, LockWorkStation, EWX_FORCEIFHUNG, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN,
    SHTDN_REASON_MAJOR_APPLICATION,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerActionKind {
    Lock,
    Shutdown,
    Restart,
}

impl PowerActionKind {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "LOCK" | "LOCK_SCREEN" => Some(Self::Lock),
            "SHUTDOWN" | "POWEROFF" => Some(Self::Shutdown),
            "RESTART" | "REBOOT" => Some(Self::Restart),
            _ => None,
        }
    }
}

/// 执行系统电源/锁屏指令。关机与重启受 `allow_power_commands` 配置开关保护。
pub fn execute_power_action(
    action: PowerActionKind,
    force: bool,
    allow_power_commands: bool,
) -> Result<(), String> {
    match action {
        PowerActionKind::Lock => {
            unsafe { LockWorkStation() }.map_err(|e| format!("LockWorkStation failed: {e}"))
        }
        PowerActionKind::Shutdown | PowerActionKind::Restart => {
            if !allow_power_commands {
                return Err("power commands disabled by agent.toml (allow_power_commands=false)".to_string());
            }
            enable_shutdown_privilege()?;
            let mut flags = match action {
                PowerActionKind::Shutdown => EWX_SHUTDOWN | EWX_POWEROFF,
                PowerActionKind::Restart => EWX_REBOOT,
                PowerActionKind::Lock => unreachable!(),
            };
            if force {
                flags |= EWX_FORCEIFHUNG;
            }
            unsafe { ExitWindowsEx(flags, SHTDN_REASON_MAJOR_APPLICATION) }
                .map_err(|e| format!("ExitWindowsEx failed: {e}"))
        }
    }
}

fn enable_shutdown_privilege() -> Result<(), String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .map_err(|e| format!("OpenProcessToken failed: {e}"))?;

        let mut luid = LUID::default();
        let lookup_res = LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid);
        if let Err(e) = lookup_res {
            let _ = CloseHandle(token);
            return Err(format!("LookupPrivilegeValueW failed: {e}"));
        }

        let mut tp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        tp.Privileges[0].Luid = luid;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

        let adj_res = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        let _ = CloseHandle(token);
        adj_res.map_err(|e| format!("AdjustTokenPrivileges failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_guard_power_actions() {
        assert_eq!(PowerActionKind::parse("lock"), Some(PowerActionKind::Lock));
        assert_eq!(PowerActionKind::parse("SHUTDOWN"), Some(PowerActionKind::Shutdown));
        assert_eq!(PowerActionKind::parse("reboot"), Some(PowerActionKind::Restart));
        assert_eq!(PowerActionKind::parse("unknown"), None);

        let blocked = execute_power_action(PowerActionKind::Shutdown, false, false);
        assert!(blocked.is_err());
    }
}
