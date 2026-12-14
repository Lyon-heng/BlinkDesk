#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <wudfwdm.h>
#include <wdf.h>
#include <iddcx.h>

#include <memory>
#include <mutex>

#include "Edid.h"
#include "Monitor.h"
#include "vdd_ioctl.h"

namespace p2p
{
    class DeviceContext
    {
    public:
        explicit DeviceContext(WDFDEVICE device);
        ~DeviceContext();

        void InitAdapter();
        void OnAdapterInitFinished(NTSTATUS status);

        NTSTATUS CreateMonitor(const P2P_VDD_CREATE_IN& in, P2P_VDD_CREATE_OUT& out);
        NTSTATUS DestroyMonitor(UINT16 index);
        NTSTATUS GetStats(UINT16 index, P2P_VDD_STATS_OUT& out) const;
        NTSTATUS GetCaps(P2P_VDD_CAPS_OUT& out) const;
        NTSTATUS UpdateModes(UINT16 index);
        void OnCommitModes(const IDARG_IN_COMMITMODES* args);

        UINT32 ActiveMonitorCount() const;

    private:
        struct Slot
        {
            IDDCX_MONITOR Monitor;
            MonitorContext* Context;
            std::shared_ptr<MonitorStats> Stats;
            UINT64 Id;
            UINT32 Width;
            UINT32 Height;
            UINT32 Refresh;
            bool Used;
            bool Reserved;
        };

        Slot* FindSlotById(MonitorContext* context);

        WDFDEVICE m_Device;
        IDDCX_ADAPTER m_Adapter;
        bool m_Ready;
        LUID m_AdapterLuid;
        UINT64 m_NextId;
        /*
         * Serializes create/destroy against each other only.  Never taken by
         * IddCx callbacks, which take m_Lock -- avoiding lock inversion while
         * the OS commits a new topology during monitor departure.
         */
        std::mutex m_OpLock;
        mutable std::mutex m_Lock;
        Slot m_Slots[P2P_VDD_MAX_MONITORS];
    };
}
