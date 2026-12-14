use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;
use tracing::{info, warn};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_Status, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
    SetupDiGetDeviceRegistryPropertyW, CM_DEVNODE_STATUS_FLAGS, CM_PROB, CM_PROB_DISABLED,
    CM_PROB_HARDWARE_DISABLED, CM_PROB_NEED_RESTART, CR_SUCCESS, DIGCF_DEVICEINTERFACE,
    DIGCF_PRESENT, DN_DRIVER_LOADED, DN_HAS_PROBLEM, DN_STARTED, GUID_DEVCLASS_DISPLAY,
    SPDRP_HARDWAREID, SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    SP_DEVINFO_DATA,
};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DISPLAYCONFIG_TARGET_DEVICE_NAME, QDC_ALL_PATHS, SDC_ALLOW_CHANGES, SDC_APPLY,
    SDC_TOPOLOGY_EXTEND, SDC_TOPOLOGY_INTERNAL, SDC_USE_SUPPLIED_DISPLAY_CONFIG,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_TYPE, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, DM_PELSHEIGHT, DM_PELSWIDTH,
    ENUM_CURRENT_SETTINGS,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_NO_BUFFERING, FILE_FLAG_OVERLAPPED,
    FILE_FLAG_WRITE_THROUGH, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE,
};
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, GetOverlappedResultEx, OVERLAPPED};

const VDD_HARDWARE_ID: &str = "root\\parsec\\vda";
const NATIVE_VDD_HARDWARE_ID: &str = "root\\p2premotevdd";
const LEGACY_MTT_HARDWARE_ID: &str = "root\\mttvdd";
// {00b41627-04c4-429e-a26e-0265cf50c8fa}
const VDD_ADAPTER_GUID: GUID = GUID::from_u128(0x00b41627_04c4_429e_a26e_0265cf50c8fa);
const VDD_IOCTL_ADD: u32 = 0x0022_e004;
const VDD_IOCTL_REMOVE: u32 = 0x0022_a008;
const VDD_IOCTL_UPDATE: u32 = 0x0022_a00c;
const VDD_IOCTL_VERSION: u32 = 0x0022_e010;

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 0x0000_0001;
const DISPLAYCONFIG_MODE_IDX_INVALID: u32 = u32::MAX;
const GENERIC_READ_WRITE: u32 = 0xC000_0000;
const KEEPALIVE_INTERVAL_MS: u64 = 180;
pub const MAX_VIRTUAL_DISPLAYS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VddDriverState {
    NotInstalled,
    Active,
    Disabled,
    RestartRequired,
    Problem(u32),
}

#[derive(Debug, Clone)]
pub struct VddStatusSnapshot {
    pub driver_state: VddDriverState,
    pub pipe_ready: bool,
    pub virtual_monitor_attached: bool,
    pub virtual_display_count: usize,
    pub virtual_display_names: Vec<String>,
    pub virtual_display_name: Option<String>,
    pub virtual_resolution: Option<(u32, u32, u32)>,
    pub physical_monitor_count: usize,
    pub total_active_monitors: usize,
    pub config_dir: PathBuf,
}

impl VddStatusSnapshot {
    pub fn summary_text(&self) -> String {
        match self.driver_state {
            VddDriverState::NotInstalled => {
                if query_hardware_state(LEGACY_MTT_HARDWARE_ID) != VddDriverState::NotInstalled {
                    "检测到旧版常驻驱动，点安装升级为零残留".to_string()
                } else {
                    "未安装驱动（点下方按钮一键安装）".to_string()
                }
            }
            VddDriverState::Disabled => "驱动已安装但未启用".to_string(),
            VddDriverState::RestartRequired => "驱动需重启系统生效".to_string(),
            VddDriverState::Problem(code) => format!("驱动异常 (错误码 {code})"),
            VddDriverState::Active => {
                if self.virtual_monitor_attached {
                    let res = self
                        .virtual_resolution
                        .map(|(w, h, hz)| format!("{w}×{h} @ {hz}Hz"))
                        .unwrap_or_else(|| "运行中".to_string());
                    let priv_tag = if self.physical_monitor_count == 0 {
                        " · 仅虚拟屏(隐私)"
                    } else {
                        " · 物理+虚拟双屏并行"
                    };
                    if self.virtual_display_count > 1 {
                        format!(
                            "已创建 {} 块虚拟屏 ({res}{priv_tag})",
                            self.virtual_display_count
                        )
                    } else {
                        format!("虚拟屏运行中 ({res}{priv_tag})")
                    }
                } else {
                    "驱动就绪 · 未建虚拟屏（系统设置无残留）".to_string()
                }
            }
        }
    }
}

struct OwnedHandle(HANDLE);

// SAFETY: Access to OwnedHandle is serialized by VDD_RUNTIME Mutex.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_invalid() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct ActiveVirtualEntry {
    driver_index: u16,
    gdi_name: Option<String>,
}

struct VddRuntime {
    handle: Option<OwnedHandle>,
    active: Vec<ActiveVirtualEntry>,
    keepalive_flag: Option<Arc<AtomicBool>>,
}

impl VddRuntime {
    fn ensure_handle(&mut self) -> anyhow::Result<HANDLE> {
        if let Some(ref h) = self.handle {
            return Ok(h.0);
        }
        let raw = open_parsec_vdd_handle()?;
        self.handle = Some(OwnedHandle(raw));
        Ok(raw)
    }

    fn stop_keepalive_and_close(&mut self) {
        if let Some(flag) = self.keepalive_flag.take() {
            flag.store(false, Ordering::SeqCst);
        }
        self.handle = None;
    }
}

static VDD_RUNTIME: LazyLock<Mutex<VddRuntime>> = LazyLock::new(|| {
    Mutex::new(VddRuntime {
        handle: None,
        active: Vec::new(),
        keepalive_flag: None,
    })
});

struct NativeEntry {
    index: u16,
    gdi_name: Option<String>,
}

static NATIVE_RUNTIME: LazyLock<Mutex<Vec<NativeEntry>>> =
    LazyLock::new(|| Mutex::new(Vec::new()));

/// True when the in-house IddCx driver is installed.  It takes precedence over
/// Parsec VDD when both are present.
fn native_backend_active() -> bool {
    crate::vdd_native::is_available()
}

fn native_profile_for_width(width: u32) -> u32 {
    if width >= 3840 {
        2
    } else if width >= 2560 {
        1
    } else {
        0
    }
}

fn create_native_display(
    width: u32,
    height: u32,
    fps: u32,
) -> anyhow::Result<(VddStatusSnapshot, Option<String>)> {
    let before = query_vdd_status();
    if before.virtual_display_names.len() >= MAX_VIRTUAL_DISPLAYS {
        anyhow::bail!("最多支持同时创建 {MAX_VIRTUAL_DISPLAYS} 块虚拟显示器");
    }

    let w = width.clamp(640, 7680);
    let h = height.clamp(480, 4320);
    let r = fps.clamp(30, 240);

    let created = crate::vdd_native::create(w, h, r, native_profile_for_width(w))?;
    {
        let mut runtime = NATIVE_RUNTIME
            .lock()
            .map_err(|_| anyhow::anyhow!("原生 VDD 运行时锁异常"))?;
        runtime.push(NativeEntry {
            index: created.index,
            gdi_name: None,
        });
    }

    let desired = before.virtual_display_names.len() + 1;
    let mut names = active_virtual_display_names();
    for attempt in 0..12 {
        if names.len() >= desired {
            break;
        }
        if attempt == 2 {
            /* IddCx monitors arrive with an inactive path; extend onto them. */
            let _ = activate_inactive_parsec_paths();
        }
        thread::sleep(Duration::from_millis(200));
        names = active_virtual_display_names();
    }

    if names.len() < desired {
        let _ = crate::vdd_native::destroy(created.index);
        if let Ok(mut runtime) = NATIVE_RUNTIME.lock() {
            runtime.retain(|entry| entry.index != created.index);
        }
        anyhow::bail!("未能激活虚拟显示器输出路径，请检查驱动状态后重试");
    }

    let before_set: std::collections::HashSet<&str> =
        before.virtual_display_names.iter().map(|s| s.as_str()).collect();
    let created_name = names
        .iter()
        .find(|name| !before_set.contains(name.as_str()))
        .cloned()
        .or_else(|| names.last().cloned());

    if let Some(ref gdi_name) = created_name {
        if let Ok(mut runtime) = NATIVE_RUNTIME.lock() {
            if let Some(entry) = runtime.iter_mut().find(|entry| entry.index == created.index) {
                entry.gdi_name = Some(gdi_name.clone());
            }
        }
        if let Err(e) = set_gdi_display_mode_with_fallback(gdi_name, w, h, r) {
            warn!(%gdi_name, w, h, r, "set_gdi_display_mode fallback warning: {e}");
        }
        thread::sleep(Duration::from_millis(200));
    }

    let snapshot = query_vdd_status();
    info!(
        index = created.index,
        count = snapshot.virtual_display_count,
        ?created_name,
        w,
        h,
        r,
        "native IddCx virtual display created"
    );
    Ok((snapshot, created_name))
}

fn remove_native_display(target_gdi_name: Option<&str>) -> anyhow::Result<VddStatusSnapshot> {
    let before = query_vdd_status();
    if before.virtual_display_count == 0 {
        if let Ok(mut runtime) = NATIVE_RUNTIME.lock() {
            runtime.clear();
        }
        return Ok(before);
    }

    let victim = {
        let mut runtime = NATIVE_RUNTIME
            .lock()
            .map_err(|_| anyhow::anyhow!("原生 VDD 运行时锁异常"))?;
        let position = target_gdi_name
            .and_then(|target| {
                runtime.iter().position(|entry| {
                    entry
                        .gdi_name
                        .as_deref()
                        .is_some_and(|name| name.eq_ignore_ascii_case(target))
                })
            })
            .or_else(|| runtime.len().checked_sub(1));
        position.map(|index| runtime.remove(index))
    };

    if let Some(entry) = victim {
        crate::vdd_native::destroy(entry.index)?;
    }

    for _ in 0..10 {
        thread::sleep(Duration::from_millis(150));
        let now = query_vdd_status();
        if now.virtual_display_count < before.virtual_display_count {
            return Ok(now);
        }
    }
    Ok(query_vdd_status())
}

fn detach_native_displays() -> anyhow::Result<VddStatusSnapshot> {
    let indices: Vec<u16> = {
        let mut runtime = NATIVE_RUNTIME
            .lock()
            .map_err(|_| anyhow::anyhow!("原生 VDD 运行时锁异常"))?;
        runtime.drain(..).map(|entry| entry.index).collect()
    };
    for index in indices {
        let _ = crate::vdd_native::destroy(index);
    }
    for _ in 0..15 {
        thread::sleep(Duration::from_millis(150));
        if query_vdd_status().virtual_display_count == 0 {
            break;
        }
    }
    Ok(query_vdd_status())
}


fn spawn_keepalive_if_needed(rt: &mut VddRuntime) {
    if rt
        .keepalive_flag
        .as_ref()
        .is_some_and(|f| f.load(Ordering::Relaxed))
    {
        return;
    }
    let flag = Arc::new(AtomicBool::new(true));
    let flag_bg = flag.clone();
    rt.keepalive_flag = Some(flag);
    let _ = thread::Builder::new()
        .name("p2p-vdd-keepalive".to_string())
        .spawn(move || {
            while flag_bg.load(Ordering::Relaxed) {
                {
                    let mut guard = match VDD_RUNTIME.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if guard.active.is_empty() || !flag_bg.load(Ordering::Relaxed) {
                        guard.keepalive_flag = None;
                        guard.handle = None;
                        break;
                    }
                    if let Some(ref owned) = guard.handle {
                        let _ = vdd_ioctl(owned.0, VDD_IOCTL_UPDATE, None, 1000);
                    }
                }
                thread::sleep(Duration::from_millis(KEEPALIVE_INTERVAL_MS));
            }
        });
}

pub fn is_vdd_driver_ready() -> bool {
    query_hardware_state(VDD_HARDWARE_ID) == VddDriverState::Active
        || crate::vdd_native::is_available()
}

pub fn active_virtual_display_names() -> Vec<String> {
    let mut entries: Vec<(u32, String)> = Vec::new();
    if let Ok((paths, _modes)) = query_all_display_paths() {
        let mut seen = std::collections::HashSet::new();
        for p in &paths {
            if (p.flags & DISPLAYCONFIG_PATH_ACTIVE) == 0 || !is_parsec_vdd_path(p) {
                continue;
            }
            let key = (
                p.targetInfo.adapterId.LowPart,
                p.targetInfo.adapterId.HighPart,
                p.targetInfo.id,
            );
            if !seen.insert(key) {
                continue;
            }
            if let Some(gdi_name) = query_source_gdi_name(p) {
                entries.push((p.targetInfo.id, gdi_name));
            }
        }
    }
    entries.sort_by_key(|(id, _)| *id);
    entries.into_iter().map(|(_, name)| name).collect()
}

pub fn query_vdd_status() -> VddStatusSnapshot {
    let parsec_state = query_hardware_state(VDD_HARDWARE_ID);
    let native_state = query_hardware_state(NATIVE_VDD_HARDWARE_ID);
    let native_ready = crate::vdd_native::is_available();
    let driver_state = if parsec_state == VddDriverState::Active || native_ready {
        VddDriverState::Active
    } else if matches!(
        native_state,
        VddDriverState::Problem(31) | VddDriverState::Problem(52)
    ) {
        /*
         * 31 = CM_PROB_FAILED_ADD, 52 = CM_PROB_UNSIGNED_DRIVER.  A freshly
         * installed test-signed driver lands here until the reboot activates
         * testsigning, so surface it as "restart required" instead of a
         * generic problem code.
         */
        VddDriverState::RestartRequired
    } else if native_state != VddDriverState::NotInstalled {
        native_state
    } else {
        parsec_state
    };
    let pipe_ready = if driver_state == VddDriverState::Active {
        native_ready
            || (parsec_state == VddDriverState::Active && probe_parsec_vdd_interface())
    } else {
        false
    };

    let mut vdd_entries: Vec<(u32, String)> = Vec::new();
    let mut physical_monitor_count = 0usize;
    let mut total_active_monitors = 0usize;

    if let Ok((paths, _modes)) = query_all_display_paths() {
        let mut seen_active_targets = std::collections::HashSet::new();
        for p in &paths {
            let is_active = (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0;
            if !is_active {
                continue;
            }
            let key = (
                p.targetInfo.adapterId.LowPart,
                p.targetInfo.adapterId.HighPart,
                p.targetInfo.id,
            );
            if !seen_active_targets.insert(key) {
                continue;
            }
            total_active_monitors += 1;
            if is_parsec_vdd_path(p) {
                if let Some(gdi_name) = query_source_gdi_name(p) {
                    vdd_entries.push((p.targetInfo.id, gdi_name));
                }
            } else {
                physical_monitor_count += 1;
            }
        }
    }

    vdd_entries.sort_by_key(|(id, _)| *id);
    let virtual_display_names: Vec<String> =
        vdd_entries.into_iter().map(|(_, name)| name).collect();
    let virtual_display_count = virtual_display_names.len();
    let virtual_monitor_attached = virtual_display_count > 0;
    let virtual_display_name = virtual_display_names.last().cloned();
    let virtual_resolution = virtual_display_name
        .as_deref()
        .and_then(query_current_gdi_mode);

    VddStatusSnapshot {
        driver_state,
        pipe_ready,
        virtual_monitor_attached,
        virtual_display_count,
        virtual_display_names,
        virtual_display_name,
        virtual_resolution,
        physical_monitor_count,
        total_active_monitors,
        config_dir: PathBuf::from(r"SOFTWARE\Parsec\vdd"),
    }
}

fn ensure_driver_active(snap: &VddStatusSnapshot) -> anyhow::Result<()> {
    match snap.driver_state {
        VddDriverState::NotInstalled => {
            if query_hardware_state(LEGACY_MTT_HARDWARE_ID) != VddDriverState::NotInstalled {
                anyhow::bail!("检测到旧版常驻 MttVDD 驱动，请先在电脑端点击「安装虚拟屏驱动」升级为零残留驱动");
            }
            anyhow::bail!("尚未安装虚拟显示器驱动，请先点击「安装虚拟屏驱动」");
        }
        VddDriverState::Disabled => {
            anyhow::bail!("虚拟显示器驱动已被禁用，请先启用设备");
        }
        VddDriverState::RestartRequired => {
            anyhow::bail!("虚拟显示器驱动需要重启系统后生效");
        }
        VddDriverState::Problem(c) => {
            anyhow::bail!("虚拟显示器驱动状态异常 (错误码 {c})");
        }
        VddDriverState::Active => Ok(()),
    }
}

/// Checks whether `(width, height, fps)` is already covered by ParsecVDD's built-in EDID mode table.
pub fn is_builtin_parsec_mode(width: u32, height: u32, fps: u32) -> bool {
    let presets_all: &[(u32, u32)] = &[
        (4096, 2160),
        (3840, 2160),
        (3840, 1600),
        (3840, 1080),
        (3440, 1440),
        (3200, 1800),
        (2880, 1620),
        (2560, 1600),
        (2560, 1440),
        (2560, 1080),
        (1920, 1080),
        (1600, 1200),
    ];
    let presets_60_144_240: &[(u32, u32)] = &[
        (2048, 1152),
        (1920, 1200),
        (1680, 1050),
        (1600, 900),
        (1440, 900),
        (1366, 768),
        (1280, 800),
        (1280, 720),
    ];
    let presets_60_only: &[(u32, u32)] = &[
        (3240, 2160),
        (3000, 2000),
        (2880, 1800),
        (2736, 1824),
        (2496, 1664),
        (2256, 1504),
        (1800, 1200),
    ];

    if presets_all.contains(&(width, height)) {
        matches!(fps, 24 | 30 | 60 | 144 | 240)
    } else if presets_60_144_240.contains(&(width, height)) {
        matches!(fps, 60 | 144 | 240)
    } else if presets_60_only.contains(&(width, height)) {
        fps == 60
    } else {
        false
    }
}

/// Encodes ParsecVDD's 16-bit big-endian driver monitor index used by `VDD_IOCTL_REMOVE`.
pub fn encode_remove_index_be(driver_index: u16) -> [u8; 2] {
    driver_index.to_be_bytes()
}

fn upsert_parsec_custom_mode(width: u32, height: u32, fps: u32) {
    if is_builtin_parsec_mode(width, height, fps) {
        return;
    }
    // ParsecVDD reads slots 0..4 under HKLM\SOFTWARE\Parsec\vdd\<slot> (width/height/hz REG_DWORD).
    let subkey = "SOFTWARE\\Parsec\\vdd\\0\0";
    let subkey_w: Vec<u16> = subkey.encode_utf16().collect();
    unsafe {
        let mut hkey = HKEY::default();
        if RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        ) != ERROR_SUCCESS
        {
            warn!("Could not open HKLM\\SOFTWARE\\Parsec\\vdd\\0 for custom resolution");
            return;
        }
        for (name, val) in [("w\0", width), ("h\0", height), ("hz\0", fps)] {
            let name_w: Vec<u16> = name.encode_utf16().collect();
            let bytes = val.to_le_bytes();
            let _ = RegSetValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                0,
                REG_DWORD,
                Some(&bytes),
            );
        }
        let _ = RegCloseKey(hkey);
    }
}

/// Hot-plugs one additional independent virtual display (up to `MAX_VIRTUAL_DISPLAYS = 3`)
/// via ParsecVDD IOCTL (`IddCxMonitorArrival`). Leaves Windows Display Settings clean when 0 exist.
pub fn create_virtual_display(
    width: u32,
    height: u32,
    fps: u32,
) -> anyhow::Result<(VddStatusSnapshot, Option<String>)> {
    if native_backend_active() {
        return create_native_display(width, height, fps);
    }

    let before = query_vdd_status();
    ensure_driver_active(&before)?;

    let before_names = before.virtual_display_names.clone();
    if before_names.len() >= MAX_VIRTUAL_DISPLAYS {
        anyhow::bail!("最多支持同时创建 {MAX_VIRTUAL_DISPLAYS} 块虚拟显示器");
    }

    let w = width.clamp(640, 7680);
    let h = height.clamp(480, 4320);
    let r = fps.clamp(30, 240);

    upsert_parsec_custom_mode(w, h, r);

    let driver_idx = {
        let mut rt = VDD_RUNTIME
            .lock()
            .map_err(|_| anyhow::anyhow!("VDD 运行时锁异常"))?;
        if rt.active.len() >= MAX_VIRTUAL_DISPLAYS {
            anyhow::bail!("最多支持同时创建 {MAX_VIRTUAL_DISPLAYS} 块虚拟显示器");
        }
        let handle = rt.ensure_handle()?;
        spawn_keepalive_if_needed(&mut rt);

        let raw_idx = vdd_ioctl(handle, VDD_IOCTL_ADD, None, 5000)?;
        if raw_idx > 15 {
            if rt.active.is_empty() {
                rt.stop_keepalive_and_close();
            }
            anyhow::bail!("ParsecVDD 添加虚拟屏幕失败 (返回索引={raw_idx})");
        }
        let idx = raw_idx as u16;
        let _ = vdd_ioctl(handle, VDD_IOCTL_UPDATE, None, 1000);
        rt.active.push(ActiveVirtualEntry {
            driver_index: idx,
            gdi_name: None,
        });
        idx
    };

    // Wait for Windows PnP + DWM to activate the new virtual display target
    let desired_count = before_names.len() + 1;
    let mut after_names = active_virtual_display_names();
    for attempt in 0..8 {
        if after_names.len() >= desired_count {
            break;
        }
        if attempt == 3 {
            let _ = activate_inactive_parsec_paths();
        }
        thread::sleep(Duration::from_millis(200));
        after_names = active_virtual_display_names();
    }

    if after_names.is_empty() {
        let _ = remove_virtual_display_by_driver_index(driver_idx);
        anyhow::bail!("未能激活虚拟显示器输出路径，请检查驱动状态后重试");
    }

    let before_set: std::collections::HashSet<&str> =
        before_names.iter().map(|s| s.as_str()).collect();
    let created_name = after_names
        .iter()
        .find(|n| !before_set.contains(n.as_str()))
        .cloned()
        .or_else(|| after_names.last().cloned());

    if let Some(ref gdi_name) = created_name {
        if let Ok(mut rt) = VDD_RUNTIME.lock() {
            if let Some(entry) = rt.active.iter_mut().find(|e| e.driver_index == driver_idx) {
                entry.gdi_name = Some(gdi_name.clone());
            }
        }
        if let Err(e) = set_gdi_display_mode_with_fallback(gdi_name, w, h, r) {
            warn!(%gdi_name, w, h, r, "set_gdi_display_mode fallback warning: {e}");
        }
        thread::sleep(Duration::from_millis(200));
    }

    let final_snap = query_vdd_status();
    info!(
        driver_idx,
        count = final_snap.virtual_display_count,
        ?created_name,
        w,
        h,
        r,
        physical = final_snap.physical_monitor_count,
        "ParsecVDD virtual display created"
    );
    Ok((final_snap, created_name))
}

/// Unplugs one active virtual display completely from Windows Display Settings.
/// Never removes the final display when no physical monitor is present (prevents headless blackout).
pub fn remove_virtual_display(target_gdi_name: Option<&str>) -> anyhow::Result<VddStatusSnapshot> {
    let snap = query_vdd_status();
    if snap.virtual_display_count == 0 {
        if let Ok(mut runtime) = NATIVE_RUNTIME.lock() {
            runtime.clear();
        }
        let mut rt = VDD_RUNTIME.lock().ok();
        if let Some(ref mut g) = rt {
            g.active.clear();
            g.stop_keepalive_and_close();
        }
        return Ok(snap);
    }

    if native_backend_active() {
        if snap.virtual_display_count == 1 && snap.physical_monitor_count == 0 {
            anyhow::bail!("当前未检测到物理显示器，为防黑屏失联保留至少 1 块虚拟显示器");
        }
        return remove_native_display(target_gdi_name);
    }

    if snap.virtual_display_count == 1 && snap.physical_monitor_count == 0 {
        anyhow::bail!("当前未检测到物理显示器，为防黑屏失联保留至少 1 块虚拟显示器");
    }

    let victim_driver_idx = resolve_victim_driver_index(target_gdi_name);
    if let Some(idx) = victim_driver_idx {
        remove_virtual_display_by_driver_index(idx)?;
    } else if let Some(name) = target_gdi_name {
        // Fallback if runtime wasn't creator: deactivate CCD path if driver index unknown
        deactivate_parsec_path_by_gdi(name)?;
    }

    // Re-ensure at least 1 physical display is active if all virtual monitors are gone
    let after_check = query_vdd_status();
    if after_check.total_active_monitors == 0 {
        let _ = restore_physical_monitor_ccd();
    }

    for _ in 0..5 {
        thread::sleep(Duration::from_millis(160));
        let now = query_vdd_status();
        if now.virtual_display_count < snap.virtual_display_count {
            return Ok(now);
        }
    }

    Ok(query_vdd_status())
}

fn resolve_victim_driver_index(target_gdi_name: Option<&str>) -> Option<u16> {
    if let Some(target_name) = target_gdi_name {
        // 1. Check in-memory runtime mapping
        if let Ok(rt) = VDD_RUNTIME.lock() {
            if let Some(found) = rt
                .active
                .iter()
                .find(|e| e.gdi_name.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(target_name)))
            {
                return Some(found.driver_index);
            }
        }
        // 2. Infer from CCD target device path (&UID{256 + idx})
        if let Ok((paths, _)) = query_all_display_paths() {
            for p in &paths {
                if (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0 && is_parsec_vdd_path(p) {
                    if query_source_gdi_name(p).as_deref().is_some_and(|n| n.eq_ignore_ascii_case(target_name)) {
                        if let Some(path_str) = query_target_device_path(p) {
                            if let Some(uid_idx) = parse_uid_driver_index(&path_str) {
                                return Some(uid_idx);
                            }
                        }
                    }
                }
            }
        }
    }

    if let Ok(rt) = VDD_RUNTIME.lock() {
        return rt.active.last().map(|e| e.driver_index);
    }
    None
}

fn remove_virtual_display_by_driver_index(driver_index: u16) -> anyhow::Result<()> {
    let mut rt = VDD_RUNTIME
        .lock()
        .map_err(|_| anyhow::anyhow!("VDD 运行时锁异常"))?;
    let handle = rt.ensure_handle()?;
    let be = encode_remove_index_be(driver_index);
    let _ = vdd_ioctl(handle, VDD_IOCTL_REMOVE, Some(&be), 1000)?;
    let _ = vdd_ioctl(handle, VDD_IOCTL_UPDATE, None, 1000);
    rt.active.retain(|e| e.driver_index != driver_index);
    if rt.active.is_empty() {
        rt.stop_keepalive_and_close();
    }
    info!(driver_index, remaining = rt.active.len(), "ParsecVDD virtual display unplugged");
    Ok(())
}

/// Attaches the virtual display (Extend or Privacy-only) at `(width, height, fps)`.
pub fn attach_virtual_display(
    width: u32,
    height: u32,
    fps: u32,
    privacy_mode: bool,
) -> anyhow::Result<VddStatusSnapshot> {
    let snap = query_vdd_status();
    ensure_driver_active(&snap)?;

    let after = if snap.virtual_display_count == 0 {
        create_virtual_display(width, height, fps)?.0
    } else {
        if let Some(ref gdi_name) = snap.virtual_display_name {
            // 先通过 set_display_resolution 刷新虚拟屏驱动模式表（Parsec/自研 IddCx）再切 Hz，
            // 避免虚拟屏已有实例切 120/144/240Hz 时因模式未注册而静默退回 60Hz。
            let _ = set_display_resolution(
                gdi_name,
                true,
                width.clamp(640, 7680),
                height.clamp(480, 4320),
                fps.clamp(30, 240),
            );
        }
        query_vdd_status()
    };

    if !after.virtual_monitor_attached {
        anyhow::bail!("未能激活虚拟显示器输出路径");
    }

    if privacy_mode {
        switch_to_virtual_only_ccd()?;
        thread::sleep(Duration::from_millis(300));
    } else if after.physical_monitor_count == 0 {
        let _ = restore_physical_monitor_ccd();
        thread::sleep(Duration::from_millis(250));
    }

    Ok(query_vdd_status())
}

/// Unplugs ALL virtual displays cleanly in reverse order and restores physical monitors if present.
/// After detaching, Windows Settings -> Display shows zero virtual displays.
pub fn detach_virtual_display() -> anyhow::Result<VddStatusSnapshot> {
    let snap = query_vdd_status();
    let (paths, _) = query_all_display_paths()?;
    let has_physical = paths.iter().any(|p| !is_parsec_vdd_path(p));
    if !has_physical && snap.virtual_monitor_attached {
        anyhow::bail!("当前未检测到物理显示器，为防黑屏失联保留虚拟显示器");
    }

    if native_backend_active() {
        return detach_native_displays();
    }

    // Restore physical monitor BEFORE unplugging virtual screens so Windows doesn't drop to 0 displays.
    if snap.physical_monitor_count == 0 && has_physical {
        let _ = restore_physical_monitor_ccd();
        thread::sleep(Duration::from_millis(250));
    }

    {
        let mut rt = VDD_RUNTIME
            .lock()
            .map_err(|_| anyhow::anyhow!("VDD 运行时锁异常"))?;
        if let Ok(handle) = rt.ensure_handle() {
            let indices: Vec<u16> = if rt.active.is_empty() {
                (0u16..MAX_VIRTUAL_DISPLAYS as u16).rev().collect()
            } else {
                rt.active.iter().rev().map(|e| e.driver_index).collect()
            };
            for idx in indices {
                let be = encode_remove_index_be(idx);
                let _ = vdd_ioctl(handle, VDD_IOCTL_REMOVE, Some(&be), 1000);
            }
            let _ = vdd_ioctl(handle, VDD_IOCTL_UPDATE, None, 1000);
        }
        rt.active.clear();
        rt.stop_keepalive_and_close();
    }

    thread::sleep(Duration::from_millis(300));
    Ok(query_vdd_status())
}

fn open_parsec_vdd_handle() -> anyhow::Result<HANDLE> {
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            Some(&VDD_ADAPTER_GUID),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )?;
        if dev_info.is_invalid() {
            anyhow::bail!("无法枚举 ParsecVDD 设备接口");
        }

        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };

        let mut found_handle: Option<HANDLE> = None;
        let mut idx = 0u32;
        while SetupDiEnumDeviceInterfaces(dev_info, None, &VDD_ADAPTER_GUID, idx, &mut iface).is_ok() {
            idx += 1;
            let mut req_size = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                None,
                0,
                Some(&mut req_size),
                None,
            );
            if req_size < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 {
                continue;
            }
            let mut buf = vec![0u8; req_size as usize];
            let detail_ptr = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail_ptr).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;

            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                Some(detail_ptr),
                req_size,
                Some(&mut req_size),
                None,
            )
            .is_ok()
            {
                let dev_path_ptr = std::ptr::addr_of!((*detail_ptr).DevicePath) as *const u16;
                if let Ok(h) = CreateFileW(
                    PCWSTR(dev_path_ptr),
                    GENERIC_READ_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL
                        | FILE_FLAG_NO_BUFFERING
                        | FILE_FLAG_OVERLAPPED
                        | FILE_FLAG_WRITE_THROUGH,
                    None,
                ) {
                    if h != INVALID_HANDLE_VALUE && !h.is_invalid() {
                        found_handle = Some(h);
                        break;
                    }
                }
            }
        }
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        found_handle.ok_or_else(|| anyhow::anyhow!("无法打开 ParsecVDD 驱动句柄，请确认驱动已正常启动"))
    }
}

fn probe_parsec_vdd_interface() -> bool {
    let Ok(h) = open_parsec_vdd_handle() else {
        return false;
    };
    let ver = vdd_ioctl(h, VDD_IOCTL_VERSION, None, 1000);
    unsafe {
        let _ = CloseHandle(h);
    }
    ver.is_ok()
}

fn vdd_ioctl(
    handle: HANDLE,
    code: u32,
    data: Option<&[u8]>,
    timeout_ms: u32,
) -> anyhow::Result<u32> {
    if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
        anyhow::bail!("无效的 ParsecVDD 句柄");
    }
    let mut in_buf = [0u8; 32];
    if let Some(bytes) = data {
        let n = bytes.len().min(in_buf.len());
        in_buf[..n].copy_from_slice(&bytes[..n]);
    }
    let mut out_val: u32 = 0;
    unsafe {
        let ev = CreateEventW(None, true, false, None)?;
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        let _ = DeviceIoControl(
            handle,
            code,
            Some(in_buf.as_ptr() as *const _),
            in_buf.len() as u32,
            Some(&mut out_val as *mut u32 as *mut _),
            std::mem::size_of::<u32>() as u32,
            None,
            Some(&mut ov),
        );
        let mut transferred: u32 = 0;
        let ok = GetOverlappedResultEx(handle, &ov, &mut transferred, timeout_ms, false);
        if ok.is_err() {
            let _ = CancelIoEx(handle, Some(&ov));
            let _ = GetOverlappedResult(handle, &ov, &mut transferred, true);
            let _ = CloseHandle(ev);
            return Err(ok.unwrap_err().into());
        }
        let _ = CloseHandle(ev);
        Ok(out_val)
    }
}

fn activate_inactive_parsec_paths() -> anyhow::Result<()> {
    let (mut paths, modes) = query_all_display_paths()?;
    let mut activated = false;
    let mut seen_targets = std::collections::HashSet::new();
    for p in &mut paths {
        if !is_parsec_vdd_path(p) || (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0 {
            continue;
        }
        let key = (
            p.targetInfo.adapterId.LowPart,
            p.targetInfo.adapterId.HighPart,
            p.targetInfo.id,
        );
        if seen_targets.insert(key) {
            p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
            p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            activated = true;
            /* Only one virtual target at a time; activating duplicate paths fails. */
            break;
        }
    }
    if !activated {
        return Ok(());
    }
    let rc = unsafe {
        SetDisplayConfig(
            Some(&paths),
            Some(&modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    if rc != ERROR_SUCCESS.0 as i32 {
        eprintln!("[vdd] SetDisplayConfig(vdd path) failed rc={rc}");
        let rc2 = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        if rc2 != 0 {
            eprintln!("[vdd] SetDisplayConfig(extend) failed rc={rc2}");
        }
    }
    Ok(())
}

fn deactivate_parsec_path_by_gdi(target_gdi: &str) -> anyhow::Result<()> {
    let (mut paths, modes) = query_all_display_paths()?;
    let mut changed = false;
    for p in &mut paths {
        if (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0 && is_parsec_vdd_path(p) {
            if query_source_gdi_name(p)
                .as_deref()
                .is_some_and(|n| n.eq_ignore_ascii_case(target_gdi))
            {
                p.flags &= !DISPLAYCONFIG_PATH_ACTIVE;
                changed = true;
            }
        }
    }
    if changed {
        let _ = unsafe {
            SetDisplayConfig(
                Some(&paths),
                Some(&modes),
                SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
            )
        };
    }
    Ok(())
}

fn restore_physical_monitor_ccd() -> anyhow::Result<()> {
    let (mut paths, modes) = query_all_display_paths()?;
    let mut changed = false;
    for p in &mut paths {
        if !is_parsec_vdd_path(p) {
            p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
            p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            changed = true;
            break;
        }
    }
    if changed {
        let rc = unsafe {
            SetDisplayConfig(
                Some(&paths),
                Some(&modes),
                SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
            )
        };
        if rc != ERROR_SUCCESS.0 as i32 {
            let _ = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_INTERNAL) };
        }
    }
    Ok(())
}

fn switch_to_virtual_only_ccd() -> anyhow::Result<()> {
    let (mut paths, modes) = query_all_display_paths()?;
    let mut vdd_active = false;
    for p in &mut paths {
        if is_parsec_vdd_path(p) {
            p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
            p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_MODE_IDX_INVALID;
            vdd_active = true;
        } else {
            p.flags &= !DISPLAYCONFIG_PATH_ACTIVE;
        }
    }
    if !vdd_active {
        anyhow::bail!("未找到可切换的虚拟显示器路径");
    }

    let rc = unsafe {
        SetDisplayConfig(
            Some(&paths),
            Some(&modes),
            SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES,
        )
    };
    if rc != ERROR_SUCCESS.0 as i32 {
        let _ = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
        anyhow::bail!("切换至仅虚拟屏隐私模式失败 (SetDisplayConfig={rc})");
    }
    Ok(())
}

fn set_gdi_display_mode_with_fallback(
    gdi_name: &str,
    width: u32,
    height: u32,
    fps: u32,
) -> anyhow::Result<()> {
    if set_gdi_display_mode(gdi_name, width, height, fps).is_ok() {
        return Ok(());
    }
    let candidates: &[u32] = if fps >= 90 { &[240, 144, 120, 60] } else { &[60, 144] };
    for &alt_fps in candidates {
        if alt_fps != fps && set_gdi_display_mode(gdi_name, width, height, alt_fps).is_ok() {
            return Ok(());
        }
    }
    set_gdi_display_mode(gdi_name, 1920, 1080, 60)
}

fn set_gdi_display_mode(gdi_name: &str, width: u32, height: u32, fps: u32) -> anyhow::Result<()> {
    let dev_w: Vec<u16> = format!("{gdi_name}\0").encode_utf16().collect();
    unsafe {
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if !EnumDisplaySettingsW(PCWSTR(dev_w.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            anyhow::bail!("EnumDisplaySettingsW failed for {gdi_name}");
        }
        dm.dmPelsWidth = width;
        dm.dmPelsHeight = height;
        dm.dmDisplayFrequency = fps;
        dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;

        let rc = ChangeDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            Some(&dm),
            HWND::default(),
            CDS_TYPE(0),
            None,
        );
        if rc != DISP_CHANGE_SUCCESSFUL {
            anyhow::bail!("ChangeDisplaySettingsExW returned {rc:?} for {gdi_name} ({width}x{height}@{fps})");
        }
    }
    Ok(())
}

pub fn query_display_mode(gdi_name: &str) -> Option<(u32, u32, u32)> {
    query_current_gdi_mode(gdi_name)
}

/// Applies `(width, height)` cleanly on an active virtual or physical monitor.
/// Virtual monitors support arbitrary custom modes; physical monitors only switch to
/// an OS-advertised mode matching `(width, height)` so out-of-range timings are never forced.
pub fn set_display_resolution(
    gdi_name: &str,
    is_virtual: bool,
    width: u32,
    height: u32,
    fps: u32,
) -> anyhow::Result<(u32, u32, u32)> {
    let w = width.clamp(640, 7680) & !1;
    let h = height.clamp(360, 4320) & !1;
    let req_fps = fps.clamp(30, 240);
    let current = query_current_gdi_mode(gdi_name);
    if let Some((cw, ch, cfps)) = current {
        if cw == w && ch == h && cfps == req_fps {
            return Ok((cw, ch, cfps));
        }
    }

    if is_virtual {
        if native_backend_active() {
            let driver_idx = NATIVE_RUNTIME
                .lock()
                .ok()
                .and_then(|rt| {
                    rt.iter()
                        .find(|e| e.gdi_name.as_deref() == Some(gdi_name))
                        .or_else(|| rt.first())
                        .map(|e| e.index)
                })
                .unwrap_or(0);
            let _ = crate::vdd_native::update_modes(driver_idx, w, h, req_fps);
            thread::sleep(Duration::from_millis(120));
        } else {
            upsert_parsec_custom_mode(w, h, req_fps);
            if let Ok(mut rt) = VDD_RUNTIME.lock() {
                if rt.handle.is_some() {
                    if let Ok(handle) = rt.ensure_handle() {
                        let _ = vdd_ioctl(handle, VDD_IOCTL_UPDATE, None, 1000);
                    }
                }
            }
            thread::sleep(Duration::from_millis(120));
        }

        let mut candidates = vec![req_fps];
        if let Some((_, _, cur_hz)) = current {
            if !candidates.contains(&cur_hz) {
                candidates.push(cur_hz);
            }
        }
        for hz in [240, 144, 120, 90, 60] {
            if !candidates.contains(&hz) {
                candidates.push(hz);
            }
        }
        for hz in candidates {
            if set_gdi_display_mode(gdi_name, w, h, hz).is_ok() {
                thread::sleep(Duration::from_millis(150));
                if let Some((aw, ah, ahz)) = query_current_gdi_mode(gdi_name) {
                    if aw == w && ah == h {
                        return Ok((aw, ah, ahz));
                    }
                }
                return Ok((w, h, hz));
            }
        }
        anyhow::bail!("虚拟屏暂不支持 {w}x{h}");
    }

    // Physical display: enumerate OS-supported modes and pick matching resolution cleanly.
    let dev_w: Vec<u16> = format!("{gdi_name}\0").encode_utf16().collect();
    let mut supported_rates: Vec<u32> = Vec::new();
    unsafe {
        let mut mode_idx = 0u32;
        loop {
            let mut dm = DEVMODEW {
                dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                ..Default::default()
            };
            if !EnumDisplaySettingsW(
                PCWSTR(dev_w.as_ptr()),
                windows::Win32::Graphics::Gdi::ENUM_DISPLAY_SETTINGS_MODE(mode_idx),
                &mut dm,
            )
            .as_bool()
            {
                break;
            }
            if dm.dmPelsWidth == w && dm.dmPelsHeight == h && dm.dmDisplayFrequency > 0 {
                if !supported_rates.contains(&dm.dmDisplayFrequency) {
                    supported_rates.push(dm.dmDisplayFrequency);
                }
            }
            mode_idx += 1;
            if mode_idx > 2048 {
                break;
            }
        }
    }
    if supported_rates.is_empty() {
        anyhow::bail!("物理显示器 {gdi_name} 未提供 {w}x{h} 原生显示模式");
    }

    // 优先选 >= req_fps 且最贴近目标刷新率（req_fps）的原生模式；绝不在存在高刷模式时降频到 < req_fps。
    // 若最佳刷新率与当前模式完全一致，则直接返回，避免无意义闪屏。
    supported_rates.sort_by_key(|&hz| {
        let below_penalty = if hz < req_fps { 1u8 } else { 0u8 };
        (below_penalty, hz.abs_diff(req_fps), std::cmp::Reverse(hz))
    });
    if let Some((cw, ch, cur_hz)) = current {
        if cw == w && ch == h && supported_rates.first().copied() == Some(cur_hz) {
            return Ok((cw, ch, cur_hz));
        }
    }
    for hz in supported_rates {
        if set_gdi_display_mode(gdi_name, w, h, hz).is_ok() {
            thread::sleep(Duration::from_millis(150));
            return Ok(query_current_gdi_mode(gdi_name).unwrap_or((w, h, hz)));
        }
    }
    anyhow::bail!("切换物理屏分辨率 {w}x{h} 失败")
}

fn query_current_gdi_mode(gdi_name: &str) -> Option<(u32, u32, u32)> {
    let dev_w: Vec<u16> = format!("{gdi_name}\0").encode_utf16().collect();
    unsafe {
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        if EnumDisplaySettingsW(PCWSTR(dev_w.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
            Some((dm.dmPelsWidth, dm.dmPelsHeight, dm.dmDisplayFrequency))
        } else {
            None
        }
    }
}

fn query_all_display_paths(
) -> anyhow::Result<(Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>)> {
    unsafe {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        let rc = GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut path_count, &mut mode_count);
        if rc != ERROR_SUCCESS {
            anyhow::bail!("GetDisplayConfigBufferSizes={rc:?}");
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        let rc2 = QueryDisplayConfig(
            QDC_ALL_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        );
        if rc2 != ERROR_SUCCESS {
            anyhow::bail!("QueryDisplayConfig={rc2:?}");
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        Ok((paths, modes))
    }
}

fn query_target_device_path(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    tgt.header.adapterId = path.targetInfo.adapterId;
    tgt.header.id = path.targetInfo.id;
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut tgt.header) };
    if rc != ERROR_SUCCESS.0 as i32 {
        return None;
    }
    Some(utf16_slice_to_string(&tgt.monitorDevicePath))
}

fn is_parsec_vdd_path(path: &DISPLAYCONFIG_PATH_INFO) -> bool {
    let Some(dev_path) = query_target_device_path(path) else {
        return false;
    };
    let lower = dev_path.to_ascii_lowercase();
    lower.contains("psccdd")
        || lower.contains("parsec\\vda")
        || lower.contains("parsecvda")
        || lower.contains("agt1010")
        || lower.contains("p2premotevdd")
}

fn parse_uid_driver_index(dev_path: &str) -> Option<u16> {
    let lower = dev_path.to_ascii_lowercase();
    let pos = lower.rfind("uid")?;
    let rest = &lower[pos + 3..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let uid: u32 = digits.parse().ok()?;
    uid.checked_sub(0x100).and_then(|v| u16::try_from(v).ok())
}

fn query_source_gdi_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
    src.header.adapterId = path.sourceInfo.adapterId;
    src.header.id = path.sourceInfo.id;
    let rc = unsafe { DisplayConfigGetDeviceInfo(&mut src.header) };
    if rc != ERROR_SUCCESS.0 as i32 {
        return None;
    }
    let s = utf16_slice_to_string(&src.viewGdiDeviceName);
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn query_hardware_state(hardware_id_lower: &str) -> VddDriverState {
    unsafe {
        let Ok(dev_info) =
            SetupDiGetClassDevsW(Some(&GUID_DEVCLASS_DISPLAY), None, None, DIGCF_PRESENT)
        else {
            return VddDriverState::NotInstalled;
        };
        if dev_info.is_invalid() {
            return VddDriverState::NotInstalled;
        }

        let mut dev_data = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ..Default::default()
        };
        let mut idx = 0u32;
        let mut found_state = VddDriverState::NotInstalled;

        while SetupDiEnumDeviceInfo(dev_info, idx, &mut dev_data).is_ok() {
            idx += 1;
            let mut req_bytes = 0u32;
            let _ = SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                &dev_data,
                SPDRP_HARDWAREID,
                None,
                None,
                Some(&mut req_bytes),
            );
            if req_bytes == 0 {
                continue;
            }
            let mut buf = vec![0u8; req_bytes as usize];
            if SetupDiGetDeviceRegistryPropertyW(
                dev_info,
                &dev_data,
                SPDRP_HARDWAREID,
                None,
                Some(&mut buf),
                Some(&mut req_bytes),
            )
            .is_err()
            {
                continue;
            }

            let u16s: Vec<u16> = buf
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let matches_hwid = u16s
                .split(|&c| c == 0)
                .filter(|s| !s.is_empty())
                .any(|s| {
                    OsString::from_wide(s)
                        .to_string_lossy()
                        .to_ascii_lowercase()
                        == hardware_id_lower
                });
            if !matches_hwid {
                continue;
            }

            let mut status_flags = CM_DEVNODE_STATUS_FLAGS(0);
            let mut prob = CM_PROB(0);
            if CM_Get_DevNode_Status(&mut status_flags, &mut prob, dev_data.DevInst, 0) != CR_SUCCESS
            {
                found_state = VddDriverState::Disabled;
                break;
            }

            if (status_flags.0 & DN_HAS_PROBLEM.0) != 0 {
                found_state = match prob {
                    CM_PROB_DISABLED | CM_PROB_HARDWARE_DISABLED => VddDriverState::Disabled,
                    CM_PROB_NEED_RESTART => VddDriverState::RestartRequired,
                    other => VddDriverState::Problem(other.0),
                };
            } else if (status_flags.0 & (DN_STARTED.0 | DN_DRIVER_LOADED.0)) != 0 {
                found_state = VddDriverState::Active;
            } else {
                found_state = VddDriverState::Disabled;
            }
            break;
        }

        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        found_state
    }
}

fn utf16_slice_to_string(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..len])
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsec_remove_index_uses_big_endian_u16() {
        assert_eq!(encode_remove_index_be(0), [0x00, 0x00]);
        assert_eq!(encode_remove_index_be(1), [0x00, 0x01]);
        assert_eq!(encode_remove_index_be(0x0102), [0x01, 0x02]);
    }

    #[test]
    fn parsec_builtin_and_uid_parser_work() {
        assert!(is_builtin_parsec_mode(2560, 1600, 60));
        assert!(is_builtin_parsec_mode(3840, 2160, 144));
        assert!(!is_builtin_parsec_mode(2160, 972, 60));
        assert_eq!(
            parse_uid_driver_index(r"\\?\DISPLAY#PSCCDD0#1&2a3b&0&UID256#{e6f07b5f}"),
            Some(0)
        );
        assert_eq!(
            parse_uid_driver_index(r"\\?\DISPLAY#PSCCDD1#1&2a3b&0&UID258#{e6f07b5f}"),
            Some(2)
        );
    }

    #[test]
    fn query_vdd_status_does_not_panic_on_host() {
        let snap = query_vdd_status();
        assert!(!snap.summary_text().is_empty());
        assert_eq!(snap.virtual_display_count, snap.virtual_display_names.len());
    }

    /// Hardware test: switches the virtual monitor to 4K120.
    /// `cargo test -p pc-capture -- --ignored native_vdd_4k120`
    #[test]
    #[ignore]
    fn native_vdd_4k120() {
        if !crate::vdd_native::is_available() {
            eprintln!("native driver not installed; skipping");
            return;
        }
        let (snap, name) =
            create_virtual_display(3840, 2160, 120).expect("create 4K120 virtual display");
        assert!(snap.virtual_monitor_attached, "path was not activated");
        thread::sleep(Duration::from_millis(800));
        let stats = crate::vdd_native::stats(0).expect("stats");
        assert_eq!(stats.active, 1);
        assert_eq!(stats.width, 3840);
        assert_eq!(stats.refresh, 120);
        assert_eq!(stats.committed_width, 3840, "committed width");
        assert_eq!(stats.committed_refresh, 120, "committed refresh");
        remove_virtual_display(name.as_deref()).expect("remove native virtual display");
    }

    /// Hardware test: requires the native driver to be installed and running.
    /// `cargo test -p pc-capture -- --ignored native_vdd_roundtrip`
    #[test]
    #[ignore]
    fn native_vdd_roundtrip() {
        if !crate::vdd_native::is_available() {
            eprintln!("native driver not installed; skipping");
            return;
        }
        let base = query_vdd_status().virtual_display_count;
        let (snap, name) =
            create_virtual_display(1920, 1080, 240).expect("create native virtual display");
        assert!(snap.virtual_monitor_attached, "path was not activated");
        thread::sleep(Duration::from_millis(500));

        let stats_before = crate::vdd_native::stats(0).expect("stats");
        assert_eq!(stats_before.active, 1);
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
            for i in 0..400 {
                let _ = SetCursorPos(2100 + (i % 800), 200 + (i % 600));
                thread::sleep(Duration::from_millis(3));
            }
        }
        let stats_after = crate::vdd_native::stats(0).expect("stats");
        eprintln!(
            "[vdd] frames {} -> {} (pending {})",
            stats_before.frames_total, stats_after.frames_total, stats_after.frames_pending
        );
        assert!(
            stats_after.frames_total > stats_before.frames_total,
            "no frames were produced while the virtual desktop was updating"
        );

        let after = remove_virtual_display(name.as_deref()).expect("remove native virtual display");
        assert_eq!(after.virtual_display_count, base);
    }
}
