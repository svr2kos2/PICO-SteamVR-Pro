#pragma once
#include "timing.h"
#include <d3d11_4.h>
#include <d3d12.h>
#include <wrl/client.h>

namespace texture_probe::timing {
using Microsoft::WRL::ComPtr;
// Only compiled in the isolated diagnostic driver. Read tiny regions in
// submission order and consume them asynchronously at subsequent Presents.
class Observer {
    Mapping link;
    ComPtr<ID3D11Fence> complete;
    ComPtr<ID3D11Texture2D> detail[slots];
    struct Read {
        ComPtr<ID3D11Texture2D> stage;
        Present sample{};
    } pending[8];
    unsigned head{},tail{};
    bool failed=false;
    void fail(const char* what,HRESULT hr=E_FAIL) {
        char msg[128];
        sprintf_s(msg,"PSVRP quad: timing %s failed %08lx",what,hr);
        vr::VRDriverLog()->Log(msg);
        if(link.data)InterlockedIncrement(&link.data->failed);
        failed=true;
    }
    void connect(DWORD pid,ID3D11Device* device) {
        if(!link.open(GetCurrentProcessId(),pid,false))return fail("mapping");
        ComPtr<ID3D11Device1> dev;
        HRESULT hr=device->QueryInterface(IID_PPV_ARGS(&dev));
        if(FAILED(hr))return fail("device",hr);
        if(load(link.data->queued)) {
            // Open the named NT fence on the same adapter, then use D3D11
            // for both observing completion and consuming the actual pixels.
            ComPtr<IDXGIDevice> dxgi;
            ComPtr<IDXGIAdapter> adapter;
            ComPtr<ID3D12Device> opener;
            ComPtr<ID3D11Device5> dev5;
            if(FAILED(hr=device->QueryInterface(IID_PPV_ARGS(&dxgi))) ||
               FAILED(hr=dxgi->GetAdapter(&adapter)) ||
               FAILED(hr=D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&opener))) ||
               FAILED(hr=device->QueryInterface(IID_PPV_ARGS(&dev5))))return fail("fence device",hr);
            wchar_t name[96];
            link.name(name,slots+1);
            HANDLE shared{};
            hr=opener->OpenSharedHandleByName(name,GENERIC_ALL,&shared);
            if(FAILED(hr))return fail("fence name",hr);
            hr=dev5->OpenSharedFence(shared,IID_PPV_ARGS(&complete));
            CloseHandle(shared);
            if(FAILED(hr))return fail("shared fence",hr);
        }
        for(unsigned i=0;i<slots;++i) {
            wchar_t name[96];
            link.name(name,i);
            hr=dev->OpenSharedResourceByName(name,DXGI_SHARED_RESOURCE_READ,IID_PPV_ARGS(&detail[i]));
            if(FAILED(hr))return fail("open shared insets",hr);
            D3D11_TEXTURE2D_DESC d{};
            detail[i]->GetDesc(&d);
            if(d.Width!=width[2]*2 || d.Height!=height[2] || d.Format!=DXGI_FORMAT_R8G8B8A8_UNORM ||
                d.ArraySize!=1 || d.SampleDesc.Count!=1)return fail("inset format");
        }
        D3D11_TEXTURE2D_DESC d{};
        d.Width=4;d.Height=d.ArraySize=d.MipLevels=d.SampleDesc.Count=1;
        d.Format=DXGI_FORMAT_R8G8B8A8_TYPELESS;
        d.Usage=D3D11_USAGE_STAGING;
        d.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        for(auto& item:pending) {
            hr=device->CreateTexture2D(&d,nullptr,&item.stage);
            if(FAILED(hr))return fail("staging",hr);
        }
        vr::VRDriverLog()->Log("PSVRP quad: timing connected");
    }
    void drain(ID3D11DeviceContext* ctx) {
        auto& q=*link.data;
        while(tail!=head) {
            auto& item=pending[tail%8];
            D3D11_MAPPED_SUBRESOURCE m{};
            HRESULT hr=ctx->Map(item.stage.Get(),0,D3D11_MAP_READ,D3D11_MAP_FLAG_DO_NOT_WAIT,&m);
            if(hr==DXGI_ERROR_WAS_STILL_DRAWING)return;
            if(FAILED(hr))return fail("map",hr);
            auto& p=item.sample;
            for(unsigned i=0;i<4;i++) {
                auto* rgba=static_cast<const uint8_t*>(m.pData)+4*i;
                unsigned code=rgba[0]==40+50*i && rgba[3]==255?(unsigned(rgba[1])<<8)|rgba[2]:0;
                (i<2?p.base[i]:p.inset[i-2])=code;
            }
            ctx->Unmap(item.stage.Get(),0);
            InterlockedDecrement(&q.readers[unsigned(p.before)%slots]);
            if(tail>=capacity)return fail("event capacity");
            q.events[tail++]=p;
            InterlockedExchange(&q.count,LONG(tail));
        }
    }
public:
    void observe(ID3D11Device* device,DWORD pid,ID3D11Texture2D* l,ID3D11Texture2D* r) {
        if(failed || !pid)return;
        D3D11_TEXTURE2D_DESC desc{};
        l->GetDesc(&desc);
        if(desc.Width!=width[0] || desc.Height!=height[0])return;
        if(!link.data)connect(pid,device);
        if(failed || pid!=link.app)return;
        ComPtr<ID3D11DeviceContext> ctx;
        device->GetImmediateContext(&ctx);
        drain(ctx.Get());
        if(failed)return;
        if(head-tail>=8)return fail("staging backlog");
        auto& q=*link.data;
        auto& item=pending[head%8];
        auto& p=item.sample;
        p.us=now();
        p.ready=load(q.ready);p.before=load(q.before);p.after=load(q.after);
        if(p.before<=0)return;
        if(complete) {
            p.completedAtPresent=complete->GetCompletedValue();
            if(p.completedAtPresent==UINT64_MAX)return fail("fence device lost");
            if(p.completedAtPresent<uint64_t(p.before)) {
                ComPtr<ID3D11DeviceContext4> ctx4;
                if(FAILED(ctx.As(&ctx4)) || FAILED(ctx4->Wait(complete.Get(),p.before)))return fail("GPU wait");
            }
        }
        auto slot=unsigned(p.before)%slots;
        for(;;) {
            const LONG n=load(q.readers[slot]);
            if(n<0)return fail("slot ownership");
            if(InterlockedCompareExchange(&q.readers[slot],n+1,n)==n)break;
        }
        auto sample=[&](ID3D11Texture2D* image,UINT index,UINT x,UINT y){
            D3D11_BOX rect{x,y,0,x+1,y+1,1};
            ctx->CopySubresourceRegion(item.stage.Get(),0,index,0,0,image,0,&rect);
        };
        sample(l,0,width[0]/2,height[0]/2);
        sample(r,1,width[0]/2,height[0]/2);
        sample(detail[slot].Get(),2,width[2]/2,height[2]/2);
        sample(detail[slot].Get(),3,width[2]+width[2]/2,height[2]/2);
        ++head;
    }
};
}
