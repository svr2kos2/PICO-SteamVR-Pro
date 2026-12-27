#pragma once
#include "frames.h"
#include <openvr_driver.h>
#include <d3d11.h>
#include <wrl/client.h>
#include "copy_receiver.h"

namespace psvrp_quad {
// The lab binary predates the session switch and retains its explicit opt-in
// through the separate lab build. Only a literal "1" enables the normal DLL.
inline bool requested(const pvr1::VideoConfig& cfg) noexcept {
    if (!geometry(cfg).wide.width) return false;
#ifdef PSVRP_QUAD_LAB
    return true;
#else
    wchar_t value[2]{};
    return GetEnvironmentVariableW(L"PSVRP_QUAD_VIEWS",value,2)==1 && value[0]==L'1';
#endif
}

class Receiver {
    Mapping link;
    Microsoft::WRL::ComPtr<ID3D11Query> completed;
    unsigned hits{},misses{};
    bool xrSets{};
    Geometry sizes{};
    CopyReceiver copies;
    bool copied{};
public:
    Queue* queue() const {return xrSets?link.data:nullptr;}
    void start(ID3D11Device* device,const pvr1::VideoConfig& cfg,const pvr::StereoProjection& optics,
               vr::PropertyContainerHandle_t props) {
        sizes=geometry(cfg);
        if (!sizes.wide.width) return;
        D3D11_QUERY_DESC info{D3D11_QUERY_EVENT,0};
        if(FAILED(device->CreateQuery(&info,&completed))){
            vr::VRDriverLog()->Log("PSVRP quad: no GPU completion query, retaining stereo");
            return;
        }
        const DWORD pid=GetCurrentProcessId();
        if(!link.connect(pid,true)){
            vr::VRDriverLog()->Log("PSVRP quad: queue unavailable, retaining stereo");
            return;
        }
        auto& q=*link.data;
        q.owner=pid;
        q.video=cfg;
        for(int e=0;e<2;e++){
            auto& r=optics.eyes[e];
            q.rotation[e][0]=r.x;q.rotation[e][1]=r.y;
            q.rotation[e][2]=r.z;q.rotation[e][3]=r.w;
        }
        // Discovery-only runs can leave image allocation to the runtime
        // while the API layer reports what the application selected.
#ifdef PSVRP_QUAD_LAB
        const bool observe=GetEnvironmentVariableW(L"PSVRP_QUAD_OBSERVE",nullptr,0)!=0;
#else
        constexpr bool observe=false;
#endif
        if(!observe && vr::VRProperties()->SetBoolProperty(props,vr::Prop_SupportsXrTextureSets_Bool,true)!=vr::TrackedProp_Success){
            link.close();
            vr::VRDriverLog()->Log("PSVRP quad: texture sets rejected, retaining stereo");
            return;
        }
        xrSets=!observe;
        pvr1::Atomic(q.signature).store(signature);
        hits=misses=0;
        vr::VRDriverLog()->Log(observe?"PSVRP quad: observing application views":"PSVRP quad: D3D11 texture sets enabled");
    }
    void stop(){
        if(link.data)pvr1::Atomic(link.data->signature).store(0);
        link.close();
        xrSets=false;
        completed.Reset();
        copies={};
    }
    // SteamVR's 2.19.7 D3D11 XR path supplied 9 here even for sampleCount=1.
    // Advertising texture sets hands us *all* XR swapchains, including
    // ordinary stereo and independently sized depth buffers. Only the inset
    // lookup below is constrained to the negotiated four-view dimensions.
    void configure(D3D11_TEXTURE2D_DESC& d) const {
        if(!xrSets || (d.SampleDesc.Count!=9 && d.SampleDesc.Count!=1))return;
        switch (d.Format) {
        case DXGI_FORMAT_R16_TYPELESS:
        case DXGI_FORMAT_R24G8_TYPELESS:
        case DXGI_FORMAT_R32_TYPELESS:
        case DXGI_FORMAT_R32G8X24_TYPELESS:
            d.BindFlags=D3D11_BIND_DEPTH_STENCIL | D3D11_BIND_SHADER_RESOURCE;
            break;
        case DXGI_FORMAT_D16_UNORM:
        case DXGI_FORMAT_D24_UNORM_S8_UINT:
        case DXGI_FORMAT_D32_FLOAT:
        case DXGI_FORMAT_D32_FLOAT_S8X24_UINT:
            d.BindFlags=D3D11_BIND_DEPTH_STENCIL;
            break;
        case DXGI_FORMAT_R8G8B8A8_TYPELESS:
        case DXGI_FORMAT_B8G8R8A8_TYPELESS:
        case DXGI_FORMAT_B8G8R8X8_TYPELESS:
        case DXGI_FORMAT_R10G10B10A2_TYPELESS:
        case DXGI_FORMAT_R16G16B16A16_TYPELESS:
        case DXGI_FORMAT_R32G32B32A32_TYPELESS:
            break;
        default:
            return; // Do not reinterpret other formats or real MSAA counts.
        }
        d.SampleDesc.Count=1;
    }
    template<class Sets>
    bool attach(const Sets& sets,pvr::DirectLayer& base) {
        auto& fwd=link.data->copy;
        copied=copies.attach(sets,base,sizes,fwd);
        if(copied){
            if(++hits==1 || hits%120==0){
                char text[176];
                sprintf_s(text,"PSVRP quad: attached=%u api=%s serial=%llu packed=%u origin=%u,%u pid=%u",
                          hits,fwd.api==Api::dx12?"D3D12":"Vulkan",fwd.serial,fwd.packed,
                          fwd.crop[0].x,fwd.crop[0].y,fwd.pid);
                vr::VRDriverLog()->Log(text);
            }
            return true;
        }
        const auto h0=base.eye[0].hTexture,h1=base.eye[1].hTexture;
        const Frame* match=nullptr;
        const auto now=GetTickCount64();
        for(const auto& f:link.data->frames){
            if(!f.serial || now-f.tick>90 || f.handle[0]!=h0 || f.handle[1]!=h1)continue;
            if(!match || f.serial>match->serial)match=&f;
        }
        if(!match)return false;
        const auto& f=*match;
        if(!f.pid || !f.crop[0].valid() || !f.crop[1].valid() || f.gazeNs>INT64_MAX)return false;
        const auto& geometryNow=sizes;
        const bool strip=f.handle[0]==f.handle[1];
        if(strip && (f.handle[2]!=h0 || f.handle[3]!=h0))return false;
        for(int i=0;i<4;i++){
            bool found=false;
            for(const auto& set:sets)if(set.pid==f.pid){
                for(int j=0;j<3;j++)if(set.handle[j]==f.handle[i]){
                    D3D11_TEXTURE2D_DESC d{};
                    set.image[j]->GetDesc(&d);
                    auto size=strip?geometryNow.strip():(i<2?geometryNow.wide:geometryNow.detail);
                    if(d.Width!=size.width || d.Height!=size.height || d.ArraySize!=1 ||
                        d.SampleDesc.Count!=1 || d.Format!=DXGI_FORMAT_R8G8B8A8_TYPELESS)return false;
                    if(i>=2)base.detail[i-2]=set.image[j];
                    found=true;
                }
            }
            if(!found){
                if(!misses++)vr::VRDriverLog()->Log("PSVRP quad: swap set PID or handle mismatch");
                return false;
            }
        }
        base.detailWidth=geometryNow.detail.width;
        base.detailHeight=geometryNow.detail.height;
        if(strip)for(int e=0;e<2;++e)base.detailX[e]=geometryNow.left(2+e);
        base.frameFocus={{f.crop[0],f.crop[1]},f.gazeNs};
        base.quad=true;
        if(++hits==1 || hits%60==0){
            char text[160];
            sprintf_s(text,"PSVRP quad: attached=%u serial=%llu age=%llums origin=%u,%u pid=%u",hits,
                      static_cast<unsigned long long>(f.serial),now-f.tick,f.crop[0].x,f.crop[0].y,f.pid);
            vr::VRDriverLog()->Log(text);
        }
        return true;
    }
    void waitForDraw(ID3D11Device* device) {
        if(copied){
            if(!copies.finish())pvr1::Atomic(link.data->aborted).store(1);
            return;
        }
        // The runtime only sees the two wide views. Hold the image reuse
        // gate until the GPU has sampled the insets as well.
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> ctx;
        device->GetImmediateContext(&ctx);
        ctx->End(completed.Get());
        ctx->Flush();
        const auto start=GetTickCount64();
        HRESULT hr;
        while((hr=ctx->GetData(completed.Get(),nullptr,0,D3D11_ASYNC_GETDATA_DONOTFLUSH))==S_FALSE &&
              GetTickCount64()-start<30)SwitchToThread();
        if(hr!=S_OK){
            pvr1::Atomic(link.data->aborted).store(1);
            vr::VRDriverLog()->Log("PSVRP quad: disabled after GPU completion failure");
        }
    }
};
}
