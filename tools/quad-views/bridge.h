#pragma once
#include "frames.h"
#include "read_fence.h"
#include <d3d11.h>
#include <wrl/client.h>
#include <openxr/openxr.h>
#include <mutex>

namespace psvrp_quad {
class Bridge {
    Mapping link;
    Geometry sizes{};
    ReadWait reads;
    uint64_t fence{};
    std::mutex guard;
    uint64_t serial{};
    struct Located {
        XrTime time{};
        uint64_t ns{};
        bool dynamic{};
        pvr1::Crop crop[2]{{1440,1332},{1440,1332}};
        Region region[2]{};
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
    static Region project(const float* q,const float* d,const XrFovf& f,uint32_t render) {
        // Rotate HMD-space gaze by the inverse eye orientation (no IPD translation).
        float x=-q[0],y=-q[1],z=-q[2],w=q[3];
        float a=2*(y*d[2]-z*d[1]),b=2*(z*d[0]-x*d[2]),c=2*(x*d[1]-y*d[0]);
        float dx=d[0]+w*a+y*c-z*b,dy=d[1]+w*b+z*a-x*c,dz=d[2]+w*c+x*b-y*a;
        if(!(dz<-.1f))return {};
        const float l=std::tan(f.angleLeft), r=std::tan(f.angleRight);
        const float t=std::tan(f.angleUp), bottom=std::tan(f.angleDown);
        const float u=(dx/-dz-l)/(r-l),v=(t-dy/-dz)/(t-bottom);
        if(!std::isfinite(u) || !std::isfinite(v))return {};
        return regionAt(u,v,render);
    }
    static pvr1::Crop legacyCrop(const Region& region) {
        auto crop=[](float uv,float scale){
            return 36u*uint32_t(std::round((std::clamp(uv,.125f,.875f)-.125f)*scale/36.f));
        };
        return {crop(region.u,3840),crop(region.v,3552)};
    }
    static XrFovf inset(const XrFovf& f,const Region& c) {
        const float l=std::tan(f.angleLeft), r=std::tan(f.angleRight);
        const float t=std::tan(f.angleUp), b=std::tan(f.angleDown);
        return {std::atan(l+c.x*(r-l)),std::atan(l+(c.x+c.width)*(r-l)),
                std::atan(t+c.y*(b-t)),std::atan(t+(c.y+c.height)*(b-t))};
    }
public:
    bool open(DWORD id){
        std::lock_guard lock(guard);
        if(link.data)return true;
        if(!id || !link.connect(id,false))return false;
        if(pvr1::Atomic(link.data->signature).load()!=signature || link.data->owner!=id){
            link.close();
            return false;
        }
        // View sizes may be queried before xrCreateSession. Pin the grid at
        // instance creation so enumeration, locate and submission always agree.
        const auto side=pvr1::Atomic(link.data->activeRender).load(std::memory_order_acquire);
        sizes=applicationGeometry(geometry(link.data->video),side);
        if(!sizes.wide.width){link.close();return false;}
        return true;
    }
    Geometry dimensions() const {return sizes;}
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
        const auto render=dimensions().render;
        if(info.ns){
            for(unsigned i=0;i<2;++i) {
                info.region[i]=project(link.data->rotation[i],ray.direction,views[i].fov,render);
                if(!info.region[i].width)info.ns=0;
            }
        }
        for(unsigned i=0;i<2;i++) {
            info.fov[i]=views[i].fov;
            auto& region=info.region[i];
            if(!render) {
                if(info.ns)info.crop[i]=legacyCrop(region);
                region={info.crop[i].x/3840.f,info.crop[i].y/3552.f,.25f,.25f};
            } else if(!info.ns) {
                // Head-forward generally does not pass through the centre
                // of either asymmetric/canted eye's projection.
                constexpr float forward[]={0,0,-1};
                region=project(link.data->rotation[i],forward,info.fov[i],render);
                if(!region.width)region=regionAt(.5f,.5f,render);
            }
            views[2+i].pose=views[i].pose;
            views[2+i].fov=info.fov[2+i]=inset(info.fov[i],region);
        }
    }
    void prepareRead(ID3D11Device* device) {
        std::lock_guard lock(guard);
        if(device && link.data)fence=reads.open(device,owner(),link.data->fence);
    }
    bool reclaim(ID3D11Texture2D* image){
        std::lock_guard lock(guard);
        const auto h=handle(image);
        if(!h)return true;
        uint64_t target=0;
        {
            Access access(link.data,true,true);
            if(!access)return false;
            for(auto& f:link.data->frames)if(f.pid==GetCurrentProcessId() && has(f,h)){
                target=std::max(target,f.read);
                f={};
            }
        }
        // A repeated presentation may have issued another read of any of
        // these images. Retire all references, then wait outside the queue.
        if(reads.wait(target))return true;
        pvr1::Atomic(link.data->aborted).store(1);
        return false;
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
        frame.render=sizes.render;
        frame.tick=GetTickCount64();
        frame.serial=++serial;
        frame.gazeNs=match->ns;
        for(int e=0;e<2;++e) {
            if(std::memcmp(&views[e+2].pose,&views[e].pose,sizeof(XrPosef)))return reject("inset pose mismatch");
            frame.crop[e]=match->crop[e];
            frame.region[e]=match->region[e];
        }
        return true;
    }
public:
    bool beginCopy(XrTime time,const XrCompositionLayerProjectionView* views,CopyFrame& f) {
        std::lock_guard lock(guard);
        Frame base{};
        if(!f.session || !projection(time,views,base))return false;
        f.pid=base.pid;
        f.render=base.render;
        f.tick=base.tick;
        f.serial=base.serial;
        f.gazeNs=base.gazeNs;
        for(unsigned i=0;i<2;i++) {
            f.crop[i]=base.crop[i];
            f.region[i]=base.region[i];
        }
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
        frame.fence=fence;
        const auto done=reads.completed();
        Access access(link.data,true);
        if(!access || pvr1::Atomic(link.data->signature).load()!=signature)return false;
        // Never evict the only reuse barrier for an in-flight texture.
        Frame* slot=nullptr;
        for(auto& previous:link.data->frames) {
            if(previous.read && (previous.fence!=fence || previous.read>done))continue;
            if(!slot || !previous.serial || previous.tick<slot->tick)slot=&previous;
            if(!previous.serial)break;
        }
        if(!slot)return false;
        *slot=frame;
        return true;
    }
};
}
