//! Native P2P Remote Virtual Display driver client.
//!
//! Mirrors `vdd-driver/include/vdd_ioctl.h`. Every operation opens the device
//! interface for the duration of the IOCTL; create/destroy are rare enough
//! that this is cheaper than keeping a handle alive.

use windows::core::{GUID, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;

pub const MAX_MONITORS: usize = 3;
pub const HARDWARE_ID: &str = "Root\\P2PRemoteVdd";
pub const PNP_ID_PREFIX: &str = "AGT1010";

// {7b9e3c41-2f4a-4e6b-9c18-5d2a8e7f0b31}
const DEVICE_INTERFACE_GUID: GUID = GUID::from_u128(0x7b9e3c41_2f4a_4e6b_9c18_5d2a8e7f0b31);

const IOCTL_CREATE_MONITOR: u32 = 0x0022_2004;
const IOCTL_DESTROY_MONITOR: u32 = 0x0022_2008;
const IOCTL_UPDATE_MODES: u32 = 0x0022_200c;
const IOCTL_GET_STATS: u32 = 0x0022_2010;
const IOCTL_GET_CAPS: u32 = 0x0022_2014;

const GENERIC_READ_WRITE: u32 = 0xC000_0000;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CreateIn {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
    pub profile: u32,
    pub position_x: i32,
    pub position_y: i32,
    pub flags: u32,
    pub edid_size: u32,
    pub edid: [u8; 128],
}

impl Default for CreateIn {
    fn default() -> Self {
        Self {
            width: 0,
            height: 0,
            refresh: 0,
            profile: 0,
            position_x: 0,
            position_y: 0,
            flags: 0,
            edid_size: 0,
            edid: [0; 128],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CreateOut {
    pub index: u16,
    pub reserved: u16,
    pub os_target_id: u32,
    pub adapter_luid_low: i32,
    pub adapter_luid_high: i32,
    pub monitor_id: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IndexIn {
    pub index: u16,
    pub reserved: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StatsOut {
    pub size: u32,
    pub index: u16,
    pub active: u16,
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
    pub committed_width: u32,
    pub committed_height: u32,
    pub committed_refresh: u32,
    pub flags: u32,
    pub frames_total: u64,
    pub frames_pending: u64,
    pub last_frame_qpc: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CapsOut {
    pub protocol_version: u32,
    pub max_monitors: u32,
    pub active_monitors: u32,
    pub driver_ready: u32,
    pub adapter_luid_low: u32,
    pub adapter_luid_high: u32,
    pub reserved: [u32; 6],
}

fn open_device() -> anyhow::Result<HANDLE> {
    unsafe {
        let dev_info = SetupDiGetClassDevsW(
            Some(&DEVICE_INTERFACE_GUID),
            None,
            None,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )?;
        if dev_info.is_invalid() {
            anyhow::bail!("no P2P VDD device interface");
        }

        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };

        let mut handle = INVALID_HANDLE_VALUE;
        let mut index = 0u32;
        while SetupDiEnumDeviceInterfaces(dev_info, None, &DEVICE_INTERFACE_GUID, index, &mut iface)
            .is_ok()
        {
            index += 1;
            let mut required = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                None,
                0,
                Some(&mut required),
                None,
            );
            if (required as usize) < std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() {
                continue;
            }

            let mut buffer = vec![0u8; required as usize];
            let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                dev_info,
                &iface,
                Some(detail),
                required,
                Some(&mut required),
                None,
            )
            .is_ok()
            {
                let path = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                if let Ok(opened) = CreateFileW(
                    PCWSTR(path),
                    GENERIC_READ_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                ) {
                    if opened != INVALID_HANDLE_VALUE && !opened.is_invalid() {
                        handle = opened;
                        break;
                    }
                }
            }
        }

        let _ = SetupDiDestroyDeviceInfoList(dev_info);
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            anyhow::bail!("failed to open P2P VDD device");
        }
        Ok(handle)
    }
}

fn ioctl<TIn, TOut>(code: u32, input: &TIn) -> anyhow::Result<TOut>
where
    TIn: Copy,
    TOut: Default,
{
    let handle = open_device()?;
    let mut output = TOut::default();
    let mut returned = 0u32;
    let result = unsafe {
        DeviceIoControl(
            handle,
            code,
            Some(input as *const TIn as *const _),
            std::mem::size_of::<TIn>() as u32,
            Some(&mut output as *mut TOut as *mut _),
            std::mem::size_of::<TOut>() as u32,
            Some(&mut returned),
            None,
        )
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    result?;
    Ok(output)
}

pub fn caps() -> anyhow::Result<CapsOut> {
    let input = IndexIn::default();
    ioctl(IOCTL_GET_CAPS, &input)
}

pub fn is_available() -> bool {
    match caps() {
        Ok(c) => c.driver_ready != 0 && c.protocol_version == 1,
        Err(_) => false,
    }
}

pub fn create(width: u32, height: u32, refresh: u32, profile: u32) -> anyhow::Result<CreateOut> {
    let mut input = CreateIn {
        width,
        height,
        refresh,
        profile,
        flags: 1, // never make the virtual monitor primary
        ..Default::default()
    };
    input.edid_size = 0;
    let out: CreateOut = ioctl(IOCTL_CREATE_MONITOR, &input)?;
    if out.index as usize >= MAX_MONITORS {
        anyhow::bail!("driver returned invalid monitor index {}", out.index);
    }
    Ok(out)
}

pub fn destroy(index: u16) -> anyhow::Result<()> {
    let input = IndexIn { index, reserved: 0 };
    let _: StatsOut = ioctl(IOCTL_DESTROY_MONITOR, &input)?;
    Ok(())
}

pub fn stats(index: u16) -> anyhow::Result<StatsOut> {
    let input = IndexIn { index, reserved: 0 };
    ioctl(IOCTL_GET_STATS, &input)
}

pub fn update_modes(index: u16, width: u32, height: u32, refresh: u32) -> anyhow::Result<()> {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct UpdateIn {
        index: u16,
        reserved: u16,
        width: u32,
        height: u32,
        refresh: u32,
    }
    let input = UpdateIn {
        index,
        reserved: 0,
        width,
        height,
        refresh,
    };
    let _: StatsOut = ioctl(IOCTL_UPDATE_MODES, &input)?;
    Ok(())
}

/// True when the given target device path belongs to this driver's monitor.
pub fn is_native_target_path(device_path: &str) -> bool {
    let lower = device_path.to_ascii_lowercase();
    lower.contains("agt1010") || lower.contains("p2premotevdd")
}
