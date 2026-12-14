use pc_core::protocol::GamepadFrame;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc as std_mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use tracing::{info, warn};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_IO_PENDING, GENERIC_READ, GENERIC_WRITE, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForSingleObject, INFINITE};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

/// {96E42B22-F5E9-42F8-B043-ED0F932F014F}
const GUID_DEVINTERFACE_BUSENUM_VIGEM: GUID =
    GUID::from_u128(0x96e42b22_f5e9_42f8_b043_ed0f932f014f);

const VIGEM_COMMON_VERSION: u32 = 0x0001;
const FILE_DEVICE_BUS_EXTENDER: u32 = 0x0000_002A;
const METHOD_BUFFERED: u32 = 0;
const FILE_READ_DATA: u32 = 1;
const FILE_WRITE_DATA: u32 = 2;
const IOCTL_VIGEM_BASE: u32 = 0x801;

const fn ctl_code(device_type: u32, function: u32, method: u32, access: u32) -> u32 {
    (device_type << 16) | (access << 14) | (function << 2) | method
}

const fn busenum_w_ioctl(function: u32) -> u32 {
    ctl_code(FILE_DEVICE_BUS_EXTENDER, function, METHOD_BUFFERED, FILE_WRITE_DATA)
}

const fn busenum_rw_ioctl(function: u32) -> u32 {
    ctl_code(
        FILE_DEVICE_BUS_EXTENDER,
        function,
        METHOD_BUFFERED,
        FILE_READ_DATA | FILE_WRITE_DATA,
    )
}

const IOCTL_VIGEM_PLUGIN_TARGET: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE);
const IOCTL_VIGEM_UNPLUG_TARGET: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x001);
const IOCTL_VIGEM_CHECK_VERSION: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x002);
const IOCTL_VIGEM_WAIT_DEVICE_READY: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x003);
const IOCTL_XUSB_REQUEST_NOTIFICATION: u32 = busenum_rw_ioctl(IOCTL_VIGEM_BASE + 0x200);
const IOCTL_XUSB_SUBMIT_REPORT: u32 = busenum_w_ioctl(IOCTL_VIGEM_BASE + 0x201);

const VIGEM_TARGET_XBOX360_WIRED: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemCheckVersion {
    size: u32,
    version: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemPluginTarget {
    size: u32,
    serial_no: u32,
    target_type: u32,
    vendor_id: u16,
    product_id: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemUnplugTarget {
    size: u32,
    serial_no: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VigemWaitDeviceReady {
    size: u32,
    serial_no: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XusbReport {
    w_buttons: u16,
    b_left_trigger: u8,
    b_right_trigger: u8,
    s_thumb_lx: i16,
    s_thumb_ly: i16,
    s_thumb_rx: i16,
    s_thumb_ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XusbSubmitReport {
    size: u32,
    serial_no: u32,
    report: XusbReport,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct XusbRequestNotification {
    size: u32,
    serial_no: u32,
    large_motor: u8,
    small_motor: u8,
    led_number: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GamepadRumbleEvent {
    pub controller_index: u8,
    pub large_motor: u8,
    pub small_motor: u8,
}

#[derive(Debug, Clone)]
pub struct VigemAvailability {
    pub available: bool,
    pub backend: String,
    pub message: String,
}

/// Pure-Win32 ViGEmBus client emulating an Xbox 360 wired controller with force-feedback rumble support.
pub struct VigemXboxController {
    bus_handle: usize,
    serial_no: u32,
    stop: Arc<AtomicBool>,
    rumble_thread: Option<JoinHandle<()>>,
}

impl VigemXboxController {
    pub fn connect_and_plugin(
        rumble_tx: std_mpsc::Sender<GamepadRumbleEvent>,
    ) -> Result<Self, String> {
        let device_path = find_vigem_device_path()?;
        let wide: Vec<u16> = device_path.encode_utf16().chain(std::iter::once(0)).collect();
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                None,
            )
            .map_err(|e| format!("打开 ViGEmBus 设备失败: {e}"))?
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return Err("ViGEmBus 句柄无效".to_string());
        }
        let raw_handle = handle.0 as usize;

        let check = VigemCheckVersion {
            size: size_of::<VigemCheckVersion>() as u32,
            version: VIGEM_COMMON_VERSION,
        };
        if let Err(e) = ioctl_overlapped_write(handle, IOCTL_VIGEM_CHECK_VERSION, &check) {
            unsafe { let _ = CloseHandle(handle); }
            return Err(format!("ViGEmBus 版本校验失败: {e}"));
        }

        let serial_no = 1u32;
        let plugin = VigemPluginTarget {
            size: size_of::<VigemPluginTarget>() as u32,
            serial_no,
            target_type: VIGEM_TARGET_XBOX360_WIRED,
            vendor_id: 0,
            product_id: 0,
        };
        if let Err(e) = ioctl_overlapped_write(handle, IOCTL_VIGEM_PLUGIN_TARGET, &plugin) {
            unsafe { let _ = CloseHandle(handle); }
            return Err(format!("接入虚拟 Xbox 360 手柄失败: {e}"));
        }

        let wait_ready = VigemWaitDeviceReady {
            size: size_of::<VigemWaitDeviceReady>() as u32,
            serial_no,
        };
        let _ = ioctl_overlapped_write(handle, IOCTL_VIGEM_WAIT_DEVICE_READY, &wait_ready);

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let rumble_thread = std::thread::Builder::new()
            .name("vigem-rumble".to_string())
            .spawn(move || {
                rumble_notification_loop(raw_handle, serial_no, stop_bg, rumble_tx);
            })
            .ok();

        info!(serial_no, "ViGEmBus Xbox 360 virtual controller plugged in");
        Ok(Self {
            bus_handle: raw_handle,
            serial_no,
            stop,
            rumble_thread,
        })
    }

    pub fn submit_frame(&self, frame: &GamepadFrame) -> Result<(), String> {
        let submit = XusbSubmitReport {
            size: size_of::<XusbSubmitReport>() as u32,
            serial_no: self.serial_no,
            report: XusbReport {
                w_buttons: frame.buttons,
                b_left_trigger: frame.left_trigger,
                b_right_trigger: frame.right_trigger,
                s_thumb_lx: frame.thumb_lx,
                s_thumb_ly: frame.thumb_ly,
                s_thumb_rx: frame.thumb_rx,
                s_thumb_ry: frame.thumb_ry,
            },
        };
        let handle = HANDLE(self.bus_handle as *mut c_void);
        ioctl_overlapped_write(handle, IOCTL_XUSB_SUBMIT_REPORT, &submit)
    }
}

impl Drop for VigemXboxController {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let handle = HANDLE(self.bus_handle as *mut c_void);
        unsafe {
            let _ = CancelIoEx(handle, None);
        }
        let unplug = VigemUnplugTarget {
            size: size_of::<VigemUnplugTarget>() as u32,
            serial_no: self.serial_no,
        };
        let _ = ioctl_overlapped_write(handle, IOCTL_VIGEM_UNPLUG_TARGET, &unplug);
        if let Some(jh) = self.rumble_thread.take() {
            let _ = jh.join();
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        info!(serial_no = self.serial_no, "ViGEmBus Xbox 360 virtual controller unplugged");
    }
}

pub fn probe_vigem_availability() -> VigemAvailability {
    match find_vigem_device_path() {
        Ok(_) => VigemAvailability {
            available: true,
            backend: "ViGEmBus".to_string(),
            message: "已就绪：ViGEmBus 虚拟 Xbox 360 手柄驱动可用".to_string(),
        },
        Err(reason) => VigemAvailability {
            available: false,
            backend: "Unavailable".to_string(),
            message: format!("未检测到 ViGEmBus 驱动（安装 Nefarius ViGEmBus 后即可启用手柄支持）: {reason}"),
        },
    }
}

fn find_vigem_device_path() -> Result<String, String> {
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            Some(&GUID_DEVINTERFACE_BUSENUM_VIGEM),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
        .map_err(|e| format!("SetupDiGetClassDevsW failed: {e}"))?;

        let mut iface_data: SP_DEVICE_INTERFACE_DATA = zeroed();
        iface_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;

        if SetupDiEnumDeviceInterfaces(
            dev_info,
            None,
            &GUID_DEVINTERFACE_BUSENUM_VIGEM,
            0,
            &mut iface_data,
        )
        .is_err()
        {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            return Err("ViGEmBus 设备接口不存在".to_string());
        }

        let mut required_size: u32 = 0;
        let _ = SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface_data,
            None,
            0,
            Some(&mut required_size),
            None,
        );
        if required_size == 0 {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            return Err("无法获取 ViGEmBus 设备路径大小".to_string());
        }

        let mut buf = vec![0u8; required_size as usize];
        let detail_ptr = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
        (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;

        if let Err(e) = SetupDiGetDeviceInterfaceDetailW(
            dev_info,
            &iface_data,
            Some(detail_ptr),
            required_size,
            None,
            None,
        ) {
            let _ = SetupDiDestroyDeviceInfoList(dev_info);
            return Err(format!("SetupDiGetDeviceInterfaceDetailW failed: {e}"));
        }

        let path_start = (&(*detail_ptr).DevicePath) as *const u16;
        let max_chars = (required_size as usize)
            .saturating_sub(std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath))
            / 2;
        let slice = std::slice::from_raw_parts(path_start, max_chars);
        let nul_pos = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        let path = String::from_utf16_lossy(&slice[..nul_pos]);
        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        if path.is_empty() {
            Err("ViGEmBus 设备路径为空".to_string())
        } else {
            Ok(path)
        }
    }
}

fn ioctl_overlapped_write<T: Copy>(handle: HANDLE, code: u32, payload: &T) -> Result<(), String> {
    unsafe {
        let evt = CreateEventW(None, true, false, None)
            .map_err(|e| format!("CreateEventW failed: {e}"))?;
        let mut ov: OVERLAPPED = zeroed();
        ov.hEvent = evt;
        let mut bytes_returned: u32 = 0;
        let res = DeviceIoControl(
            handle,
            code,
            Some(payload as *const T as *const c_void),
            size_of::<T>() as u32,
            None,
            0,
            Some(&mut bytes_returned),
            Some(&mut ov),
        );
        if res.is_err() {
            let err = GetLastError();
            if err != ERROR_IO_PENDING {
                let _ = CloseHandle(evt);
                return Err(format!("DeviceIoControl 0x{code:08x} failed: {err:?}"));
            }
            let wait = WaitForSingleObject(evt, 3000);
            if wait != WAIT_OBJECT_0 {
                let _ = CancelIoEx(handle, Some(&ov));
                let _ = CloseHandle(evt);
                return Err(format!("DeviceIoControl 0x{code:08x} timed out"));
            }
            if let Err(e) = GetOverlappedResult(handle, &ov, &mut bytes_returned, false) {
                let _ = CloseHandle(evt);
                return Err(format!("GetOverlappedResult 0x{code:08x} failed: {e}"));
            }
        }
        let _ = CloseHandle(evt);
        Ok(())
    }
}

fn rumble_notification_loop(
    raw_handle: usize,
    serial_no: u32,
    stop: Arc<AtomicBool>,
    rumble_tx: std_mpsc::Sender<GamepadRumbleEvent>,
) {
    let handle = HANDLE(raw_handle as *mut c_void);
    let evt = match unsafe { CreateEventW(None, true, false, None) } {
        Ok(e) => e,
        Err(e) => {
            warn!("Failed to create ViGEm rumble event: {e}");
            return;
        }
    };

    let mut last_large = 0u8;
    let mut last_small = 0u8;

    while !stop.load(Ordering::Relaxed) {
        unsafe {
            let _ = SetEvent(HANDLE(null_mut())); // no-op to keep compiler calm if unused
            let mut ov: OVERLAPPED = zeroed();
            ov.hEvent = evt;
            let mut req = XusbRequestNotification {
                size: size_of::<XusbRequestNotification>() as u32,
                serial_no,
                large_motor: 0,
                small_motor: 0,
                led_number: 0,
            };
            let mut returned: u32 = 0;
            let res = DeviceIoControl(
                handle,
                IOCTL_XUSB_REQUEST_NOTIFICATION,
                Some(&req as *const XusbRequestNotification as *const c_void),
                size_of::<XusbRequestNotification>() as u32,
                Some(&mut req as *mut XusbRequestNotification as *mut c_void),
                size_of::<XusbRequestNotification>() as u32,
                Some(&mut returned),
                Some(&mut ov),
            );

            let ok = if res.is_ok() {
                true
            } else if GetLastError() == ERROR_IO_PENDING {
                if WaitForSingleObject(evt, INFINITE) == WAIT_OBJECT_0 {
                    GetOverlappedResult(handle, &ov, &mut returned, false).is_ok()
                } else {
                    false
                }
            } else {
                false
            };

            if !ok || stop.load(Ordering::Relaxed) {
                break;
            }
            if req.large_motor != last_large || req.small_motor != last_small {
                last_large = req.large_motor;
                last_small = req.small_motor;
                if rumble_tx
                    .send(GamepadRumbleEvent {
                        controller_index: 0,
                        large_motor: req.large_motor,
                        small_motor: req.small_motor,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }
    }

    unsafe {
        let _ = CloseHandle(evt);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vigem_structs_and_ioctls_match_kernel_driver_abi() {
        assert_eq!(size_of::<VigemCheckVersion>(), 8);
        assert_eq!(size_of::<VigemPluginTarget>(), 16);
        assert_eq!(size_of::<VigemUnplugTarget>(), 8);
        assert_eq!(size_of::<VigemWaitDeviceReady>(), 8);
        assert_eq!(size_of::<XusbReport>(), 12);
        assert_eq!(size_of::<XusbSubmitReport>(), 20);
        assert_eq!(size_of::<XusbRequestNotification>(), 12);
        assert_eq!(IOCTL_VIGEM_PLUGIN_TARGET, 0x002A_A004);
        assert_eq!(IOCTL_VIGEM_UNPLUG_TARGET, 0x002A_A008);
        assert_eq!(IOCTL_VIGEM_CHECK_VERSION, 0x002A_A00C);
        assert_eq!(IOCTL_VIGEM_WAIT_DEVICE_READY, 0x002A_A010);
        assert_eq!(IOCTL_XUSB_REQUEST_NOTIFICATION, 0x002A_E804);
        assert_eq!(IOCTL_XUSB_SUBMIT_REPORT, 0x002A_A808);
    }
}
