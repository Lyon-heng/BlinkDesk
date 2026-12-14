#pragma once

#ifndef NOMINMAX
#define NOMINMAX
#endif

#include <windows.h>
#include <wudfwdm.h>
#include <wdf.h>
#include <iddcx.h>

#include <d3d11_2.h>
#include <dxgi1_5.h>
#include <avrt.h>
#include <wrl.h>

#include <atomic>
#include <memory>

namespace p2p
{
    struct MonitorStats
    {
        std::atomic<UINT64> FramesTotal{ 0 };
        std::atomic<UINT64> FramesPending{ 0 };
        std::atomic<UINT64> LastFrameQpc{ 0 };
        std::atomic<UINT32> CommittedWidth{ 0 };
        std::atomic<UINT32> CommittedHeight{ 0 };
        std::atomic<UINT32> CommittedRefresh{ 0 };
    };

    class Direct3DDevice
    {
    public:
        explicit Direct3DDevice(LUID adapterLuid);
        HRESULT Init();

        Microsoft::WRL::ComPtr<IDXGIFactory5> DxgiFactory;
        Microsoft::WRL::ComPtr<IDXGIAdapter1> Adapter;
        Microsoft::WRL::ComPtr<ID3D11Device> Device;
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> DeviceContext;

    private:
        LUID m_AdapterLuid;
    };

    class SwapChainProcessor
    {
    public:
        SwapChainProcessor(
            IDDCX_SWAPCHAIN swapChain,
            std::shared_ptr<Direct3DDevice> device,
            HANDLE newFrameEvent,
            std::shared_ptr<MonitorStats> stats);
        ~SwapChainProcessor();

    private:
        static DWORD CALLBACK RunThread(LPVOID argument);
        void Run();
        void RunCore();

        IDDCX_SWAPCHAIN m_SwapChain;
        std::shared_ptr<Direct3DDevice> m_Device;
        HANDLE m_AvailableBufferEvent;
        HANDLE m_TerminateEvent;
        HANDLE m_Thread;
        std::shared_ptr<MonitorStats> m_Stats;
    };

    class MonitorContext
    {
    public:
        MonitorContext(IDDCX_MONITOR monitor, std::shared_ptr<MonitorStats> stats);
        ~MonitorContext();

        void AssignSwapChain(IDDCX_SWAPCHAIN swapChain, LUID renderAdapter, HANDLE newFrameEvent);
        void UnassignSwapChain();

        IDDCX_MONITOR Handle() const { return m_Monitor; }

    private:
        IDDCX_MONITOR m_Monitor;
        std::shared_ptr<MonitorStats> m_Stats;
        std::unique_ptr<SwapChainProcessor> m_Processor;
    };
}
