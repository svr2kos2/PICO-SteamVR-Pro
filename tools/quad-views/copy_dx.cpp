#define XR_USE_GRAPHICS_API_D3D12
#include "copy_gpu.h"
#include <openxr/openxr_platform.h>
#include <new>
#include <utility>

namespace psvrp_quad {
namespace {
using Microsoft::WRL::ComPtr;

// A swapchain may expose a typeless resource behind its typed XR view.
// A copy preserves the encoded bytes, including sRGB, within one family.
DXGI_FORMAT family(DXGI_FORMAT format) noexcept {
    switch(format) {
    case DXGI_FORMAT_R8G8B8A8_TYPELESS:
    case DXGI_FORMAT_R8G8B8A8_UNORM:
    case DXGI_FORMAT_R8G8B8A8_UNORM_SRGB: return DXGI_FORMAT_R8G8B8A8_TYPELESS;
    case DXGI_FORMAT_B8G8R8A8_TYPELESS:
    case DXGI_FORMAT_B8G8R8A8_UNORM:
    case DXGI_FORMAT_B8G8R8A8_UNORM_SRGB: return DXGI_FORMAT_B8G8R8A8_TYPELESS;
    case DXGI_FORMAT_R16G16B16A16_TYPELESS:
    case DXGI_FORMAT_R16G16B16A16_FLOAT: return DXGI_FORMAT_R16G16B16A16_TYPELESS;
    default: return DXGI_FORMAT_UNKNOWN;
    }
}

bool singleImage(const D3D12_RESOURCE_DESC& desc) noexcept {
    return desc.Dimension==D3D12_RESOURCE_DIMENSION_TEXTURE2D && desc.SampleDesc.Count==1 &&
           desc.DepthOrArraySize==1 && desc.MipLevels==1;
}

bool onDevice(ID3D12DeviceChild* child,ID3D12Device* device) noexcept {
    ComPtr<ID3D12Device> owner;
    return child && SUCCEEDED(child->GetDevice(IID_PPV_ARGS(&owner))) && owner.Get()==device;
}

class DxCopy final : public CopyGpu {
    struct Slot {
        ComPtr<ID3D12CommandAllocator> allocator;
        ComPtr<ID3D12GraphicsCommandList> list;
        ComPtr<ID3D12Resource> target,source;
        DXGI_FORMAT formatFamily{};
        unsigned width{},height{};
        uint64_t submitted{};
    };
    ComPtr<ID3D12CommandQueue> queue;
    ComPtr<ID3D12Fence> fence;
    Slot slots[copySlots];
    uint64_t last{};
    bool signalFailed{};
public:
    explicit DxCopy(const XrGraphicsBindingD3D12KHR& binding) noexcept : queue(binding.queue) {
        device=binding.device;
    }
    ~DxCopy() override { drain(); }

    bool init(ID3D12Fence* completion,HANDLE) noexcept override {
        if(fence || !onDevice(completion,device.Get()))return false;
        fence=completion;
        return true;
    }

    bool bind(unsigned slot,const CopyTarget& target) noexcept override {
        if(!fence || slot>=copySlots || slots[slot].target || !onDevice(target.resource,device.Get()))return false;
        const auto desc=target.resource->GetDesc();
        const auto fmt=family(target.format);
        if(!singleImage(desc) || fmt==DXGI_FORMAT_UNKNOWN || fmt==target.format ||
           family(desc.Format)!=fmt || desc.Width!=target.width || desc.Height!=target.height)return false;
        Slot next;
        constexpr auto type=D3D12_COMMAND_LIST_TYPE_DIRECT;
        if(FAILED(device->CreateCommandAllocator(type,IID_PPV_ARGS(&next.allocator))) ||
           FAILED(device->CreateCommandList(queue->GetDesc().NodeMask,type,next.allocator.Get(),nullptr,
                                            IID_PPV_ARGS(&next.list))) || FAILED(next.list->Close()))return false;
        next.target=target.resource;
        next.formatFamily=fmt;
        next.width=target.width;
        next.height=target.height;
        slots[slot]=std::move(next);
        return true;
    }

    bool copy(unsigned slot,uint64_t source,unsigned x,unsigned y,uint64_t serial) noexcept override {
        if(slot>=copySlots || !fence || signalFailed || serial<=last || serial==UINT64_MAX)return false;
        auto& s=slots[slot];
        const auto completed=fence->GetCompletedValue();
        // Never reset an allocator in flight or stall the XR game thread.
        if(!s.target || completed<s.submitted || completed>=serial)return false;
        auto* image=reinterpret_cast<ID3D12Resource*>(source);
        if(!onDevice(image,device.Get()) || image==s.target.Get())return false;
        const auto desc=image->GetDesc();
        if(!singleImage(desc) || !(desc.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET) ||
           family(desc.Format)!=s.formatFamily || uint64_t{x}+s.width>desc.Width ||
           uint64_t{y}+s.height>desc.Height)return false;
        auto* list=s.list.Get();
        if(FAILED(s.allocator->Reset()) || FAILED(list->Reset(s.allocator.Get(),nullptr)))return false;

        // Copy before xrReleaseSwapchainImage on the bound XR queue. Restore
        // the XR color image to RENDER_TARGET and the shared target to COMMON.
        D3D12_RESOURCE_BARRIER barriers[2]{};
        barriers[0].Transition={image,0,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_COPY_SOURCE};
        barriers[1].Transition={s.target.Get(),0,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_DEST};
        list->ResourceBarrier(2,barriers);
        D3D12_TEXTURE_COPY_LOCATION src{},dst{};
        src.pResource=image;
        dst.pResource=s.target.Get();
        const D3D12_BOX crop{x,y,0,x+s.width,y+s.height,1};
        list->CopyTextureRegion(&dst,0,0,0,&src,&crop);
        for(auto& b:barriers)std::swap(b.Transition.StateBefore,b.Transition.StateAfter);
        list->ResourceBarrier(2,barriers);
        if(FAILED(list->Close()))return false;

        s.source=image;
        ID3D12CommandList* commands[]={list};
        queue->ExecuteCommandLists(1,commands);
        s.submitted=last=serial;
        signalFailed=FAILED(queue->Signal(fence.Get(),serial));
        return !signalFailed;
    }

    void drain() noexcept override {
        if(!last)return;
        // The last copy already has its own marker. A new signal here would
        // unnecessarily wait for subsequent game work on this same queue.
        while(signalFailed && SUCCEEDED(device->GetDeviceRemovedReason())) {
            signalFailed=FAILED(queue->Signal(fence.Get(),last));
            if(signalFailed)Sleep(1);
        }
        while(fence->GetCompletedValue()<last && SUCCEEDED(device->GetDeviceRemovedReason())) {
            if(FAILED(fence->SetEventOnCompletion(last,nullptr)))Sleep(1);
        }
        for(auto& slot:slots)slot.source.Reset();
    }
};
}

std::unique_ptr<CopyGpu> makeDx(const XrBaseInStructure* binding) {
    if(!binding || binding->type!=XR_TYPE_GRAPHICS_BINDING_D3D12_KHR)return {};
    const auto& dx=*reinterpret_cast<const XrGraphicsBindingD3D12KHR*>(binding);
    if(!dx.device || !onDevice(dx.queue,dx.device) || dx.queue->GetDesc().Type!=D3D12_COMMAND_LIST_TYPE_DIRECT)
        return {};
    return std::unique_ptr<CopyGpu>(new(std::nothrow) DxCopy(dx));
}
}
