#pragma once
#include "timing.h"
#include "backend.h"
#include <dxgi1_6.h>
#include <d3d12.h>
#include <wrl/client.h>
#include <algorithm>
#include <cstring>
#include <thread>

namespace texture_probe::timing {
using Microsoft::WRL::ComPtr;
struct Phase { const char* name; unsigned workUs,holdUs; };
struct Trial {
    Mapping link;
    ComPtr<ID3D12Device> device;
    ComPtr<ID3D12Resource> textures[slots];
    std::vector<HANDLE> handles;
    int64_t start{},begin{},ready{},before{};
    Phase phase{};
    unsigned id{},content{};
    HANDLE timer{};
    ComPtr<ID3D12Fence> gate,complete;
    std::jthread release;
    int64_t gateUs{};
    uint64_t completedAtSubmit{};
    ~Trial(){
        if(release.joinable())release.join();
        for(auto h:handles)CloseHandle(h);
        if(timer)CloseHandle(timer);
    }
    static void check(HRESULT hr,const char* what) {
        if(FAILED(hr)) {
            std::fprintf(stderr,"%s HRESULT=%08lx\n",what,hr);
            throw std::runtime_error(what);
        }
    }
    void init(DWORD server,Backend& backend) {
        timer=CreateWaitableTimerExW(nullptr,nullptr,CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,TIMER_ALL_ACCESS);
        if(!timer)throw std::runtime_error("high resolution timer");
        if(!link.open(server,GetCurrentProcessId(),true))throw std::runtime_error("timing mapping");
        ComPtr<IDXGIFactory6> factory;
        ComPtr<IDXGIAdapter1> adapter;
        check(CreateDXGIFactory1(IID_PPV_ARGS(&factory)),"DXGI factory");
        check(factory->EnumAdapterByGpuPreference(0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,IID_PPV_ARGS(&adapter)),"test adapter");
        check(D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&device)),"shared device");
        D3D12_HEAP_PROPERTIES heap{D3D12_HEAP_TYPE_DEFAULT};
        heap.CreationNodeMask=heap.VisibleNodeMask=1;
        D3D12_RESOURCE_DESC desc{D3D12_RESOURCE_DIMENSION_TEXTURE2D,0,2*width[2],height[2],1,1,
            DXGI_FORMAT_R8G8B8A8_UNORM,{1,0},D3D12_TEXTURE_LAYOUT_UNKNOWN,D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
        for(unsigned i=0;i<slots;++i) {
            check(device->CreateCommittedResource(&heap,D3D12_HEAP_FLAG_SHARED,&desc,D3D12_RESOURCE_STATE_COMMON,
                nullptr,IID_PPV_ARGS(&textures[i])),"shared insets");
            wchar_t s[96];
            link.name(s,i);
            HANDLE h{};
            check(device->CreateSharedHandle(textures[i].Get(),nullptr,GENERIC_ALL,s,&h),"publish texture");
            handles.push_back(h);
        }
        backend.initInsets(handles);
        wchar_t mode[2]{};
        if(GetEnvironmentVariableW(L"PSVRP_TIMING_QUEUE",mode,2)==1 && mode[0]==L'1') {
            auto create=[&](ComPtr<ID3D12Fence>& fence, const wchar_t* name) {
                check(device->CreateFence(0,D3D12_FENCE_FLAG_SHARED,IID_PPV_ARGS(&fence)),"queue fence");
                HANDLE h{};
                check(device->CreateSharedHandle(fence.Get(),nullptr,GENERIC_ALL,name,&h),"share fence");
                handles.push_back(h);
                return h;
            };
            wchar_t name[96];
            link.name(name,slots+1);
            auto wait=create(gate,nullptr);
            auto signal=create(complete,name);
            backend.initQueue(wait,signal);
            InterlockedExchange(&link.data->queued,1);
            std::puts("GPU queue timing enabled");
        }
    }
    // Control CPU time to submission. The achieved time includes rendering,
    // synchronization and any scheduler overshoot. It is measured separately.
    void waitUntil(int64_t us) {
        for(;;) {
            auto remaining=us-now();
            if(remaining<=0)break;
            if(remaining<1000) { YieldProcessor(); continue; }
            LARGE_INTEGER delay;
            delay.QuadPart=-(remaining-450)*10;
            if(!SetWaitableTimer(timer,&delay,0,nullptr,nullptr,FALSE) ||
               WaitForSingleObject(timer,500)!=WAIT_OBJECT_0)
                throw std::runtime_error("pacing wait");
        }
    }
    bool finished() const {return start && now()-start>=(gate?17100000:15600000);}
    void enter(unsigned number,int64_t time) {
        id=number;
        gateUs=0;
        begin=time;
        if(!start)start=begin;
        const auto elapsed=begin-start;
        if(elapsed<1600000)phase={"warmup",3000,0};
        else if(elapsed<3600000)phase={"fast",3000,0};
        else if(elapsed<5600000)phase={"edge",10500,0};
        else if(elapsed<7600000)phase={"slow",16000,0};
        else if(elapsed<9600000)phase={"heavy",25000,0};
        else if(elapsed<11600000)phase={"burst",id%9==0?38000u:4000u,0};
        else if(elapsed<13600000)phase={"split",3000,12000};
        else if(elapsed<15100000)phase={"reuse",3000,0};
        else if(gate && elapsed<16600000)phase={"free",0,0};
        else phase={"tail",3000,0};
        if(std::strcmp(phase.name,"reuse")==0 && id%4==0) {
            waitUntil(begin+phase.workUs);
            ready=now();
        } else content=id;
    }
    void copy(Backend& gpu,const XrSwapchain* chains,const uint32_t* indices,bool packed) {
        const auto i=packed?0:2,j=packed?0:3;
        auto& q=*link.data;
        const auto slot=content%slots;
        auto deadline=now()+100000;
        while(InterlockedCompareExchange(&q.readers[slot],-1,0)!=0) {
            if(now()>deadline)throw std::runtime_error("inset slot still busy");
            Sleep(1);
        }
        // Delay only this queue dependency. xrEndFrame can run while the GPU
        // copy is pending, without using a long shader or saturating the GPU.
        if(gate && !phase.workUs) {
            gateUs=now();
            check(gate->Signal(content),"open queue gate");
        } else if(gate) {
            release=std::jthread([this,until=begin+phase.workUs,serial=content] {
                try {waitUntil(until);} catch(...) {InterlockedIncrement(&link.data->failed);}
                gateUs=now();
                if(FAILED(gate->Signal(serial)))InterlockedIncrement(&link.data->failed);
            });
        } else waitUntil(begin+phase.workUs);
        gpu.copyInsets(slot,chains[i],indices[i],chains[j],indices[j],gate?content:0);
        InterlockedExchange(&q.readers[slot],0);
        ready=now();
        InterlockedExchange(&q.ready,content);
    }
    void submit() {
        if(phase.holdUs) {
            if(release.joinable())release.join();
            waitUntil(std::max(ready,gateUs)+phase.holdUs);
        }
        if(complete)completedAtSubmit=complete->GetCompletedValue();
        before=now();
        InterlockedExchange(&link.data->before,content);
    }
    void returned(int64_t predicted) {
        int64_t after=now();
        InterlockedExchange(&link.data->after,content);
        if(release.joinable())release.join();
        std::printf("APP %u %s %u %lld %lld %lld %lld %lld %u",id,phase.name,phase.workUs+phase.holdUs,
                    begin,ready,before,after,predicted,content);
        if(complete)std::printf(" %lld %llu",gateUs,completedAtSubmit);
        std::puts("");
    }
    void report() {
        if(complete) {
            const auto limit=now()+2000000;
            while(complete->GetCompletedValue()<content) {
                if(now()>limit)throw std::runtime_error("GPU queue timeout");
                Sleep(1);
            }
            if(complete->GetCompletedValue()==UINT64_MAX)throw std::runtime_error("GPU device lost");
        }
        Sleep(85);
        auto& q=*link.data;
        LONG total=load(q.count);
        if(total<1 || total>LONG(capacity))throw std::runtime_error("no valid driver readbacks");
        for(LONG i=0;i<total;++i) {
            auto& p=q.events[i];
            std::printf("PRESENT %ld %lld %u %u %u %u %ld %ld %ld",i,p.us,p.base[0],p.base[1],
                        p.inset[0],p.inset[1],p.ready,p.before,p.after);
            if(complete)std::printf(" %llu",p.completedAtPresent);
            std::puts("");
        }
        std::printf("timing app=%u presents=%ld errors=%ld\n",id,total,load(q.failed));
        if(load(q.failed) || !finished())throw std::runtime_error("incomplete timing run");
    }
};
}
