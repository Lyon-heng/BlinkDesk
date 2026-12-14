/*
 * vddctl - tiny user-mode client for the P2P Remote Virtual Display driver.
 * Used by the AC self-test scripts and as a protocol reference.
 */
#include <windows.h>
#include <setupapi.h>
#include <devguid.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>

#include "vdd_ioctl.h"

#pragma comment(lib, "setupapi.lib")

namespace
{
    HANDLE OpenDevice()
    {
        HDEVINFO info = SetupDiGetClassDevsW(
            &GUID_DEVINTERFACE_P2P_VDD, nullptr, nullptr,
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if (info == INVALID_HANDLE_VALUE)
        {
            return INVALID_HANDLE_VALUE;
        }

        SP_DEVICE_INTERFACE_DATA interfaceData = {};
        interfaceData.cbSize = sizeof(interfaceData);

        HANDLE handle = INVALID_HANDLE_VALUE;
        for (DWORD index = 0;
             SetupDiEnumDeviceInterfaces(info, nullptr, &GUID_DEVINTERFACE_P2P_VDD, index, &interfaceData);
             ++index)
        {
            DWORD required = 0;
            SetupDiGetDeviceInterfaceDetailW(info, &interfaceData, nullptr, 0, &required, nullptr);
            if (required == 0)
            {
                continue;
            }

            auto* detail = (SP_DEVICE_INTERFACE_DETAIL_DATA_W*)malloc(required);
            if (detail == nullptr)
            {
                break;
            }
            detail->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W);

            if (SetupDiGetDeviceInterfaceDetailW(info, &interfaceData, detail, required, &required, nullptr))
            {
                handle = CreateFileW(
                    detail->DevicePath,
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    nullptr,
                    OPEN_EXISTING,
                    0,
                    nullptr);
            }
            free(detail);
            if (handle != INVALID_HANDLE_VALUE)
            {
                break;
            }
        }

        SetupDiDestroyDeviceInfoList(info);
        return handle;
    }

    template <typename TIn, typename TOut>
    bool Ioctl(HANDLE device, DWORD code, const TIn& input, TOut& output, DWORD* error = nullptr)
    {
        DWORD returned = 0;
        const BOOL ok = DeviceIoControl(
            device, code,
            (LPVOID)&input, sizeof(input),
            &output, sizeof(output),
            &returned, nullptr);
        if (!ok && error != nullptr)
        {
            *error = GetLastError();
        }
        return ok != FALSE;
    }

    void PrintError(const char* what)
    {
        printf("ERROR %s code=%lu\n", what, GetLastError());
    }
}

int wmain(int argc, wchar_t** argv)
{
    if (argc < 2)
    {
        printf("usage: vddctl caps|create <w> <h> <hz> [profile]|destroy <index>|stats <index>|stress <count>\n");
        return 1;
    }

    HANDLE device = OpenDevice();
    if (device == INVALID_HANDLE_VALUE)
    {
        printf("ERROR device_not_found\n");
        return 3;
    }

    const wchar_t* command = argv[1];
    int exitCode = 0;

    if (wcscmp(command, L"caps") == 0)
    {
        P2P_VDD_CAPS_OUT caps = {};
        if (Ioctl(device, P2P_VDD_IOCTL_GET_CAPS, caps, caps))
        {
            printf("CAPS protocol=%lu max=%lu active=%lu ready=%lu luid=%08lx%08lx\n",
                caps.ProtocolVersion, caps.MaxMonitors, caps.ActiveMonitors,
                caps.DriverReady, caps.AdapterLuidHigh, caps.AdapterLuidLow);
        }
        else
        {
            PrintError("caps");
            exitCode = 4;
        }
    }
    else if (wcscmp(command, L"create") == 0 && argc >= 5)
    {
        P2P_VDD_CREATE_IN input = {};
        input.Width = (UINT32)_wtoi(argv[2]);
        input.Height = (UINT32)_wtoi(argv[3]);
        input.Refresh = (UINT32)_wtoi(argv[4]);
        input.Profile = (argc >= 6) ? (UINT32)_wtoi(argv[5]) : 0;
        input.Flags = P2P_VDD_CREATE_FLAG_NOT_PRIMARY;

        P2P_VDD_CREATE_OUT output = {};
        if (Ioctl(device, P2P_VDD_IOCTL_CREATE_MONITOR, input, output))
        {
            printf("CREATE ok index=%u monitor_id=%llu target=%lu luid=%08lx%08lx\n",
                output.Index, (unsigned long long)output.MonitorId, output.OsTargetId,
                output.AdapterLuidHigh, output.AdapterLuidLow);
        }
        else
        {
            PrintError("create");
            exitCode = 5;
        }
    }
    else if (wcscmp(command, L"destroy") == 0 && argc >= 3)
    {
        P2P_VDD_DESTROY_IN input = {};
        input.Index = (UINT16)_wtoi(argv[2]);
        P2P_VDD_STATS_OUT dummy = {};
        /* destroy has no output buffer; use a zero-sized output via direct call */
        DWORD returned = 0;
        if (DeviceIoControl(device, P2P_VDD_IOCTL_DESTROY_MONITOR,
                &input, sizeof(input), nullptr, 0, &returned, nullptr))
        {
            printf("DESTROY ok index=%u\n", input.Index);
        }
        else
        {
            PrintError("destroy");
            exitCode = 6;
        }
        (void)dummy;
    }
    else if (wcscmp(command, L"stats") == 0 && argc >= 3)
    {
        P2P_VDD_DESTROY_IN input = {};
        input.Index = (UINT16)_wtoi(argv[2]);
        P2P_VDD_STATS_OUT stats = {};
        if (Ioctl(device, P2P_VDD_IOCTL_GET_STATS, input, stats))
        {
            printf("STATS index=%u active=%u frames=%llu pending=%llu mode=%ux%u@%u committed=%ux%u@%u\n",
                stats.Index, stats.Active,
                (unsigned long long)stats.FramesTotal,
                (unsigned long long)stats.FramesPending,
                stats.Width, stats.Height, stats.Refresh,
                stats.CommittedWidth, stats.CommittedHeight, stats.CommittedRefresh);
        }
        else
        {
            PrintError("stats");
            exitCode = 7;
        }
    }
    else if (wcscmp(command, L"displays") == 0)
    {
        UINT32 pathCount = 0;
        UINT32 modeCount = 0;
        if (GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &pathCount, &modeCount) != ERROR_SUCCESS)
        {
            PrintError("GetDisplayConfigBufferSizes");
            exitCode = 9;
        }
        else
        {
            std::vector<DISPLAYCONFIG_PATH_INFO> paths(pathCount);
            std::vector<DISPLAYCONFIG_MODE_INFO> modes(modeCount);
            if (QueryDisplayConfig(QDC_ALL_PATHS, &pathCount, paths.data(),
                    &modeCount, modes.data(), nullptr) != ERROR_SUCCESS)
            {
                PrintError("QueryDisplayConfig");
                exitCode = 9;
            }
            else
            {
                for (UINT32 i = 0; i < pathCount; ++i)
                {
                    DISPLAYCONFIG_TARGET_DEVICE_NAME target = {};
                    target.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                    target.header.size = sizeof(target);
                    target.header.adapterId = paths[i].targetInfo.adapterId;
                    target.header.id = paths[i].targetInfo.id;
                    DisplayConfigGetDeviceInfo(&target.header);

                    DISPLAYCONFIG_SOURCE_DEVICE_NAME source = {};
                    source.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
                    source.header.size = sizeof(source);
                    source.header.adapterId = paths[i].sourceInfo.adapterId;
                    source.header.id = paths[i].sourceInfo.id;
                    DisplayConfigGetDeviceInfo(&source.header);

                    printf("PATH[%u] active=%d source=%ls target=%ls\n",
                        i,
                        (paths[i].flags & DISPLAYCONFIG_PATH_ACTIVE) ? 1 : 0,
                        source.viewGdiDeviceName,
                        target.monitorDevicePath);
                }
            }
        }
    }
    else if (wcscmp(command, L"extend") == 0)
    {
        UINT32 pathCount = 0;
        UINT32 modeCount = 0;
        if (GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &pathCount, &modeCount) != ERROR_SUCCESS)
        {
            PrintError("GetDisplayConfigBufferSizes");
            exitCode = 9;
        }
        else
        {
            std::vector<DISPLAYCONFIG_PATH_INFO> paths(pathCount);
            std::vector<DISPLAYCONFIG_MODE_INFO> modes(modeCount);
            if (QueryDisplayConfig(QDC_ALL_PATHS, &pathCount, paths.data(),
                    &modeCount, modes.data(), nullptr) != ERROR_SUCCESS)
            {
                PrintError("QueryDisplayConfig");
                exitCode = 9;
            }
            else
            {
                std::vector<DISPLAYCONFIG_PATH_INFO> submitted;
                for (UINT32 i = 0; i < pathCount; ++i)
                {
                    if (paths[i].flags & DISPLAYCONFIG_PATH_ACTIVE)
                    {
                        submitted.push_back(paths[i]);
                    }
                }

                bool found = false;
                for (UINT32 i = 0; i < pathCount; ++i)
                {
                    if (paths[i].flags & DISPLAYCONFIG_PATH_ACTIVE)
                    {
                        continue;
                    }
                    DISPLAYCONFIG_TARGET_DEVICE_NAME target = {};
                    target.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
                    target.header.size = sizeof(target);
                    target.header.adapterId = paths[i].targetInfo.adapterId;
                    target.header.id = paths[i].targetInfo.id;
                    if (DisplayConfigGetDeviceInfo(&target.header) != ERROR_SUCCESS)
                    {
                        continue;
                    }
                    if (wcsstr(target.monitorDevicePath, L"AGT1010") == nullptr &&
                        wcsstr(target.monitorDevicePath, L"P2PRemoteVdd") == nullptr)
                    {
                        continue;
                    }
                    DISPLAYCONFIG_PATH_INFO path = paths[i];
                    path.flags |= DISPLAYCONFIG_PATH_ACTIVE;
                    path.sourceInfo.modeInfoIdx = 0xFFFFFFFFu;
                    path.targetInfo.modeInfoIdx = 0xFFFFFFFFu;
                    submitted.push_back(path);
                    found = true;
                    break;
                }

                if (!found)
                {
                    printf("EXTEND no-inactive-virtual-path\n");
                    exitCode = 12;
                }
                else
                {
                    const LONG rc = SetDisplayConfig(
                        (UINT32)submitted.size(), submitted.data(),
                        modeCount, modes.data(),
                        SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES);
                    printf("EXTEND rc=%ld\n", rc);
                    if (rc != ERROR_SUCCESS) exitCode = 12;
                }
            }
        }
    }
    else if (wcscmp(command, L"listdisplays") == 0)
    {
        for (DWORD i = 0;; ++i)
        {
            DISPLAY_DEVICEW adapter = {};
            adapter.cb = sizeof(adapter);
            if (!EnumDisplayDevicesW(nullptr, i, &adapter, 0)) break;
            printf("ADAPTER[%lu] name=%ls string=%ls flags=0x%lx id=%ls\n",
                i, adapter.DeviceName, adapter.DeviceString, adapter.StateFlags, adapter.DeviceID);
            for (DWORD j = 0;; ++j)
            {
                DISPLAY_DEVICEW monitor = {};
                monitor.cb = sizeof(monitor);
                if (!EnumDisplayDevicesW(adapter.DeviceName, j, &monitor, 0)) break;
                printf("  MONITOR[%lu] string=%ls flags=0x%lx id=%ls\n",
                    j, monitor.DeviceString, monitor.StateFlags, monitor.DeviceID);
            }
        }
    }
    else if (wcscmp(command, L"setmode") == 0 && argc >= 6)
    {
        DEVMODEW mode = {};
        mode.dmSize = sizeof(mode);
        const wchar_t* name = argv[2];
        const DWORD width = (DWORD)_wtoi(argv[3]);
        const DWORD height = (DWORD)_wtoi(argv[4]);
        const DWORD refresh = (DWORD)_wtoi(argv[5]);
        if (!EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mode))
        {
            mode.dmSize = sizeof(mode);
        }
        mode.dmPelsWidth = width;
        mode.dmPelsHeight = height;
        mode.dmDisplayFrequency = refresh;
        mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_DISPLAYFREQUENCY;
        const DWORD flagSets[] = { 0, CDS_UPDATEREGISTRY, CDS_UPDATEREGISTRY | CDS_RESET };
        LONG rc = DISP_CHANGE_FAILED;
        for (DWORD flags : flagSets)
        {
            rc = ChangeDisplaySettingsExW(name, &mode, nullptr, flags, nullptr);
            printf("SETMODE %ls %lux%lu@%lu flags=0x%lx rc=%ld\n",
                name, width, height, refresh, flags, rc);
            if (rc == DISP_CHANGE_SUCCESSFUL)
            {
                break;
            }
        }
        if (rc != DISP_CHANGE_SUCCESSFUL) exitCode = 10;
    }
    else if (wcscmp(command, L"modes") == 0 && argc >= 3)
    {
        const wchar_t* name = argv[2];
        DWORD count = 0;
        for (DWORD i = 0;; ++i)
        {
            DEVMODEW mode = {};
            mode.dmSize = sizeof(mode);
            if (!EnumDisplaySettingsW(name, i, &mode)) break;
            ++count;
            printf("MODE %lux%lu@%lu\n", mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency);
        }
        printf("MODECOUNT %lu\n", count);
        if (count == 0) exitCode = 11;
    }
    else if (wcscmp(command, L"current") == 0 && argc >= 3)
    {
        DEVMODEW mode = {};
        mode.dmSize = sizeof(mode);
        if (EnumDisplaySettingsW(argv[2], ENUM_CURRENT_SETTINGS, &mode))
        {
            printf("CURRENT %lux%lu@%lu\n", mode.dmPelsWidth, mode.dmPelsHeight, mode.dmDisplayFrequency);
        }
        else
        {
            printf("CURRENT unknown\n");
            exitCode = 11;
        }
    }
    else if (wcscmp(command, L"stress") == 0 && argc >= 3)
    {
        const int count = _wtoi(argv[2]);
        int failures = 0;
        for (int i = 0; i < count; ++i)
        {
            P2P_VDD_CREATE_IN input = {};
            input.Width = 1920;
            input.Height = 1080;
            input.Refresh = 240;
            input.Profile = 0;
            P2P_VDD_CREATE_OUT output = {};
            if (!Ioctl(device, P2P_VDD_IOCTL_CREATE_MONITOR, input, output))
            {
                ++failures;
                continue;
            }
            Sleep(120);
            P2P_VDD_DESTROY_IN destroy = {};
            destroy.Index = output.Index;
            DWORD returned = 0;
            if (!DeviceIoControl(device, P2P_VDD_IOCTL_DESTROY_MONITOR,
                    &destroy, sizeof(destroy), nullptr, 0, &returned, nullptr))
            {
                ++failures;
            }
            Sleep(120);
        }
        printf("STRESS total=%d failures=%d\n", count, failures);
        exitCode = failures == 0 ? 0 : 8;
    }
    else
    {
        printf("ERROR bad_command\n");
        exitCode = 2;
    }

    CloseHandle(device);
    return exitCode;
}
