#pragma once
#include "copy_gpu.h"
#include "frames.h"
#include <mutex>

namespace psvrp_quad {
using Picture=std::shared_ptr<const Inset>;
static_assert(copySlots==slotCount);
class Source {
    template<class T> struct Named {
        Microsoft::WRL::ComPtr<T> object;
        HANDLE shared{};
        ~Named(){ if(shared)CloseHandle(shared); }
    };
    struct Slot : Named<ID3D12Resource> {
        std::shared_ptr<Inset> image;
        uint64_t lastRead{};
        DXGI_FORMAT format{};
        unsigned width{},height{};
    } slots[slotCount];
    Named<ID3D12Fence> ready,read;
    std::unique_ptr<CopyGpu> gpu;
    std::mutex commands;
    DWORD owner{};
    uint64_t session{},serial{};
    bool valid{};
    template<class T> bool publish(Named<T>& n,unsigned index) {
        wchar_t name[112];
        resourceName(name,owner,GetCurrentProcessId(),session,index);
        return SUCCEEDED(gpu->device->CreateSharedHandle(n.object.Get(),nullptr,GENERIC_ALL,name,&n.shared));
    }
    bool fence(Named<ID3D12Fence>& n,unsigned index){
        return SUCCEEDED(gpu->device->CreateFence(0,D3D12_FENCE_FLAG_SHARED,IID_PPV_ARGS(&n.object))) &&
               publish(n,index);
    }
    bool allocate(unsigned i,DXGI_FORMAT format,unsigned width,unsigned height){
        auto& slot=slots[i];
        D3D12_HEAP_PROPERTIES heap{D3D12_HEAP_TYPE_DEFAULT};
        heap.CreationNodeMask=heap.VisibleNodeMask=1;
        D3D12_RESOURCE_DESC desc{D3D12_RESOURCE_DIMENSION_TEXTURE2D,0,width,height,1,1,
            format,{1,0},D3D12_TEXTURE_LAYOUT_UNKNOWN,D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        if(FAILED(gpu->device->CreateCommittedResource(&heap,D3D12_HEAP_FLAG_SHARED,&desc,
            D3D12_RESOURCE_STATE_COMMON,nullptr,IID_PPV_ARGS(&slot.object))) ||
           !publish<ID3D12Resource>(slot,i) ||
           !gpu->bind(i,{slot.object.Get(),slot.shared,format,width,height}))return false;
        slot.format=format;
        slot.width=width;
        slot.height=height;
        slot.image=std::make_shared<Inset>(Inset{0,i});
        return true;
    }
public:
    Source()=default;
    Source(const Source&)=delete;
    bool start(DWORD server,std::unique_ptr<CopyGpu> backend){
        if(!backend || !backend->device)return false;
        LARGE_INTEGER counter{};
        QueryPerformanceCounter(&counter);
        session=counter.QuadPart;
        owner=server;
        gpu=std::move(backend);
        valid=fence(ready,producerFence) && fence(read,consumerFence) &&
            gpu->init(ready.object.Get(),ready.shared);
        return valid;
    }
    void drain() noexcept {
        std::lock_guard lock(commands);
        if(gpu)gpu->drain();
    }
    uint64_t key() const {return valid?session:0;}
    // Each last successful release pins its own content, independently of
    // which wide/detail swapchains the application will submit next.
    Picture capture(uint64_t src,DXGI_FORMAT fmt,unsigned x,unsigned width,unsigned height) noexcept try {
        if(!valid || !src || !fmt)return {};
        std::unique_lock lock(commands,std::try_to_lock);
        if(!lock)return {};
        auto written=ready.object->GetCompletedValue(), sample=read.object->GetCompletedValue();
        if(written==UINT64_MAX || sample==UINT64_MAX){valid=false;return {};}
        for(unsigned i=0;i<slotCount;i++) {
            auto& s=slots[i];
            if(!s.image && !allocate(i,fmt,width,height)){valid=false;return {};}
            if(s.image.use_count()!=1 || s.lastRead>sample || s.image->ready>written ||
               s.format!=fmt || s.width!=width || s.height!=height)continue;
            if(!gpu->copy(i,src,x,0,++serial)){valid=false;return {};}
            s.image->ready=serial;
            return s.image;
        }
        return {}; // No idle slot. Never overwrite or wait on the application thread.
    } catch(...) {valid=false;return {};}
    void finish(const CopyFrame& f,bool safe){
        if(!safe){valid=false;return;}
        if(f.consumed)for(const auto& image:f.image)slots[image.slot].lastRead=f.serial;
    }
};
}
