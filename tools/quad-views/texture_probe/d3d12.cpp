#define XR_USE_GRAPHICS_API_D3D12
#include "backend.h"
#include "dimensions.h"
#include <d3d12.h>
#include <dxgi1_4.h>
#include <wrl/client.h>
#include <openxr/openxr_platform.h>
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <span>
#include <stdexcept>
#include <unordered_map>

#pragma comment(lib,"dxgi.lib")
#pragma comment(lib,"d3d12.lib")

namespace texture_probe {
namespace {
using Microsoft::WRL::ComPtr;

void checkHR(HRESULT hr,const char* operation) {
    if (FAILED(hr)) {
        std::fprintf(stderr,"D3D12 HRESULT 0x%08lx at %s\n",static_cast<unsigned long>(hr),operation);
        throw std::runtime_error(operation);
    }
}

struct Chain {
    DXGI_FORMAT format{};
    // The runtime owns these references through xrDestroySwapchain.
    std::vector<XrSwapchainImageD3D12KHR> images;
};

class D3D12Backend final : public Backend {
    ComPtr<ID3D12Device> device;
    ComPtr<ID3D12CommandQueue> queue;
    ComPtr<ID3D12CommandAllocator> allocator;
    ComPtr<ID3D12GraphicsCommandList> commands;
    ComPtr<ID3D12DescriptorHeap> rtv;
    ComPtr<ID3D12Fence> fence,copyGate,copyDone;
    UINT64 localSerial=0,pendingCopy=0;
    HANDLE done=nullptr;
    XrGraphicsBindingD3D12KHR graphics{XR_TYPE_GRAPHICS_BINDING_D3D12_KHR};
    std::unordered_map<XrSwapchain,Chain> chains;
    std::vector<ComPtr<ID3D12Resource>> insets;
public:
    D3D12Backend(XrInstance instance,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
        PFN_xrVoidFunction proc=nullptr;
        if (XR_FAILED(get(instance,"xrGetD3D12GraphicsRequirementsKHR",&proc)) || !proc)
            throw std::runtime_error("Missing xrGetD3D12GraphicsRequirementsKHR");
        XrGraphicsRequirementsD3D12KHR req{XR_TYPE_GRAPHICS_REQUIREMENTS_D3D12_KHR};
        if (XR_FAILED(reinterpret_cast<PFN_xrGetD3D12GraphicsRequirementsKHR>(proc)(instance,system,&req)))
            throw std::runtime_error("xrGetD3D12GraphicsRequirementsKHR");
        ComPtr<IDXGIFactory4> factory;
        ComPtr<IDXGIAdapter1> adapter;
        checkHR(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"CreateDXGIFactory1");
        checkHR(factory->EnumAdapterByLuid(req.adapterLuid,IID_PPV_ARGS(&adapter)),"EnumAdapterByLuid");
        checkHR(D3D12CreateDevice(adapter.Get(),req.minFeatureLevel,IID_PPV_ARGS(&device)),"D3D12CreateDevice");
        D3D12_COMMAND_QUEUE_DESC desc{};
        desc.Type=D3D12_COMMAND_LIST_TYPE_DIRECT;
        checkHR(device->CreateCommandQueue(&desc,IID_PPV_ARGS(&queue)),"CreateCommandQueue");
        checkHR(device->CreateCommandAllocator(desc.Type,IID_PPV_ARGS(&allocator)),"CreateCommandAllocator");
        checkHR(device->CreateCommandList(0,desc.Type,allocator.Get(),nullptr,IID_PPV_ARGS(&commands)),"CreateCommandList");
        checkHR(commands->Close(),"Initial close");
        D3D12_DESCRIPTOR_HEAP_DESC heap{};
        heap.Type=D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
        heap.NumDescriptors=1;
        checkHR(device->CreateDescriptorHeap(&heap,IID_PPV_ARGS(&rtv)),"CreateDescriptorHeap");
        checkHR(device->CreateFence(0,D3D12_FENCE_FLAG_NONE,IID_PPV_ARGS(&fence)),"CreateFence");
        graphics.device=device.Get();
        graphics.queue=queue.Get();
        done=CreateEventW(nullptr,FALSE,FALSE,nullptr);
        if (!done) throw std::runtime_error("D3D12 fence event");
    }
    ~D3D12Backend() override {
        try { waitForCopy(); }
        catch (const std::exception& e) { std::fprintf(stderr,"D3D12 drain failed: %s\n",e.what()); }
        CloseHandle(done);
    }
    const void* binding() const override { return &graphics; }
    int64_t format(const std::vector<int64_t>& available,bool float16) const override {
        if(float16){
            constexpr int64_t fp16=DXGI_FORMAT_R16G16B16A16_FLOAT;
            if(std::find(available.begin(),available.end(),fp16)==available.end())
                throw std::runtime_error("D3D12 RGBA16F swapchain format not available");
            return fp16;
        }
        for (auto f:{DXGI_FORMAT_R8G8B8A8_UNORM,DXGI_FORMAT_R8G8B8A8_UNORM_SRGB,
                     DXGI_FORMAT_B8G8R8A8_UNORM,DXGI_FORMAT_B8G8R8A8_UNORM_SRGB})
            if (std::find(available.begin(),available.end(),f)!=available.end()) return f;
        throw std::runtime_error("D3D12 requires RGBA8 or BGRA8");
    }
    void enumerate(XrSwapchain swap,PFN_xrEnumerateSwapchainImages query,
                   uint32_t imageWidth,uint32_t imageHeight,int64_t fmt) override {
        uint32_t count=0;
        if (XR_FAILED(query(swap,0,&count,nullptr)) || !count)
            throw std::runtime_error("D3D12 image count");
        auto& chain=chains[swap];
        chain.format=static_cast<DXGI_FORMAT>(fmt);
        chain.images.assign(count,XrSwapchainImageD3D12KHR{XR_TYPE_SWAPCHAIN_IMAGE_D3D12_KHR});
        auto* base=reinterpret_cast<XrSwapchainImageBaseHeader*>(chain.images.data());
        if (XR_FAILED(query(swap,count,&count,base)) || count!=chain.images.size())
            throw std::runtime_error("D3D12 image enumeration");
        for (const auto& image:chain.images) {
            if (!image.texture) throw std::runtime_error("D3D12 null image");
            const auto d=image.texture->GetDesc();
            if (d.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.Width!=imageWidth || d.Height!=imageHeight ||
                d.SampleDesc.Count!=1 || d.DepthOrArraySize!=1 || !(d.Flags&D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET))
                throw std::runtime_error("D3D12 unexpected swapchain texture");
        }
    }
    void paint(XrSwapchain swap,uint32_t index,uint32_t rgb) override {
        clear(swap,index,{&rgb,1});
    }
    void paintPacked(XrSwapchain swap,uint32_t index,const uint32_t (&rgb)[4]) override {
        clear(swap,index,rgb);
    }
    void initInsets(const std::vector<HANDLE>& slots) override {
        if (slots.empty()) throw std::runtime_error("D3D12 missing inset slots");
        waitForCopy();
        insets.clear();
        for (HANDLE handle:slots) {
            ComPtr<ID3D12Resource> target;
            checkHR(device->OpenSharedHandle(handle,IID_PPV_ARGS(&target)),"Open shared inset texture");
            const auto d=target->GetDesc();
            if (d.Dimension!=D3D12_RESOURCE_DIMENSION_TEXTURE2D || d.Width!=2*width[2] ||
                d.Height!=height[2] || d.Format!=DXGI_FORMAT_R8G8B8A8_UNORM ||
                d.DepthOrArraySize!=1 || d.MipLevels!=1 || d.SampleDesc.Count!=1)
                throw std::runtime_error("D3D12 unexpected shared inset texture");
            insets.push_back(std::move(target));
        }
    }
    void initQueue(HANDLE gate,HANDLE completed) override {
        if (copyGate || copyDone) throw std::runtime_error("D3D12 copy fences already initialized");
        checkHR(device->OpenSharedHandle(gate,IID_PPV_ARGS(&copyGate)),"Open shared copy gate");
        checkHR(device->OpenSharedHandle(completed,IID_PPV_ARGS(&copyDone)),"Open shared copy completion");
    }
    void copyInsets(uint32_t slot,XrSwapchain l,uint32_t li,XrSwapchain r,uint32_t ri,uint64_t serial=0) override {
        if (serial && (!copyGate || !copyDone)) throw std::runtime_error("D3D12 missing copy fences");
        const bool packed=l==r;
        if (packed && li!=ri) throw std::runtime_error("D3D12 inconsistent packed indices");
        D3D12_TEXTURE_COPY_LOCATION dst{},src[2]{};
        dst.pResource=insets.at(slot).Get();
        for (unsigned eye=0;eye<2;++eye) {
            const auto& chain=chains.at(eye?r:l);
            src[eye].pResource=chain.images.at(eye?ri:li).texture;
            const auto d=src[eye].pResource->GetDesc();
            // Preserve the encoded bytes of sRGB views. No format conversion
            // is performed by a copy within the RGBA8 typeless family.
            auto rgba=[](DXGI_FORMAT f) {
                return f==DXGI_FORMAT_R8G8B8A8_UNORM || f==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
            };
            if (!rgba(chain.format) || (!rgba(d.Format) && d.Format!=DXGI_FORMAT_R8G8B8A8_TYPELESS) ||
                d.Width!=(packed?packedWidth:width[2]) || d.Height!=(packed?height[0]:height[2]) || d.MipLevels!=1)
                throw std::runtime_error("D3D12 incompatible inset source");
        }
        beginCommands();
        // A strip contains both crops in one subresource. Transition it once.
        D3D12_RESOURCE_BARRIER barriers[3]{};
        barriers[0].Transition={dst.pResource,0,D3D12_RESOURCE_STATE_COMMON,D3D12_RESOURCE_STATE_COPY_DEST};
        const UINT count=packed?2:3;
        for (UINT i=1;i<count;++i)
            barriers[i].Transition={src[i-1].pResource,0,D3D12_RESOURCE_STATE_RENDER_TARGET,D3D12_RESOURCE_STATE_COPY_SOURCE};
        commands->ResourceBarrier(count,barriers);
        for (unsigned eye=0;eye<2;++eye) {
            const UINT x=packed?left[2+eye]:0;
            const D3D12_BOX crop{x,0,0,x+width[2],height[2],1};
            commands->CopyTextureRegion(&dst,eye*width[2],0,0,&src[eye],&crop);
        }
        for (UINT i=0;i<count;++i)
            std::swap(barriers[i].Transition.StateBefore,barriers[i].Transition.StateAfter);
        commands->ResourceBarrier(count,barriers);
        finishCommands(serial);
    }
private:
    void waitForCopy() {
        if (!pendingCopy) return;
        if (copyDone->GetCompletedValue()<pendingCopy) {
            checkHR(copyDone->SetEventOnCompletion(pendingCopy,done),"Wait for inset copy");
            if (WaitForSingleObject(done,5000)!=WAIT_OBJECT_0) throw std::runtime_error("D3D12 copy timeout");
        }
        checkHR(device->GetDeviceRemovedReason(),"D3D12 inset GPU completion");
        pendingCopy=0;
    }
    void beginCommands() {
        // The test uses one allocator. Keep the submission asynchronous
        // through xrEndFrame and drain only before the next reset or teardown.
        waitForCopy();
        checkHR(allocator->Reset(),"Reset allocator");
        checkHR(commands->Reset(allocator.Get(),nullptr),"Reset command list");
    }
    void clear(XrSwapchain swap,uint32_t index,std::span<const uint32_t> colors) {
        auto it=chains.find(swap);
        if (it==chains.end() || index>=it->second.images.size()) throw std::runtime_error("D3D12 missing image");
        const auto& chain=it->second;
        const bool srgb=chain.format==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB || chain.format==DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
        auto linear=[srgb](uint32_t value) {
            const float c=float(value&255)/255.0f;
            if (!srgb) return c;
            return c<=0.04045f ? c/12.92f : std::pow((c+0.055f)/1.055f,2.4f);
        };
        auto target=rtv->GetCPUDescriptorHandleForHeapStart();
        D3D12_RENDER_TARGET_VIEW_DESC view{};
        view.Format=chain.format;
        view.ViewDimension=D3D12_RTV_DIMENSION_TEXTURE2D;
        device->CreateRenderTargetView(chain.images[index].texture,&view,target);
        beginCommands();
        // XR_KHR_D3D12_enable gives us color images in RENDER_TARGET and
        // requires that same state at release. A clear needs no transition.
        if (quadPattern.frame) {
            quadPattern.draw(uint32_t(colors.size()),[&](UINT x,UINT y,UINT w,UINT h,uint32_t rgb) {
                const float color[]={linear(rgb>>16),linear(rgb>>8),linear(rgb),1.0f};
                const D3D12_RECT rect{LONG(x),LONG(y),LONG(x+w),LONG(y+h)};
                commands->ClearRenderTargetView(target,color,1,&rect);
            });
        } else for (size_t i=0;i<colors.size();++i) {
            const auto rgb=colors[i];
            const float color[]={linear(rgb>>16),linear(rgb>>8),linear(rgb),1.0f};
            if (colors.size()==1) {
                commands->ClearRenderTargetView(target,color,0,nullptr);
            } else {
                const D3D12_RECT rect{LONG(left[i]),0,LONG(left[i]+width[i]),LONG(height[i])};
                commands->ClearRenderTargetView(target,color,1,&rect);
            }
        }
        finishCommands();
    }
    void finishCommands(uint64_t serial=0) {
        checkHR(commands->Close(),"Close command list");
        ID3D12CommandList* lists[]={commands.Get()};
        if (serial) checkHR(queue->Wait(copyGate.Get(),serial),"Queue wait for inset gate");
        queue->ExecuteCommandLists(1,lists);
        if (serial) {
            checkHR(queue->Signal(copyDone.Get(),serial),"Signal shared inset completion");
            pendingCopy=serial;
            return;
        }
        checkHR(queue->Signal(fence.Get(),++localSerial),"Signal");
        checkHR(fence->SetEventOnCompletion(localSerial,done),"SetEventOnCompletion");
        if (WaitForSingleObject(done,5000)!=WAIT_OBJECT_0) throw std::runtime_error("D3D12 GPU wait failed");
        checkHR(device->GetDeviceRemovedReason(),"D3D12 GPU completion");
    }
};
}

std::unique_ptr<Backend> makeD3D12(XrInstance instance,XrSystemId system,PFN_xrGetInstanceProcAddr get) {
    return std::make_unique<D3D12Backend>(instance,system,get);
}
}
