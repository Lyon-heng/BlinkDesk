/*
 * vddload - presents a full-screen animated flip-model swap chain on the
 * secondary (virtual) monitor to exercise the driver's frame path.
 *
 * usage: vddload [seconds]
 */
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <cmath>
#include <cstdio>

#pragma comment(lib, "d3d11.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "user32.lib")

namespace
{
    struct MonitorSearch
    {
        RECT Rect;
        bool Found;
    };

    BOOL CALLBACK FindSecondaryMonitor(HMONITOR monitor, HDC, LPRECT, LPARAM context)
    {
        MONITORINFO info = {};
        info.cbSize = sizeof(info);
        if (!GetMonitorInfoW(monitor, &info))
        {
            return TRUE;
        }
        if ((info.dwFlags & MONITORINFOF_PRIMARY) == 0 &&
            info.rcMonitor.right > info.rcMonitor.left)
        {
            auto* search = reinterpret_cast<MonitorSearch*>(context);
            search->Rect = info.rcMonitor;
            search->Found = true;
            return FALSE;
        }
        return TRUE;
    }

    LRESULT CALLBACK WindowProc(HWND window, UINT message, WPARAM wParam, LPARAM lParam)
    {
        if (message == WM_DESTROY)
        {
            PostQuitMessage(0);
            return 0;
        }
        return DefWindowProcW(window, message, wParam, lParam);
    }
}

int wmain(int argc, wchar_t** argv)
{
    const double durationSeconds = (argc >= 2) ? _wtof(argv[1]) : 8.0;

    MonitorSearch search = {};
    EnumDisplayMonitors(nullptr, nullptr, FindSecondaryMonitor, (LPARAM)&search);
    if (!search.Found)
    {
        printf("LOAD no-secondary-monitor\n");
        return 2;
    }

    WNDCLASSEXW windowClass = {};
    windowClass.cbSize = sizeof(windowClass);
    windowClass.lpfnWndProc = WindowProc;
    windowClass.hInstance = GetModuleHandleW(nullptr);
    windowClass.lpszClassName = L"P2PVddLoadWindow";
    RegisterClassExW(&windowClass);

    const int width = search.Rect.right - search.Rect.left;
    const int height = search.Rect.bottom - search.Rect.top;
    HWND window = CreateWindowExW(
        WS_EX_TOPMOST,
        windowClass.lpszClassName,
        L"P2PVddLoad",
        WS_POPUP | WS_VISIBLE,
        search.Rect.left,
        search.Rect.top,
        width,
        height,
        nullptr,
        nullptr,
        windowClass.hInstance,
        nullptr);
    if (window == nullptr)
    {
        printf("LOAD window-failed\n");
        return 3;
    }
    ShowWindow(window, SW_SHOW);

    DXGI_SWAP_CHAIN_DESC swapDesc = {};
    swapDesc.BufferCount = 2;
    swapDesc.BufferDesc.Width = 0;
    swapDesc.BufferDesc.Height = 0;
    swapDesc.BufferDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    swapDesc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    swapDesc.OutputWindow = window;
    swapDesc.SampleDesc.Count = 1;
    swapDesc.Windowed = TRUE;
    swapDesc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;

    ID3D11Device* device = nullptr;
    ID3D11DeviceContext* context = nullptr;
    IDXGISwapChain* swapChain = nullptr;
    D3D_FEATURE_LEVEL level = {};
    HRESULT hr = D3D11CreateDeviceAndSwapChain(
        nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, 0,
        nullptr, 0, D3D11_SDK_VERSION, &swapDesc,
        &swapChain, &device, &level, &context);
    if (FAILED(hr))
    {
        printf("LOAD d3d-failed hr=0x%08lX\n", (unsigned long)hr);
        DestroyWindow(window);
        return 4;
    }

    ID3D11Texture2D* backBuffer = nullptr;
    ID3D11RenderTargetView* renderTarget = nullptr;
    swapChain->GetBuffer(0, IID_PPV_ARGS(&backBuffer));
    if (backBuffer != nullptr)
    {
        device->CreateRenderTargetView(backBuffer, nullptr, &renderTarget);
        backBuffer->Release();
    }

    LARGE_INTEGER frequency = {};
    LARGE_INTEGER start = {};
    LARGE_INTEGER now = {};
    QueryPerformanceFrequency(&frequency);
    QueryPerformanceCounter(&start);

    unsigned long long frames = 0;
    double elapsed = 0.0;
    for (;;)
    {
        MSG message = {};
        while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE))
        {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }

        QueryPerformanceCounter(&now);
        elapsed = (double)(now.QuadPart - start.QuadPart) / (double)frequency.QuadPart;
        if (elapsed >= durationSeconds)
        {
            break;
        }

        const float phase = (float)(std::fmod(elapsed * 2.0, 1.0));
        const float color[4] = { phase, 1.0f - phase, 0.35f, 1.0f };
        if (renderTarget != nullptr)
        {
            context->ClearRenderTargetView(renderTarget, color);
        }
        swapChain->Present(0, 0);
        ++frames;
    }

    const double fps = (elapsed > 0.0) ? (double)frames / elapsed : 0.0;
    printf("PRESENTED frames=%llu seconds=%.2f fps=%.1f\n", frames, elapsed, fps);

    if (renderTarget != nullptr) renderTarget->Release();
    if (swapChain != nullptr) swapChain->Release();
    if (context != nullptr) context->Release();
    if (device != nullptr) device->Release();
    DestroyWindow(window);

    return fps >= 60.0 ? 0 : 5;
}
