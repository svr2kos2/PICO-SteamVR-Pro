#pragma once
#include "frames.h"
#include <d3d11_4.h>
#include <d3d12.h>
#include <wrl/client.h>

namespace psvrp_quad {
template<class T>
inline void applyProjection(const T& f,pvr::DirectLayer& base) noexcept {
    for(unsigned i=0;i<2;i++){
        const auto& r=f.region[i];
        auto& rect=base.detailUV[i];
        rect[0]=r.x; rect[1]=r.y; rect[2]=r.width; rect[3]=r.height;
        base.focusUV[i][0]=r.u; base.focusUV[i][1]=r.v;
    }
    base.frameFocus={{f.crop[0],f.crop[1]},f.gazeNs};
    base.appProjection=f.crop[0].x==appProjection.x;
    if(base.appProjection && !f.render)
        for(unsigned e=0;e<2;++e)base.frameFocus.eye[e]=legacyCrop(f.region[e]);
    base.quad=true;
}

class CopyReceiver {
    template<class T> using Ptr=Microsoft::WRL::ComPtr<T>;
    Ptr<ID3D12Device> opener;
    Ptr<ID3D11Device5> dev;
    Ptr<ID3D11DeviceContext4> ctx;
    Ptr<ID3D11Fence> ready,read;
    Ptr<ID3D11Texture2D> images[slotCount];
    uint64_t session{},last{};
    DWORD pid{};
    bool failed{};
    bool init(ID3D11Device* device) {
        Ptr<IDXGIDevice> dxgi;
        Ptr<IDXGIAdapter> adapter;
        Ptr<ID3D11DeviceContext> immediate;
        device->GetImmediateContext(&immediate);
        return SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&dxgi))) &&
               SUCCEEDED(dxgi->GetAdapter(&adapter)) &&
               SUCCEEDED(device->QueryInterface(IID_PPV_ARGS(&dev))) &&
               SUCCEEDED(immediate.As(&ctx)) &&
               SUCCEEDED(D3D12CreateDevice(adapter.Get(),D3D_FEATURE_LEVEL_11_0,IID_PPV_ARGS(&opener)));
    }
    bool openFence(unsigned index,Ptr<ID3D11Fence>& result){
        wchar_t name[112];
        resourceName(name,GetCurrentProcessId(),pid,session,index);
        HANDLE shared{};
        if(FAILED(opener->OpenSharedHandleByName(name,GENERIC_ALL,&shared)))return false;
        const HRESULT hr=dev->OpenSharedFence(shared,IID_PPV_ARGS(&result));
        CloseHandle(shared);
        return SUCCEEDED(hr);
    }
    bool openImage(unsigned index,unsigned width,unsigned height){
        auto& image=images[index];
        if(!image){
            wchar_t name[112];
            resourceName(name,GetCurrentProcessId(),pid,session,index);
            if(FAILED(dev->OpenSharedResourceByName(name,DXGI_SHARED_RESOURCE_READ,IID_PPV_ARGS(&image))))return false;
        }
        D3D11_TEXTURE2D_DESC d{};
        image->GetDesc(&d);
        return d.ArraySize==1 && d.SampleDesc.Count==1 && d.MipLevels==1 &&
            d.Width==width && d.Height==height && (d.BindFlags&D3D11_BIND_SHADER_RESOURCE) &&
            (d.Format==DXGI_FORMAT_R8G8B8A8_UNORM || d.Format==DXGI_FORMAT_R8G8B8A8_UNORM_SRGB ||
             d.Format==DXGI_FORMAT_B8G8R8A8_UNORM || d.Format==DXGI_FORMAT_B8G8R8A8_UNORM_SRGB ||
             d.Format==DXGI_FORMAT_R16G16B16A16_FLOAT);
    }
public:
    template<class Sets>
    bool attach(const Sets& sets,pvr::DirectLayer& base,const Geometry& startup,CopyFrame& live){
        // Snapshot all external indices before validating them. No arbitrary
        // handles, pointers, dimensions or resource names supplied by clients.
        const CopyFrame f=live;
        if(!f.serial || !f.session || !f.pid || f.consumed ||
           (f.api!=Api::dx12 && f.api!=Api::vulkan) || f.packed>1 ||
           GetTickCount64()-f.tick>90)return false;
        const auto g=applicationGeometry(startup,f.render);
        if(!g.wide.width || !validProjection(f,g.render))return false;
        for(unsigned i=0;i<2;i++){
            if(f.image[i].slot>=slotCount || !f.image[i].ready)return false;
            bool found=false;
            for(const auto& set:sets)if(set.pid==f.pid)
                for(auto h:set.handle)if(h==base.eye[i].hTexture)found=true;
            if(!found || !base.color[i])return false;
            D3D11_TEXTURE2D_DESC d{};
            base.color[i]->GetDesc(&d);
            if(d.Width!=g.wide.width || d.Height!=g.wide.height || d.ArraySize!=1 || d.SampleDesc.Count!=1)
                return false;
        }
        if(bool(f.packed)!=(f.image[0].slot==f.image[1].slot) ||
           (f.packed && f.image[0].ready!=f.image[1].ready))return false;
        if(session!=f.session || pid!=f.pid){
            if(!opener){
                Ptr<ID3D11Device> device;
                base.color[0]->GetDevice(&device);
                if(!init(device.Get()))return false;
            }
            for(auto& image:images)image.Reset();
            ready.Reset();
            read.Reset();
            session=f.session;pid=f.pid;last=0;
            failed=!openFence(producerFence,ready) || !openFence(consumerFence,read);
        }
        if(failed || f.serial<=last)return false;
        const auto width=g.detail.width*(f.packed?2:1);
        for(const auto& eye:f.image)if(!openImage(eye.slot,width,g.detail.height))return false;
        auto completed=ready->GetCompletedValue();
        const auto target=std::max(f.image[0].ready,f.image[1].ready);
        if(completed==UINT64_MAX || (target>completed &&
           (target-completed>slotCount || FAILED(ctx->Wait(ready.Get(),target)))))return false;
        for(unsigned i=0;i<2;i++){
            base.detail[i]=images[f.image[i].slot];
            base.detailX[i]=f.packed?g.detail.width*i:0;
        }
        base.detailWidth=g.detail.width;
        base.detailHeight=g.detail.height;
        applyProjection(f,base);
        last=f.serial;
        live.consumed=1;
        return true;
    }
    bool finish(){
        if(FAILED(ctx->Signal(read.Get(),last)))failed=true;
        ctx->Flush();
        return !failed;
    }
};
}
