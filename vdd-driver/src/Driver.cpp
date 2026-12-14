#include "Driver.h"

#include <cstdio>
#include <new>

/* M1 bring-up diagnostics; set to 1 when a step-by-step trace is needed. */
#ifndef P2P_VDD_DEBUG_LOG
#define P2P_VDD_DEBUG_LOG 0
#endif

static void P2PLog(const char* tag, NTSTATUS status)
{
    if (P2P_VDD_DEBUG_LOG == 0)
    {
        return;
    }
    char buffer[192] = {};
    const int length = sprintf_s(
        buffer, sizeof(buffer), "[%lu] %s status=0x%08lX",
        GetTickCount(), tag, (unsigned long)status);
    if (length > 0)
    {
        HKEY key = nullptr;
        if (RegCreateKeyExW(
                HKEY_LOCAL_MACHINE, L"SOFTWARE\\P2PVdd", 0, nullptr, 0,
                KEY_WRITE, nullptr, &key, nullptr) == ERROR_SUCCESS)
        {
            RegSetValueExA(
                key, "LastStep", 0, REG_SZ,
                (const BYTE*)buffer, (DWORD)strlen(buffer) + 1);
            RegCloseKey(key);
        }
    }

    HANDLE file = CreateFileW(
        L"C:\\Windows\\Temp\\P2PVdd.log",
        FILE_APPEND_DATA,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        nullptr,
        OPEN_ALWAYS,
        FILE_ATTRIBUTE_NORMAL,
        nullptr);
    if (file == INVALID_HANDLE_VALUE)
    {
        return;
    }
    if (length > 0)
    {
        DWORD written = 0;
        WriteFile(file, buffer, (DWORD)length, &written, nullptr);
        WriteFile(file, "\r\n", 2, &written, nullptr);
    }
    CloseHandle(file);
}

using namespace Microsoft::WRL;

/*
 * WDF object contexts.
 *   DeviceContextWrapper owns the DeviceContext (lifetime tied to the WDF device).
 *   AdapterRefWrapper is a non-owning back-pointer used by adapter callbacks.
 *   MonitorContextWrapper owns one MonitorContext per monitor object.
 */
struct DeviceContextWrapper
{
    p2p::DeviceContext* pContext;

    void Cleanup()
    {
        delete pContext;
        pContext = nullptr;
    }
};

WDF_DECLARE_CONTEXT_TYPE(DeviceContextWrapper);

struct AdapterRefWrapper
{
    p2p::DeviceContext* pContext;
};

WDF_DECLARE_CONTEXT_TYPE(AdapterRefWrapper);

struct MonitorContextWrapper
{
    p2p::MonitorContext* pContext;

    void Cleanup()
    {
        delete pContext;
        pContext = nullptr;
    }
};

WDF_DECLARE_CONTEXT_TYPE(MonitorContextWrapper);

namespace
{
    /* Stable per-connector container IDs: re-creating a monitor reuses the same ID. */
    const GUID kContainerIds[P2P_VDD_MAX_MONITORS] =
    {
        { 0x2f5b7c10, 0x9a41, 0x4c3e, { 0x8b, 0x21, 0x6d, 0x0f, 0x44, 0xa9, 0x10, 0x01 } },
        { 0x2f5b7c10, 0x9a41, 0x4c3e, { 0x8b, 0x21, 0x6d, 0x0f, 0x44, 0xa9, 0x10, 0x02 } },
        { 0x2f5b7c10, 0x9a41, 0x4c3e, { 0x8b, 0x21, 0x6d, 0x0f, 0x44, 0xa9, 0x10, 0x03 } },
    };

    void FillSignalInfo(
        DISPLAYCONFIG_VIDEO_SIGNAL_INFO& mode,
        DWORD width,
        DWORD height,
        DWORD refresh,
        bool monitorMode)
    {
        mode.totalSize.cx = mode.activeSize.cx = width;
        mode.totalSize.cy = mode.activeSize.cy = height;
        mode.AdditionalSignalInfo.vSyncFreqDivider = monitorMode ? 0 : 1;
        mode.AdditionalSignalInfo.videoStandard = 255;
        mode.vSyncFreq.Numerator = refresh;
        mode.vSyncFreq.Denominator = 1;
        mode.hSyncFreq.Numerator = refresh * height;
        mode.hSyncFreq.Denominator = 1;
        mode.scanLineOrdering = DISPLAYCONFIG_SCANLINE_ORDERING_PROGRESSIVE;
        mode.pixelRate = (UINT64)refresh * (UINT64)width * (UINT64)height;
    }

    IDDCX_MONITOR_MODE CreateMonitorMode(const p2p::ModeDef& def)
    {
        IDDCX_MONITOR_MODE mode = {};
        mode.Size = sizeof(mode);
        mode.Origin = IDDCX_MONITOR_MODE_ORIGIN_MONITORDESCRIPTOR;
        FillSignalInfo(mode.MonitorVideoSignalInfo, def.Width, def.Height, def.Refresh, true);
        return mode;
    }

    IDDCX_TARGET_MODE CreateTargetMode(const p2p::ModeDef& def)
    {
        IDDCX_TARGET_MODE mode = {};
        mode.Size = sizeof(mode);
        FillSignalInfo(
            mode.TargetVideoSignalInfo.targetVideoSignalInfo,
            def.Width, def.Height, def.Refresh, false);
        mode.RequiredBandwidth = (UINT64)def.Width * def.Height * def.Refresh;
        return mode;
    }
}

namespace p2p
{
    DeviceContext::DeviceContext(WDFDEVICE device)
        : m_Device(device)
        , m_Adapter(nullptr)
        , m_Ready(false)
        , m_AdapterLuid{}
        , m_NextId(1)
    {
        for (UINT32 i = 0; i < P2P_VDD_MAX_MONITORS; ++i)
        {
            m_Slots[i].Monitor = nullptr;
            m_Slots[i].Context = nullptr;
            m_Slots[i].Id = 0;
            m_Slots[i].Width = 0;
            m_Slots[i].Height = 0;
            m_Slots[i].Refresh = 0;
            m_Slots[i].Used = false;
            m_Slots[i].Reserved = false;
        }
    }

    DeviceContext::~DeviceContext()
    {
    }

    void DeviceContext::InitAdapter()
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        if (m_Adapter != nullptr)
        {
            return;
        }

        IDDCX_ADAPTER_CAPS caps = {};
        caps.Size = sizeof(caps);
        caps.MaxMonitorsSupported = P2P_VDD_MAX_MONITORS;
        /* 0 lets the OS reject every target mode; advertise unlimited pipes. */
        caps.MaxDisplayPipelineRate = 0xFFFFFFFFFFFFFFFFull;
        caps.EndPointDiagnostics.Size = sizeof(caps.EndPointDiagnostics);
        caps.EndPointDiagnostics.GammaSupport = IDDCX_FEATURE_IMPLEMENTATION_NONE;
        caps.EndPointDiagnostics.TransmissionType = IDDCX_TRANSMISSION_TYPE_WIRED_OTHER;
        caps.EndPointDiagnostics.pEndPointFriendlyName = L"P2P Remote Virtual Display";
        caps.EndPointDiagnostics.pEndPointManufacturerName = L"P2P Remote";
        caps.EndPointDiagnostics.pEndPointModelName = L"P2P VDD";

        static IDDCX_ENDPOINT_VERSION version = {};
        version.Size = sizeof(version);
        version.MajorVer = 1;
        caps.EndPointDiagnostics.pFirmwareVersion = &version;
        caps.EndPointDiagnostics.pHardwareVersion = &version;

        WDF_OBJECT_ATTRIBUTES attr;
        WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attr, AdapterRefWrapper);

        IDARG_IN_ADAPTER_INIT init = {};
        init.WdfDevice = m_Device;
        init.pCaps = &caps;
        init.ObjectAttributes = &attr;

        IDARG_OUT_ADAPTER_INIT out = {};
        const NTSTATUS status = IddCxAdapterInitAsync(&init, &out);
        P2PLog("IddCxAdapterInitAsync", status);
        if (NT_SUCCESS(status))
        {
            m_Adapter = out.AdapterObject;
            auto* wrapper = WdfObjectGet_AdapterRefWrapper(out.AdapterObject);
            wrapper->pContext = this;
        }
    }

    void DeviceContext::OnAdapterInitFinished(NTSTATUS status)
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        m_Ready = NT_SUCCESS(status) && (m_Adapter != nullptr);
        /*
         * Intentionally do NOT create any monitor here.  AC-01 requires zero
         * virtual monitors after boot; monitors only exist after an explicit
         * P2P_VDD_IOCTL_CREATE_MONITOR request.
         */
    }

    UINT32 DeviceContext::ActiveMonitorCount() const
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        UINT32 count = 0;
        for (UINT32 i = 0; i < P2P_VDD_MAX_MONITORS; ++i)
        {
            if (m_Slots[i].Used)
            {
                ++count;
            }
        }
        return count;
    }

    NTSTATUS DeviceContext::CreateMonitor(const P2P_VDD_CREATE_IN& in, P2P_VDD_CREATE_OUT& out)
    {
        std::lock_guard<std::mutex> opGuard(m_OpLock);

        UINT32 slotIndex = P2P_VDD_MAX_MONITORS;
        {
            std::lock_guard<std::mutex> guard(m_Lock);
            if (!m_Ready || m_Adapter == nullptr)
            {
                return STATUS_DEVICE_NOT_READY;
            }
            for (UINT32 i = 0; i < P2P_VDD_MAX_MONITORS; ++i)
            {
                if (!m_Slots[i].Used && !m_Slots[i].Reserved)
                {
                    slotIndex = i;
                    m_Slots[i].Reserved = true;
                    break;
                }
            }
        }
        if (slotIndex == P2P_VDD_MAX_MONITORS)
        {
            return STATUS_INSUFFICIENT_RESOURCES;
        }

        const auto releaseReservation = [this, slotIndex]()
        {
            std::lock_guard<std::mutex> guard(m_Lock);
            m_Slots[slotIndex].Reserved = false;
        };

        /*
         * A departed IDDCX_MONITOR cannot be re-arrived and cannot be deleted
         * while the adapter is live (both terminate the UMDF host), so every
         * plug creates a fresh monitor object.  The object is parented to the
         * adapter and reclaimed on driver unload.
         */

        BYTE edid[128];
        if (in.EdidSize == 128 && IsOurEdid(in.Edid, in.EdidSize))
        {
            memcpy(edid, in.Edid, 128);
        }
        else
        {
            BuildEdid(in.Profile, edid);
        }

        auto stats = std::make_shared<MonitorStats>();

        WDF_OBJECT_ATTRIBUTES attr;
        WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attr, MonitorContextWrapper);
        attr.EvtCleanupCallback = [](WDFOBJECT object)
        {
            auto* wrapper = WdfObjectGet_MonitorContextWrapper(object);
            if (wrapper != nullptr)
            {
                wrapper->Cleanup();
            }
        };

        IDDCX_MONITOR_INFO info = {};
        info.Size = sizeof(info);
        info.MonitorType = DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI;
        info.ConnectorIndex = slotIndex;
        info.MonitorDescription.Size = sizeof(info.MonitorDescription);
        info.MonitorDescription.Type = IDDCX_MONITOR_DESCRIPTION_TYPE_EDID;
        info.MonitorDescription.DataSize = 128;
        info.MonitorDescription.pData = edid;
        info.MonitorContainerId = kContainerIds[slotIndex];

        IDARG_IN_MONITORCREATE create = {};
        create.ObjectAttributes = &attr;
        create.pMonitorInfo = &info;

        IDARG_OUT_MONITORCREATE createOut = {};
        NTSTATUS status = IddCxMonitorCreate(m_Adapter, &create, &createOut);
        if (!NT_SUCCESS(status))
        {
            releaseReservation();
            return status;
        }

        auto* wrapper = WdfObjectGet_MonitorContextWrapper(createOut.MonitorObject);
        wrapper->pContext = new (std::nothrow) MonitorContext(createOut.MonitorObject, stats);
        if (wrapper->pContext == nullptr)
        {
            WdfObjectDelete((WDFOBJECT)createOut.MonitorObject);
            releaseReservation();
            return STATUS_INSUFFICIENT_RESOURCES;
        }

        IDARG_OUT_MONITORARRIVAL arrival = {};
        status = IddCxMonitorArrival(createOut.MonitorObject, &arrival);
        if (!NT_SUCCESS(status))
        {
            /* Explicit rollback: never leave a half-created monitor behind. */
            WdfObjectDelete((WDFOBJECT)createOut.MonitorObject);
            releaseReservation();
            return status;
        }

        {
            std::lock_guard<std::mutex> guard(m_Lock);
            Slot& slot = m_Slots[slotIndex];
            slot.Monitor = createOut.MonitorObject;
            slot.Context = wrapper->pContext;
            slot.Stats = stats;
            slot.Id = m_NextId++;
            slot.Width = in.Width;
            slot.Height = in.Height;
            slot.Refresh = in.Refresh;
            slot.Used = true;
            slot.Reserved = false;
            m_AdapterLuid = arrival.OsAdapterLuid;

            out.Index = (UINT16)slotIndex;
            out.Reserved = 0;
            out.OsTargetId = arrival.OsTargetId;
            out.AdapterLuidLow = arrival.OsAdapterLuid.LowPart;
            out.AdapterLuidHigh = arrival.OsAdapterLuid.HighPart;
            out.MonitorId = slot.Id;
        }
        return STATUS_SUCCESS;
    }

    NTSTATUS DeviceContext::DestroyMonitor(UINT16 index)
    {
        /*
         * m_OpLock serializes create/destroy but is never taken by IddCx
         * callbacks.  m_Lock only guards the slot table and is released before
         * any IddCx call, so EvtAdapterCommitModes cannot deadlock us during
         * monitor departure.
         */
        std::lock_guard<std::mutex> opGuard(m_OpLock);

        IDDCX_MONITOR monitor = nullptr;
        MonitorContext* context = nullptr;
        {
            std::lock_guard<std::mutex> guard(m_Lock);
            if (index >= P2P_VDD_MAX_MONITORS ||
                !m_Slots[index].Used ||
                m_Slots[index].Reserved)
            {
                return STATUS_NOT_FOUND;
            }
            m_Slots[index].Reserved = true;
            monitor = m_Slots[index].Monitor;
            context = m_Slots[index].Context;
        }

        P2PLog("DestroyMonitor departure", STATUS_SUCCESS);
        const NTSTATUS status = IddCxMonitorDeparture(monitor);
        P2PLog("IddCxMonitorDeparture", status);
        if (!NT_SUCCESS(status))
        {
            std::lock_guard<std::mutex> guard(m_Lock);
            m_Slots[index].Reserved = false;
            return status;
        }

        if (context != nullptr)
        {
            P2PLog("Destroy stop processor", STATUS_SUCCESS);
            context->UnassignSwapChain();
            P2PLog("Destroy processor stopped", STATUS_SUCCESS);
        }
        /*
         * Do NOT WdfObjectDelete the IDDCX_MONITOR here.  Immediately after
         * IddCxMonitorDeparture returns the OS may still be tearing down the
         * monitor's paths; deleting the object at that point terminates the
         * UMDF host.  The monitor object is parented to the adapter and is
         * reclaimed when the adapter/WDF device is destroyed.
         */
        P2PLog("Destroy monitor detached", STATUS_SUCCESS);

        {
            std::lock_guard<std::mutex> guard(m_Lock);
            Slot& slot = m_Slots[index];
            slot.Monitor = nullptr;
            slot.Context = nullptr;
            slot.Stats.reset();
            slot.Id = 0;
            slot.Width = 0;
            slot.Height = 0;
            slot.Refresh = 0;
            slot.Used = false;
            slot.Reserved = false;
        }
        return STATUS_SUCCESS;
    }

    NTSTATUS DeviceContext::GetStats(UINT16 index, P2P_VDD_STATS_OUT& out) const
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        out = {};
        out.Size = sizeof(out);
        out.Index = index;

        if (index >= P2P_VDD_MAX_MONITORS || !m_Slots[index].Used)
        {
            return STATUS_NOT_FOUND;
        }

        const Slot& slot = m_Slots[index];
        out.Active = 1;
        out.Width = slot.Width;
        out.Height = slot.Height;
        out.Refresh = slot.Refresh;
        if (slot.Stats != nullptr)
        {
            out.CommittedWidth = slot.Stats->CommittedWidth.load(std::memory_order_relaxed);
            out.CommittedHeight = slot.Stats->CommittedHeight.load(std::memory_order_relaxed);
            out.CommittedRefresh = slot.Stats->CommittedRefresh.load(std::memory_order_relaxed);
            out.FramesTotal = slot.Stats->FramesTotal.load(std::memory_order_relaxed);
            out.FramesPending = slot.Stats->FramesPending.load(std::memory_order_relaxed);
            out.LastFrameQpc = slot.Stats->LastFrameQpc.load(std::memory_order_relaxed);
        }
        return STATUS_SUCCESS;
    }

    NTSTATUS DeviceContext::GetCaps(P2P_VDD_CAPS_OUT& out) const
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        out = {};
        out.ProtocolVersion = P2P_VDD_PROTOCOL_VERSION;
        out.MaxMonitors = P2P_VDD_MAX_MONITORS;
        out.DriverReady = m_Ready ? 1u : 0u;
        out.AdapterLuidLow = (UINT32)m_AdapterLuid.LowPart;
        out.AdapterLuidHigh = (UINT32)m_AdapterLuid.HighPart;
        for (UINT32 i = 0; i < P2P_VDD_MAX_MONITORS; ++i)
        {
            if (m_Slots[i].Used)
            {
                ++out.ActiveMonitors;
            }
        }
        return STATUS_SUCCESS;
    }

    NTSTATUS DeviceContext::UpdateModes(UINT16 index)
    {
        std::lock_guard<std::mutex> guard(m_Lock);
        if (index >= P2P_VDD_MAX_MONITORS || !m_Slots[index].Used)
        {
            return STATUS_NOT_FOUND;
        }
        /*
         * Every supported mode is already in the EDID and in the target-mode
         * list, so the service switches resolution with ChangeDisplaySettingsEx
         * instead of forcing a hot-plug.  Nothing to do here for M1/M2.
         */
        return STATUS_SUCCESS;
    }

    void DeviceContext::OnCommitModes(const IDARG_IN_COMMITMODES* args)
    {
        if (args == nullptr)
        {
            return;
        }

        std::lock_guard<std::mutex> guard(m_Lock);
        for (UINT32 i = 0; i < args->PathCount; ++i)
        {
            const IDDCX_PATH& path = args->pPaths[i];
            if ((path.Flags & IDDCX_PATH_FLAGS_ACTIVE) == 0)
            {
                continue;
            }

            for (UINT32 s = 0; s < P2P_VDD_MAX_MONITORS; ++s)
            {
                if (!m_Slots[s].Used || m_Slots[s].Monitor != path.MonitorObject)
                {
                    continue;
                }
                if (m_Slots[s].Stats != nullptr)
                {
                    m_Slots[s].Stats->CommittedWidth.store(
                        (UINT32)path.TargetVideoSignalInfo.activeSize.cx);
                    m_Slots[s].Stats->CommittedHeight.store(
                        (UINT32)path.TargetVideoSignalInfo.activeSize.cy);
                    const UINT32 num = path.TargetVideoSignalInfo.vSyncFreq.Numerator;
                    const UINT32 den = path.TargetVideoSignalInfo.vSyncFreq.Denominator;
                    const UINT32 hz = (den != 0) ? (num / den) : 0;
                    m_Slots[s].Stats->CommittedRefresh.store(hz);
                }
            }
        }
    }
}

#pragma region WDF callbacks

extern "C" DRIVER_INITIALIZE DriverEntry;

EVT_WDF_DRIVER_DEVICE_ADD P2PDeviceAdd;
EVT_WDF_DEVICE_D0_ENTRY P2PDeviceD0Entry;
EVT_IDD_CX_ADAPTER_INIT_FINISHED P2PAdapterInitFinished;
EVT_IDD_CX_ADAPTER_COMMIT_MODES P2PAdapterCommitModes;
EVT_IDD_CX_PARSE_MONITOR_DESCRIPTION P2PParseMonitorDescription;
EVT_IDD_CX_MONITOR_GET_DEFAULT_DESCRIPTION_MODES P2PMonitorGetDefaultModes;
EVT_IDD_CX_MONITOR_QUERY_TARGET_MODES P2PMonitorQueryModes;
EVT_IDD_CX_MONITOR_ASSIGN_SWAPCHAIN P2PMonitorAssignSwapChain;
EVT_IDD_CX_MONITOR_UNASSIGN_SWAPCHAIN P2PMonitorUnassignSwapChain;
EVT_IDD_CX_DEVICE_IO_CONTROL P2PDeviceIoControl;

extern "C" BOOL WINAPI DllMain(
    _In_ HINSTANCE instance,
    _In_ UINT reason,
    _In_opt_ LPVOID reserved)
{
    UNREFERENCED_PARAMETER(instance);
    UNREFERENCED_PARAMETER(reason);
    UNREFERENCED_PARAMETER(reserved);
    return TRUE;
}

_Use_decl_annotations_
extern "C" NTSTATUS DriverEntry(PDRIVER_OBJECT driverObject, PUNICODE_STRING registryPath)
{
    P2PLog("DriverEntry", STATUS_SUCCESS);

    WDF_DRIVER_CONFIG config;
    WDF_DRIVER_CONFIG_INIT(&config, P2PDeviceAdd);

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT(&attributes);

    const NTSTATUS status = WdfDriverCreate(driverObject, registryPath, &attributes, &config, WDF_NO_HANDLE);
    P2PLog("WdfDriverCreate", status);
    return status;
}

_Use_decl_annotations_
NTSTATUS P2PDeviceAdd(WDFDRIVER driver, PWDFDEVICE_INIT deviceInit)
{
    UNREFERENCED_PARAMETER(driver);

    WDF_PNPPOWER_EVENT_CALLBACKS pnpPower;
    WDF_PNPPOWER_EVENT_CALLBACKS_INIT(&pnpPower);
    pnpPower.EvtDeviceD0Entry = P2PDeviceD0Entry;
    WdfDeviceInitSetPnpPowerEventCallbacks(deviceInit, &pnpPower);

    IDD_CX_CLIENT_CONFIG iddConfig;
    IDD_CX_CLIENT_CONFIG_INIT(&iddConfig);
    iddConfig.EvtIddCxDeviceIoControl = P2PDeviceIoControl;
    iddConfig.EvtIddCxAdapterInitFinished = P2PAdapterInitFinished;
    iddConfig.EvtIddCxAdapterCommitModes = P2PAdapterCommitModes;
    iddConfig.EvtIddCxParseMonitorDescription = P2PParseMonitorDescription;
    iddConfig.EvtIddCxMonitorGetDefaultDescriptionModes = P2PMonitorGetDefaultModes;
    iddConfig.EvtIddCxMonitorQueryTargetModes = P2PMonitorQueryModes;
    iddConfig.EvtIddCxMonitorAssignSwapChain = P2PMonitorAssignSwapChain;
    iddConfig.EvtIddCxMonitorUnassignSwapChain = P2PMonitorUnassignSwapChain;

    NTSTATUS status = IddCxDeviceInitConfig(deviceInit, &iddConfig);
    P2PLog("IddCxDeviceInitConfig", status);
    if (!NT_SUCCESS(status))
    {
        return status;
    }

    WDF_OBJECT_ATTRIBUTES attributes;
    WDF_OBJECT_ATTRIBUTES_INIT_CONTEXT_TYPE(&attributes, DeviceContextWrapper);
    attributes.EvtCleanupCallback = [](WDFOBJECT object)
    {
        auto* wrapper = WdfObjectGet_DeviceContextWrapper(object);
        if (wrapper != nullptr)
        {
            wrapper->Cleanup();
        }
    };

    WDFDEVICE device = nullptr;
    status = WdfDeviceCreate(&deviceInit, &attributes, &device);
    P2PLog("WdfDeviceCreate", status);
    if (!NT_SUCCESS(status))
    {
        return status;
    }

    status = IddCxDeviceInitialize(device);
    P2PLog("IddCxDeviceInitialize", status);
    if (!NT_SUCCESS(status))
    {
        return status;
    }

    status = WdfDeviceCreateDeviceInterface(device, &GUID_DEVINTERFACE_P2P_VDD, nullptr);
    P2PLog("WdfDeviceCreateDeviceInterface", status);
    if (!NT_SUCCESS(status))
    {
        return status;
    }

    auto* wrapper = WdfObjectGet_DeviceContextWrapper(device);
    wrapper->pContext = new (std::nothrow) p2p::DeviceContext(device);
    if (wrapper->pContext == nullptr)
    {
        P2PLog("DeviceContext alloc", STATUS_INSUFFICIENT_RESOURCES);
        return STATUS_INSUFFICIENT_RESOURCES;
    }
    P2PLog("DeviceAdd done", STATUS_SUCCESS);

    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PDeviceD0Entry(WDFDEVICE device, WDF_POWER_DEVICE_STATE previousState)
{
    UNREFERENCED_PARAMETER(previousState);
    auto* wrapper = WdfObjectGet_DeviceContextWrapper(device);
    if (wrapper != nullptr && wrapper->pContext != nullptr)
    {
        wrapper->pContext->InitAdapter();
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PAdapterInitFinished(
    IDDCX_ADAPTER adapter,
    const IDARG_IN_ADAPTER_INIT_FINISHED* args)
{
    auto* wrapper = WdfObjectGet_AdapterRefWrapper(adapter);
    if (wrapper != nullptr && wrapper->pContext != nullptr)
    {
        wrapper->pContext->OnAdapterInitFinished(args->AdapterInitStatus);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PAdapterCommitModes(IDDCX_ADAPTER adapter, const IDARG_IN_COMMITMODES* args)
{
    auto* wrapper = WdfObjectGet_AdapterRefWrapper(adapter);
    if (wrapper != nullptr && wrapper->pContext != nullptr)
    {
        wrapper->pContext->OnCommitModes(args);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PParseMonitorDescription(
    const IDARG_IN_PARSEMONITORDESCRIPTION* inArgs,
    IDARG_OUT_PARSEMONITORDESCRIPTION* outArgs)
{
    const auto* edid = (const BYTE*)inArgs->MonitorDescription.pData;
    const UINT32 edidSize = inArgs->MonitorDescription.DataSize;
    P2PLog("ParseMonitorDescription enter", (NTSTATUS)edidSize);
    if (!p2p::IsOurEdid(edid, edidSize))
    {
        P2PLog("ParseMonitorDescription not-our-edid", STATUS_INVALID_PARAMETER);
        return STATUS_INVALID_PARAMETER;
    }
    P2PLog("ParseMonitorDescription matched", STATUS_SUCCESS);

    outArgs->MonitorModeBufferOutputCount = p2p::kModeCount;
    outArgs->PreferredMonitorModeIdx = p2p::PreferredModeFromEdid(edid, edidSize);

    if (inArgs->MonitorModeBufferInputCount == 0)
    {
        return STATUS_SUCCESS;
    }
    if (inArgs->MonitorModeBufferInputCount < p2p::kModeCount)
    {
        return STATUS_BUFFER_TOO_SMALL;
    }

    for (UINT32 i = 0; i < p2p::kModeCount; ++i)
    {
        inArgs->pMonitorModes[i] = CreateMonitorMode(p2p::kModes[i]);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PMonitorGetDefaultModes(
    IDDCX_MONITOR monitor,
    const IDARG_IN_GETDEFAULTDESCRIPTIONMODES* inArgs,
    IDARG_OUT_GETDEFAULTDESCRIPTIONMODES* outArgs)
{
    UNREFERENCED_PARAMETER(monitor);

    outArgs->DefaultMonitorModeBufferOutputCount = p2p::kModeCount;
    outArgs->PreferredMonitorModeIdx = 0;

    if (inArgs->DefaultMonitorModeBufferInputCount == 0)
    {
        return STATUS_SUCCESS;
    }
    if (inArgs->DefaultMonitorModeBufferInputCount < p2p::kModeCount)
    {
        return STATUS_BUFFER_TOO_SMALL;
    }

    for (UINT32 i = 0; i < p2p::kModeCount; ++i)
    {
        inArgs->pDefaultMonitorModes[i] = CreateMonitorMode(p2p::kModes[i]);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PMonitorQueryModes(
    IDDCX_MONITOR monitor,
    const IDARG_IN_QUERYTARGETMODES* inArgs,
    IDARG_OUT_QUERYTARGETMODES* outArgs)
{
    UNREFERENCED_PARAMETER(monitor);

    P2PLog("MonitorQueryModes enter", STATUS_SUCCESS);
    outArgs->TargetModeBufferOutputCount = p2p::kModeCount;

    if (inArgs->TargetModeBufferInputCount == 0)
    {
        return STATUS_SUCCESS;
    }
    if (inArgs->TargetModeBufferInputCount < p2p::kModeCount)
    {
        return STATUS_BUFFER_TOO_SMALL;
    }

    for (UINT32 i = 0; i < p2p::kModeCount; ++i)
    {
        inArgs->pTargetModes[i] = CreateTargetMode(p2p::kModes[i]);
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PMonitorAssignSwapChain(IDDCX_MONITOR monitor, const IDARG_IN_SETSWAPCHAIN* inArgs)
{
    auto* wrapper = WdfObjectGet_MonitorContextWrapper(monitor);
    if (wrapper == nullptr || wrapper->pContext == nullptr)
    {
        return STATUS_INVALID_DEVICE_STATE;
    }
    P2PLog("AssignSwapChain", STATUS_SUCCESS);
    wrapper->pContext->AssignSwapChain(
        inArgs->hSwapChain, inArgs->RenderAdapterLuid, inArgs->hNextSurfaceAvailable);
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
NTSTATUS P2PMonitorUnassignSwapChain(IDDCX_MONITOR monitor)
{
    auto* wrapper = WdfObjectGet_MonitorContextWrapper(monitor);
    if (wrapper != nullptr && wrapper->pContext != nullptr)
    {
        wrapper->pContext->UnassignSwapChain();
    }
    return STATUS_SUCCESS;
}

_Use_decl_annotations_
VOID P2PDeviceIoControl(
    WDFDEVICE device,
    WDFREQUEST request,
    size_t outputBufferLength,
    size_t inputBufferLength,
    ULONG ioControlCode)
{
    UNREFERENCED_PARAMETER(outputBufferLength);
    UNREFERENCED_PARAMETER(inputBufferLength);

    auto* wrapper = WdfObjectGet_DeviceContextWrapper(device);
    if (wrapper == nullptr || wrapper->pContext == nullptr)
    {
        WdfRequestComplete(request, STATUS_INVALID_DEVICE_STATE);
        return;
    }

    p2p::DeviceContext* context = wrapper->pContext;
    NTSTATUS status = STATUS_INVALID_DEVICE_REQUEST;
    size_t information = 0;

    switch (ioControlCode)
    {
    case P2P_VDD_IOCTL_CREATE_MONITOR:
    {
        P2P_VDD_CREATE_IN* in = nullptr;
        size_t inLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, sizeof(*in), (PVOID*)&in, &inLength)))
        {
            status = STATUS_INVALID_PARAMETER;
            break;
        }

        P2P_VDD_CREATE_OUT* out = nullptr;
        size_t outLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveOutputBuffer(request, sizeof(*out), (PVOID*)&out, &outLength)))
        {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }

        status = context->CreateMonitor(*in, *out);
        if (NT_SUCCESS(status))
        {
            information = sizeof(*out);
        }
        break;
    }

    case P2P_VDD_IOCTL_DESTROY_MONITOR:
    {
        P2P_VDD_DESTROY_IN* in = nullptr;
        size_t inLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, sizeof(*in), (PVOID*)&in, &inLength)))
        {
            status = STATUS_INVALID_PARAMETER;
            break;
        }
        status = context->DestroyMonitor(in->Index);
        break;
    }

    case P2P_VDD_IOCTL_UPDATE_MODES:
    {
        P2P_VDD_UPDATE_MODES_IN* in = nullptr;
        size_t inLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, sizeof(*in), (PVOID*)&in, &inLength)))
        {
            status = STATUS_INVALID_PARAMETER;
            break;
        }
        status = context->UpdateModes(in->Index);
        break;
    }

    case P2P_VDD_IOCTL_GET_STATS:
    {
        P2P_VDD_DESTROY_IN* in = nullptr;
        size_t inLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveInputBuffer(request, sizeof(*in), (PVOID*)&in, &inLength)))
        {
            status = STATUS_INVALID_PARAMETER;
            break;
        }

        P2P_VDD_STATS_OUT* out = nullptr;
        size_t outLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveOutputBuffer(request, sizeof(*out), (PVOID*)&out, &outLength)))
        {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }

        status = context->GetStats(in->Index, *out);
        if (NT_SUCCESS(status))
        {
            information = sizeof(*out);
        }
        break;
    }

    case P2P_VDD_IOCTL_GET_CAPS:
    {
        P2P_VDD_CAPS_OUT* out = nullptr;
        size_t outLength = 0;
        if (!NT_SUCCESS(WdfRequestRetrieveOutputBuffer(request, sizeof(*out), (PVOID*)&out, &outLength)))
        {
            status = STATUS_BUFFER_TOO_SMALL;
            break;
        }

        status = context->GetCaps(*out);
        if (NT_SUCCESS(status))
        {
            information = sizeof(*out);
        }
        break;
    }

    default:
        status = STATUS_INVALID_DEVICE_REQUEST;
        break;
    }

    WdfRequestCompleteWithInformation(request, status, information);
}

#pragma endregion
