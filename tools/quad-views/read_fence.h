#pragma once
#include "frames.h"
#include <d3d11_4.h>
#include <d3d12.h>
#include <wrl/client.h>

namespace psvrp_quad {
// The producer side is synchronized by SteamVR Present. On the return path
// the runtime only knows about the wide images. Mark the last GPU read of
// the detail images and check it at xrWaitSwapchainImage, before app reuse.
class ReadSignal {
    Microsoft::WRL::ComPtr<ID3D11DeviceContext4> context;
    Microsoft::WRL::ComPtr<ID3D11Fence> fence;
    HANDLE shared{};
    uint64_t key{},value{};
public:
    ReadSignal()=default;
    ReadSignal(const ReadSignal&)=delete;
    ~ReadSignal(){close();}
    void close() noexcept {
        if(shared)CloseHandle(shared);
        shared=nullptr;
        key=value=0;
        fence.Reset();
        context.Reset();
    }
    uint64_t start(ID3D11Device* device) noexcept {
        close();
        Microsoft::WRL::ComPtr<ID3D11Device5> dev;
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> immediate;
        device->GetImmediateContext(&immediate);
        LARGE_INTEGER counter{};
        QueryPerformanceCounter(&counter);
        wchar_t name[112];
        const auto owner=GetCurrentProcessId();
        resourceName(name,owner,owner,counter.QuadPart,consumerFence);
        if(FAILED(device->QueryInterface(IID_PPV_ARGS(&dev))) || FAILED(immediate.As(&context)) ||
           FAILED(dev->CreateFence(0,D3D11_FENCE_FLAG_SHARED,IID_PPV_ARGS(&fence))) ||
           FAILED(fence->CreateSharedHandle(nullptr,GENERIC_ALL,name,&shared))){
            close();
            return 0;
        }
        key=counter.QuadPart;
        return key;
    }
    bool mark(Frame& frame) noexcept {
        if(!key || frame.fence!=key || FAILED(context->Signal(fence.Get(),value+1)))return false;
        context->Flush();
        frame.read=++value;
        return true;
    }
    // Even if the previous process exited without destroying its session,
    // unfinished reads are pinned and completed ones can be evicted by a
    // different application (including one unable to open a shared fence).
    void retire(Queue& queue) const noexcept {
        if(!fence)return;
        const auto done=fence->GetCompletedValue();
        if(done==UINT64_MAX)return;
        for(auto& f:queue.frames)
            if(f.fence==key && f.read && f.read<=done)f.read=0;
    }
};

class ReadWait {
    Microsoft::WRL::ComPtr<ID3D12Fence> fence;
    uint64_t key{};
    bool attempted{};
public:
    uint64_t open(ID3D11Device* device,DWORD owner,uint64_t id) noexcept {
        if(!id || attempted)return key;
        attempted=true;
        // Resolve a server-scoped name instead of importing a process handle.
        // No game context calls or synchronization of unrelated command lists.
        Microsoft::WRL::ComPtr<IDXGIDevice> dxgi;
        Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
        Microsoft::WRL::ComPtr<ID3D12Device> opener;
        wchar_t name[112];
        resourceName(name,owner,owner,id,consumerFence);
        HANDLE shared{};
        if(FAILED(device->QueryInterface(IID_PPV_ARGS(&dxgi))) ||
           FAILED(dxgi->GetAdapter(&adapter)) ||
           FAILED(D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&opener))) ||
           FAILED(opener->OpenSharedHandleByName(name,GENERIC_ALL,&shared)))return 0;
        const auto hr=opener->OpenSharedHandle(shared,IID_PPV_ARGS(&fence));
        CloseHandle(shared);
        if(SUCCEEDED(hr))key=id;
        return key;
    }
    uint64_t completed() const noexcept {
        const auto done=fence?fence->GetCompletedValue():0;
        return done==UINT64_MAX?0:done;
    }
    bool wait(uint64_t target) const noexcept {
        if(!target)return true;
        if(!fence || target==UINT64_MAX)return false;
        if(completed()>=target)return true;
        HANDLE event=CreateEventW(nullptr,FALSE,FALSE,nullptr);
        if(!event)return false;
        const bool ok=SUCCEEDED(fence->SetEventOnCompletion(target,event)) &&
                      WaitForSingleObject(event,1000)==WAIT_OBJECT_0;
        CloseHandle(event);
        return ok && completed()>=target;
    }
};
}
