#include "Monitor.h"

#include <cstdio>

using namespace Microsoft::WRL;

namespace p2p
{
    Direct3DDevice::Direct3DDevice(LUID adapterLuid)
        : m_AdapterLuid(adapterLuid)
    {
    }

    HRESULT Direct3DDevice::Init()
    {
        HRESULT hr = CreateDXGIFactory2(0, IID_PPV_ARGS(&DxgiFactory));
        if (FAILED(hr))
        {
            return hr;
        }

        hr = DxgiFactory->EnumAdapterByLuid(m_AdapterLuid, IID_PPV_ARGS(&Adapter));
        if (FAILED(hr))
        {
            return hr;
        }

        hr = D3D11CreateDevice(
            Adapter.Get(),
            D3D_DRIVER_TYPE_UNKNOWN,
            nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            nullptr,
            0,
            D3D11_SDK_VERSION,
            &Device,
            nullptr,
            &DeviceContext);
        return hr;
    }

    SwapChainProcessor::SwapChainProcessor(
        IDDCX_SWAPCHAIN swapChain,
        std::shared_ptr<Direct3DDevice> device,
        HANDLE newFrameEvent,
        std::shared_ptr<MonitorStats> stats)
        : m_SwapChain(swapChain)
        , m_Device(std::move(device))
        , m_AvailableBufferEvent(newFrameEvent)
        , m_TerminateEvent(nullptr)
        , m_Thread(nullptr)
        , m_Stats(std::move(stats))
    {
        m_TerminateEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (m_TerminateEvent != nullptr)
        {
            m_Thread = CreateThread(nullptr, 0, RunThread, this, 0, nullptr);
        }
    }

    SwapChainProcessor::~SwapChainProcessor()
    {
        if (m_TerminateEvent != nullptr)
        {
            SetEvent(m_TerminateEvent);
        }

        if (m_Thread != nullptr)
        {
            /*
             * The loop waits at most 16 ms per iteration, so this should never
             * take long.  It is intentionally INFINITE: deleting the object
             * while the thread still uses m_SwapChain would be a use-after-free.
             */
            WaitForSingleObject(m_Thread, INFINITE);
            CloseHandle(m_Thread);
            m_Thread = nullptr;
        }

        if (m_TerminateEvent != nullptr)
        {
            CloseHandle(m_TerminateEvent);
            m_TerminateEvent = nullptr;
        }
    }

    DWORD CALLBACK SwapChainProcessor::RunThread(LPVOID argument)
    {
        reinterpret_cast<SwapChainProcessor*>(argument)->Run();
        return 0;
    }

    void SwapChainProcessor::Run()
    {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);

        DWORD avTask = 0;
        HANDLE avTaskHandle = AvSetMmThreadCharacteristicsW(L"Distribution", &avTask);

        RunCore();

        /* Deleting the swap-chain asks the OS to provide a new one if needed. */
        if (m_SwapChain != nullptr)
        {
            WdfObjectDelete((WDFOBJECT)m_SwapChain);
            m_SwapChain = nullptr;
        }

        if (avTaskHandle != nullptr)
        {
            AvRevertMmThreadCharacteristics(avTaskHandle);
        }
    }

    void SwapChainProcessor::RunCore()
    {
        if (m_Device == nullptr || m_Device->Device == nullptr)
        {
            return;
        }

        ComPtr<IDXGIDevice> dxgiDevice;
        HRESULT hr = m_Device->Device.As(&dxgiDevice);
        if (FAILED(hr))
        {
            return;
        }

        IDARG_IN_SWAPCHAINSETDEVICE setDevice = {};
        setDevice.pDevice = dxgiDevice.Get();
        hr = IddCxSwapChainSetDevice(m_SwapChain, &setDevice);
        if (FAILED(hr))
        {
            return;
        }

        LARGE_INTEGER freq = {};
        QueryPerformanceFrequency(&freq);

        for (;;)
        {
            ComPtr<IDXGIResource> acquiredBuffer;

            IDARG_OUT_RELEASEANDACQUIREBUFFER buffer = {};
            hr = IddCxSwapChainReleaseAndAcquireBuffer(m_SwapChain, &buffer);

            if (hr == E_PENDING)
            {
                if (m_Stats != nullptr)
                {
                    m_Stats->FramesPending.fetch_add(1, std::memory_order_relaxed);
                }

                HANDLE waitHandles[] = { m_AvailableBufferEvent, m_TerminateEvent };
                const DWORD waitResult = WaitForMultipleObjects(
                    ARRAYSIZE(waitHandles), waitHandles, FALSE, 2);

                if (waitResult == WAIT_OBJECT_0 || waitResult == WAIT_TIMEOUT)
                {
                    continue;
                }
                break; /* terminate or failure */
            }
            else if (SUCCEEDED(hr))
            {
                if (buffer.MetaData.pSurface != nullptr)
                {
                    acquiredBuffer.Attach(buffer.MetaData.pSurface);
                }

                /*
                 * M1/M2: frames are counted and released immediately.  The
                 * actual capture is done by pc-capture's DXGI duplication on
                 * the virtual output, not inside this driver.
                 */
                acquiredBuffer.Reset();

                if (m_Stats != nullptr)
                {
                    LARGE_INTEGER now = {};
                    QueryPerformanceCounter(&now);
                    m_Stats->LastFrameQpc.store(
                        (UINT64)((now.QuadPart * 10000000LL) / (freq.QuadPart ? freq.QuadPart : 1)),
                        std::memory_order_relaxed);
                    m_Stats->FramesTotal.fetch_add(1, std::memory_order_relaxed);
                }

                hr = IddCxSwapChainFinishedProcessingFrame(m_SwapChain);
                if (FAILED(hr))
                {
                    break;
                }
            }
            else
            {
                /* Swap-chain abandoned: let the OS create a fresh one. */
                break;
            }
        }
    }

    MonitorContext::MonitorContext(IDDCX_MONITOR monitor, std::shared_ptr<MonitorStats> stats)
        : m_Monitor(monitor)
        , m_Stats(std::move(stats))
    {
    }

    MonitorContext::~MonitorContext()
    {
        m_Processor.reset();
    }

    void MonitorContext::AssignSwapChain(
        IDDCX_SWAPCHAIN swapChain,
        LUID renderAdapter,
        HANDLE newFrameEvent)
    {
        m_Processor.reset();

        auto device = std::make_shared<Direct3DDevice>(renderAdapter);
        if (FAILED(device->Init()))
        {
            /* Let the OS know to generate a new swap-chain and try again. */
            WdfObjectDelete((WDFOBJECT)swapChain);
            return;
        }

        m_Processor = std::make_unique<SwapChainProcessor>(
            swapChain, device, newFrameEvent, m_Stats);
    }

    void MonitorContext::UnassignSwapChain()
    {
        m_Processor.reset();
    }
}
