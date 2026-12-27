#pragma once
#include "frames.h"
#include <d3d11.h>
#include <wrl/client.h>
#include <openxr/openxr.h>
#include <mutex>

namespace psvrp_quad {
class Bridge {
    Mapping link;
    std::mutex guard;
    uint64_t serial{};
    struct Located {
        XrTime time{};
        uint64_t ns{};
        bool dynamic{};
        pvr1::Crop crop[2]{{1440,1332},{1440,1332}};
        XrFovf fov[4]{};
    } recent[8]{};
    unsigned next=0;
    // xrLocateSpace(COMBINED_EYE) and xrLocateViews can straddle a new EYE1
    // sample. Make the availability decision and projection agree for a frame.
    std::mutex sampleGuard;
    struct Sample { XrTime time; Gaze ray; } samples[8]{};
    unsigned nextSample=0;
    bool warned=false;
    bool reject(const char* why){
        if(!warned)std::fprintf(stderr,"PSVRP quad: %s, using wide views only\n",why);
        warned=true;
        return false;
    }
    static uint64_t handle(ID3D11Texture2D* image) {
        Microsoft::WRL::ComPtr<IDXGIResource> resource;
        HANDLE h{};
        if(!image || FAILED(image->QueryInterface(IID_PPV_ARGS(&resource))) ||
           FAILED(resource->GetSharedHandle(&h)))return 0;
        return reinterpret_cast<uint64_t>(h);
    }
    static pvr1::Crop project(const float* q,const float* d,const XrFovf& f) {
        // Rotate HMD-space gaze by the inverse eye orientation (no IPD translation).
        float x=-q[0],y=-q[1],z=-q[2],w=q[3];
        float a=2*(y*d[2]-z*d[1]),b=2*(z*d[0]-x*d[2]),c=2*(x*d[1]-y*d[0]);
        float dx=d[0]+w*a+y*c-z*b,dy=d[1]+w*b+z*a-x*c,dz=d[2]+w*c+x*b-y*a;
        if(!(dz<-.1f))return {1440,1332};
        const float l=std::tan(f.angleLeft), r=std::tan(f.angleRight);
        const float t=std::tan(f.angleUp), bottom=std::tan(f.angleDown);
        auto crop=[](float uv,float scale){
            if(!std::isfinite(uv)) uv=.5f;
            return 36u*uint32_t(std::round((std::clamp(uv,.125f,.875f)-.125f)*scale/36.f));
        };
        return {crop((dx/-dz-l)/(r-l),3840),crop((t-dy/-dz)/(t-bottom),3552)};
    }
    static XrFovf inset(const XrFovf& f,pvr1::Crop c) {
        const float l=std::tan(f.angleLeft), r=std::tan(f.angleRight);
        const float t=std::tan(f.angleUp), b=std::tan(f.angleDown);
        const float u=c.x/3840.f,v=c.y/3552.f;
        return {std::atan(l+u*(r-l)),std::atan(l+(u+.25f)*(r-l)),
                std::atan(t+v*(b-t)),std::atan(t+(v+.25f)*(b-t))};
    }
public:
    bool open(DWORD id){
        std::lock_guard lock(guard);
        if(link.data)return true;
        if(!id || !link.connect(id,false))return false;
        if(pvr1::Atomic(link.data->signature).load()!=signature || link.data->owner!=id ||
           !dimensions().wide.width){link.close();return false;}
        return true;
    }
    Geometry dimensions() const {
        return link.data ? geometry(link.data->video) : Geometry{};
    }
    Gaze renderingGaze(XrTime time) {
        // The mapping is fixed after instance creation. Space queries need
        // not block on the frame queue or the GPU. Check freshness once per
        // display time, even if the second query crosses the age threshold.
        std::lock_guard lock(sampleGuard);
        if(!time || !link.data || !link.data->video.eyeTracking() ||
           pvr1::Atomic(link.data->signature).load()!=signature)return {};
        for(const auto& entry:samples)if(entry.time==time)return entry.ray;
        auto ray=link.data->gaze.load(uint32_t(GetTickCount64()));
        samples[nextSample++%8]={time,ray};
        return ray;
    }
    void locate(XrTime time,bool dynamic,XrView* views) {
        std::lock_guard lock(guard);
        // Unreal can locate the same display time again for a late pose
        // update. Keep the render projection stable while refreshing poses.
        if (time && dynamic) for (const auto& previous:recent) {
            if (previous.time!=time || !previous.dynamic ||
                std::memcmp(&previous.fov[0],&views[0].fov,sizeof(XrFovf)) ||
                std::memcmp(&previous.fov[1],&views[1].fov,sizeof(XrFovf))) continue;
            for (unsigned i=0;i<2;i++) {
                views[2+i].pose=views[i].pose;
                views[2+i].fov=previous.fov[2+i];
            }
            return;
        }
        auto& info=recent[next++%8];
        info=Located{};
        info.time=time;
        info.dynamic=dynamic;
        const auto ray=dynamic ? renderingGaze(time) : Gaze{};
        info.ns=ray.ns;
        for(unsigned i=0;i<2;i++) {
            info.fov[i]=views[i].fov;
            if(info.ns)info.crop[i]=project(link.data->rotation[i],ray.direction,info.fov[i]);
            views[2+i].pose=views[i].pose;
            views[2+i].fov=info.fov[2+i]=inset(info.fov[i],info.crop[i]);
        }
    }
    void reclaim(ID3D11Texture2D* image){
        std::lock_guard lock(guard);
        const auto h=handle(image);
        if(!h)return;
        Access access(link.data,true);
        if(access)for(auto& f:link.data->frames)if(has(f,h))f={};
    }
    DWORD owner() const {return link.data?link.data->owner:0;}
private:
    bool projection(XrTime time,const XrCompositionLayerProjectionView* views,Frame& frame) {
        Located* match=nullptr;
        for(unsigned i=0;i<8;i++){
            auto& candidate=recent[(next-1-i)%8];
            if(candidate.time!=time || !time) continue;
            bool same=true;
            for(unsigned j=0;j<4;j++) {
                if(std::memcmp(&candidate.fov[j],&views[j].fov,sizeof(XrFovf)))same=false;
            }
            if(same){match=&candidate;break;}
        }
        if(!match)return reject("projection time/FoV mismatch");
        frame.pid=GetCurrentProcessId();
        frame.tick=GetTickCount64();
        frame.serial=++serial;
        frame.gazeNs=match->ns;
        for(int e=0;e<2;++e) {
            if(std::memcmp(&views[e+2].pose,&views[e].pose,sizeof(XrPosef)))return reject("inset pose mismatch");
            frame.crop[e]=match->crop[e];
        }
        return true;
    }
public:
    bool beginCopy(XrTime time,const XrCompositionLayerProjectionView* views,CopyFrame& f) {
        std::lock_guard lock(guard);
        Frame base{};
        if(!f.session || !projection(time,views,base))return false;
        f.pid=base.pid;
        f.tick=base.tick;
        f.serial=base.serial;
        f.gazeNs=base.gazeNs;
        for(unsigned i=0;i<2;i++)f.crop[i]=base.crop[i];
        Access access(link.data,true);
        if(!access || pvr1::Atomic(link.data->signature).load()!=signature)return false;
        auto& current=link.data->copy;
        if(current.serial && GetTickCount64()-current.tick<500)return false;
        current=f;
        return true;
    }
    bool endCopy(CopyFrame& f) {
        Access access(link.data,true);
        if(!access)return false;
        auto& current=link.data->copy;
        if(current.serial!=f.serial || current.pid!=f.pid || current.session!=f.session)return false;
        f.consumed=current.consumed;
        current={};
        return true;
    }
    bool publish(XrTime time,const XrCompositionLayerProjectionView* views,ID3D11Texture2D* const* images) {
        std::lock_guard lock(guard);
        Frame frame{};
        if(!projection(time,views,frame))return false;
        const auto sizes=dimensions();
        const bool strip=views[0].subImage.swapchain==views[1].subImage.swapchain;
        for(int i=0;i<4;i++){
            auto& sub=views[i].subImage;
            const auto& rect=sub.imageRect;
            if(!images[i] || sub.imageArrayIndex || rect.offset.y)return reject("unsupported view layout");
            D3D11_TEXTURE2D_DESC d{};
            images[i]->GetDesc(&d);
            const auto view=i<2?sizes.wide:sizes.detail;
            auto texture=strip?sizes.strip():view;
            if(strip && (sub.swapchain!=views[0].subImage.swapchain || images[i]!=images[0]))
                return reject("expected a single four-view strip");
            if(d.ArraySize!=1 || d.SampleDesc.Count!=1 || d.Width!=texture.width || d.Height!=texture.height ||
               rect.offset.x!=int(strip?sizes.left(i):0) || rect.extent.width!=int(view.width) ||
               rect.extent.height!=int(view.height))return reject("unsupported image bounds");
            frame.handle[i]=handle(images[i]);
            if(!frame.handle[i])return reject("no driver-owned DXGI handle");
        }
        Access access(link.data,true);
        if(!access || pvr1::Atomic(link.data->signature).load()!=signature)return false;
        link.data->frames[serial%8]=frame;
        return true;
    }
};
}
