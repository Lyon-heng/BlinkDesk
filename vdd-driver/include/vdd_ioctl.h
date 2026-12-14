/*
 * P2P Remote Virtual Display - shared user/kernel IOCTL protocol.
 *
 * Keep this file in sync with pc-host/crates/pc-capture/src/vdd_native.rs.
 */
#pragma once

#ifdef _KERNEL_MODE
#include <ntddk.h>
#else
#include <windows.h>
#include <winioctl.h>
#endif

#define P2P_VDD_MAX_MONITORS        3
#define P2P_VDD_PROTOCOL_VERSION    1
#define P2P_VDD_INVALID_INDEX       0xFFFF

/* {7b9e3c41-2f4a-4e6b-9c18-5d2a8e7f0b31} */
static const GUID GUID_DEVINTERFACE_P2P_VDD =
    { 0x7b9e3c41, 0x2f4a, 0x4e6b, { 0x9c, 0x18, 0x5d, 0x2a, 0x8e, 0x7f, 0x0b, 0x31 } };

#define P2P_VDD_HARDWARE_ID         L"Root\\P2PRemoteVdd"
#define P2P_VDD_HARDWARE_ID_A       "Root\\P2PRemoteVdd"
#define P2P_VDD_PNP_ID              "AGT"
#define P2P_VDD_EDID_SIZE           128

/*
 * IOCTL codes. FILE_DEVICE_UNKNOWN = 0x22, METHOD_BUFFERED, FILE_ANY_ACCESS.
 */
#define P2P_VDD_IOCTL_CREATE_MONITOR \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x801, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define P2P_VDD_IOCTL_DESTROY_MONITOR \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x802, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define P2P_VDD_IOCTL_UPDATE_MODES \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x803, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define P2P_VDD_IOCTL_GET_STATS \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x804, METHOD_BUFFERED, FILE_ANY_ACCESS)
#define P2P_VDD_IOCTL_GET_CAPS \
    CTL_CODE(FILE_DEVICE_UNKNOWN, 0x805, METHOD_BUFFERED, FILE_ANY_ACCESS)

#define P2P_VDD_CREATE_FLAG_NOT_PRIMARY     0x00000001
#define P2P_VDD_CREATE_FLAG_KEEP_ON_DISCONNECT 0x00000002

typedef struct P2P_VDD_CREATE_IN
{
    UINT32 Width;
    UINT32 Height;
    UINT32 Refresh;
    UINT32 Profile;          /* 0 = competitive, 1 = balanced, 2 = quality */
    INT32  PositionX;
    INT32  PositionY;
    UINT32 Flags;
    UINT32 EdidSize;         /* 0 => driver builds the EDID from Profile */
    UINT8  Edid[P2P_VDD_EDID_SIZE];
} P2P_VDD_CREATE_IN;

typedef struct P2P_VDD_CREATE_OUT
{
    UINT16 Index;
    UINT16 Reserved;
    UINT32 OsTargetId;
    INT32  AdapterLuidLow;
    INT32  AdapterLuidHigh;
    UINT64 MonitorId;
} P2P_VDD_CREATE_OUT;

typedef struct P2P_VDD_DESTROY_IN
{
    UINT16 Index;
    UINT16 Reserved;
} P2P_VDD_DESTROY_IN;

typedef struct P2P_VDD_UPDATE_MODES_IN
{
    UINT16 Index;
    UINT16 Reserved;
    UINT32 Width;
    UINT32 Height;
    UINT32 Refresh;
} P2P_VDD_UPDATE_MODES_IN;

typedef struct P2P_VDD_STATS_OUT
{
    UINT32 Size;
    UINT16 Index;
    UINT16 Active;
    UINT32 Width;
    UINT32 Height;
    UINT32 Refresh;
    UINT32 CommittedWidth;
    UINT32 CommittedHeight;
    UINT32 CommittedRefresh;
    UINT32 Flags;
    UINT64 FramesTotal;
    UINT64 FramesPending;
    UINT64 LastFrameQpc;
} P2P_VDD_STATS_OUT;

typedef struct P2P_VDD_CAPS_OUT
{
    UINT32 ProtocolVersion;
    UINT32 MaxMonitors;
    UINT32 ActiveMonitors;
    UINT32 DriverReady;
    UINT32 AdapterLuidLow;
    UINT32 AdapterLuidHigh;
    UINT32 Reserved[6];
} P2P_VDD_CAPS_OUT;
