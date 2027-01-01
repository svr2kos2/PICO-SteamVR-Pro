#pragma once

#include "lab.h"
#include "direct_pose.h"
#include "direct_composite.h"
#include "direct_video.h"
#include "quad_driver.h"
#ifdef PSVRP_TEXTURE_PROBE
#include "texture_probe/allocations.h"
#include "texture_probe/timing_driver.h"
#endif
#include <array>
#include <functional>

namespace pvr {

// SteamVR switches the scene back to the compositor on leaving a game.
// Resolve only on a scene change or swap-set allocation, never in Present.
inline bool compositorProcess(uint32_t pid) {
    if (!pid) return false;
    HANDLE process=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,FALSE,pid);
    if (!process) return false;
    wchar_t path[1024];
    DWORD size=DWORD(std::size(path));
    const bool read=QueryFullProcessImageNameW(process,0,path,&size)!=FALSE;
    CloseHandle(process);
    if (!read) return false;
    const auto* slash=wcsrchr(path,L'\\');
    return !_wcsicmp(slash?slash+1:path,L"vrcompositor.exe");
}

// A single horizontally packed application atlas must fit at full render size.
static_assert(2*pvr1::max_render_width <= D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION);
static_assert(pvr1::max_render_height <= D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION);

// All texture references, bounds and transforms are snapshotted by SubmitLayer.
// No pose queries or timing-based pose selection are performed by Present.
class DirectDisplay final : public vr::IVRDriverDirectModeComponent {
    using Handle = vr::SharedTextureHandle_t;
    using Texture = ComPtr<ID3D11Texture2D>;
    struct Set {
        uint32_t pid;
        Handle handle[3]{};
        Texture image[3];
        bool system=false;
    };
    std::mutex mutex;
    std::vector<Set> sets;
    std::vector<DirectLayer> layers;
    psvrp_quad::Receiver quad;
#ifdef PSVRP_TEXTURE_PROBE
    texture_probe::timing::Observer observer;
    const bool timing=texture_probe::timing::enabled();
#endif
    bool rejected=false, matched=false;
    pvr1::Layout *channel=nullptr;
    DirectVideo video;
    std::unique_ptr<DirectComposite> composite;
    PublishedPose source{};
    DirectPoseOrder poseOrder;
    unsigned regressed=0;
    Handle syncHandle=0;
    ComPtr<IDXGIKeyedMutex> syncKey;
    uint64_t nextTick=0, reportAt=0;
    unsigned count=0, matches=0, raw=0, invalid=0, dropped=0, stacked=0;
    unsigned systemFrames=0, protectedFrames=0;
    std::atomic<bool> game{}, dashboard{}, presented{};
    uint64_t sourcePulse{}, sourceId{};
    unsigned repeats{}, jumps{}, pulseRepeats{}, pulseJumps{};
    Clock clock;
    const std::function<void(uint64_t)> onPulse;
    std::atomic<bool> sampleOnPresent{};

    void report(const char *reason,HRESULT hr) {
        if (GetTickCount64()<reportAt) return;
        reportAt=GetTickCount64()+3000;
        char line[144];
        sprintf_s(line,"psvrp_pro: Direct Mode %s (0x%08lx)",reason,static_cast<unsigned long>(hr));
        vr::VRDriverLog()->Log(line);
    }
    Texture find(Handle h,bool& system) const {
        if (h) for (auto &s:sets)
            for (int i=0;i<3;++i) if (s.handle[i]==h) {
                system &= s.system;
                return s.image[i];
            }
        return {};
    }
    HRESULT acquire(Handle sync) {
        if (!sync) return S_OK;
        if (!syncKey || syncHandle!=sync) {
            syncKey.Reset();
            Texture resource;
            HRESULT hr=video.graphicsDevice()->OpenSharedResource(reinterpret_cast<HANDLE>(sync),IID_PPV_ARGS(&resource));
            if (FAILED(hr)) return hr;
            hr=resource.As(&syncKey);
            if (FAILED(hr)) return hr;
            syncHandle=sync;
        }
        return syncKey->AcquireSync(0,10);
    }
    void resetLayers() {
        layers.clear();
        source={};
        matched=rejected=false;
    }
    void send(const std::unique_lock<std::mutex>& context) {
        if (rejected || layers.empty()) { ++invalid; return; }
        if (!video.accepts(source)) {
            ++dropped;
            return;
        }
        if (poseOrder.regresses(source)) {
            ++dropped;
            if (++regressed==1) {
                char line[180];
                sprintf_s(line,"psvrp_pro: Direct Mode dropped older source pose id=%llu previous=%llu epoch=%llu",
                          source.id,poseOrder.lastId(),source.epoch);
                vr::VRDriverLog()->Log(line);
            }
            return;
        }
        lab::update(pvr1::Atomic(channel->lab_control).load(std::memory_order_acquire));
        // Rate limiting controls only which complete submissions are encoded.
        const auto tick=clock.count();
        if (channel->header.fps==45 && tick<nextTick) return;
        if (layers.size()>1) ++stacked;
        if (matched) ++matches; else ++raw;
        psvrp_quad::Access access(quad.queue());
        bool attached=access && quad.attach(sets,layers.front());
        // A single game texture often has opaque alpha everywhere. Only
        // SteamVR's own idle/dashboard submission may supply first-layer UI.
        auto& base=layers.front();
        base.systemOnly=layers.size()==1 && !attached && standaloneSystem(base.systemOnly);
        if (base.systemOnly) ++systemFrames;
        if ((base.systemOnly || layers.size()>1) && pvr1::Atomic(channel->overlay_band).load()==1)
            ++protectedFrames;
        const HRESULT hr=video.enqueueLocked(context,source,*composite,layers);
        if(attached)quad.waitForDraw(video.graphicsDevice());
        if (hr==S_OK) {
            if (sourcePulse && source.pulse) {
                repeats += source.id==sourceId;
                jumps += source.id>sourceId+1;
                pulseRepeats += source.pulse==sourcePulse;
                pulseJumps += source.pulse>sourcePulse+1;
            }
            sourcePulse=source.pulse;
            sourceId=source.id;
            poseOrder.enqueued(source);
            nextTick=tick+2;
        } else {
            ++dropped;
            if (FAILED(hr)) report("composition/encode failed",hr);
        }
    }

public:
    bool standaloneSystem(bool compositorOwned) const {
        return compositorOwned && (!game.load() || dashboard.load());
    }
    void sceneChanged(uint32_t pid) { game=pid && !compositorProcess(pid); }
    void dashboardChanged(bool visible) { dashboard=visible; }
    bool hasPresented() const { return presented.load(std::memory_order_relaxed); }
    explicit DirectDisplay(std::function<void(uint64_t)> tick={}):onPulse(std::move(tick)) {}
    DirectPoseHistory history;
    uint64_t refreshTick() const { return clock.count(); }
    uint32_t currentRenderSide() const noexcept { return video.currentRenderSide(); }
    // Present snapshots gaze and maps all layers for both eyes under this lock.
    void selectProjection(const StereoProjection& next) {
        std::lock_guard guard(mutex);
        if (composite) composite->selectProjection(next);
    }
    // Headset::publisher serializes samples with start/stop. Never wait
    // here for Present or a GPU query just to update the current ray.
    void publishQuadGaze(const HeadGaze& ray) noexcept {
        if (auto* q=quad.queue())
            q->gaze.store({ray.ns,ray.tick,{ray.x,ray.y,ray.z}});
    }
    HRESULT start(pvr1::Layout &c, const StereoProjection &optics,float tanHalf,
                  vr::PropertyContainerHandle_t props,std::function<PublishedPose()> read) {
        std::lock_guard<std::mutex> guard(mutex);
        HRESULT hr=video.start(c,std::move(read));
        if (FAILED(hr)) return hr;
        auto *dev=video.graphicsDevice();
        ComPtr<IDXGIDevice> dx;
        ComPtr<IDXGIAdapter> adapter;
        DXGI_ADAPTER_DESC desc{};
        if (FAILED(hr=dev->QueryInterface(IID_PPV_ARGS(&dx))) ||
            FAILED(hr=dx->GetAdapter(&adapter)) || FAILED(hr=adapter->GetDesc(&desc))) return hr;
        uint64_t luid;
        memcpy(&luid,&desc.AdapterLuid,sizeof(luid));
        auto *v=vr::VRProperties();
        v->SetUint64Property(props,vr::Prop_GraphicsAdapterLuid_Uint64,luid);
        v->SetBoolProperty(props,vr::Prop_HasDriverDirectModeComponent_Bool,true);
        v->SetBoolProperty(props,vr::Prop_DriverDirectModeSendsVsyncEvents_Bool,false);
        v->SetBoolProperty(props,vr::Prop_ForceSystemLayerUseAppPoses_Bool,true);
        composite=std::make_unique<DirectComposite>();
        const auto& config=pvr1::video_config(c);
        bool enableQuad=psvrp_quad::requested(config);
        hr=composite->init(dev,optics,tanHalf,config,enableQuad);
        if (FAILED(hr) && enableQuad) {
            report("quad shader init failed, retrying stereo",hr);
            enableQuad=false;
            hr=composite->init(dev,optics,tanHalf,config);
        }
        if (FAILED(hr)) {
            report("shader init failed",hr);
            return hr;
        }
        if (enableQuad) {
            quad.start(dev,config,optics,props);
            if (auto* q=quad.queue(); q && config.aadt()) video.shareRenderSide(q->activeRender);
        }
        poseOrder={};
        regressed=0;
        channel=&c;
        sampleOnPresent.store(config.aadt() && bool(onPulse));
        vr::VRDriverLog()->Log("psvrp_pro: Direct Mode activated");
        return S_OK;
    }
    void stop() {
        std::lock_guard<std::mutex> guard(mutex);
        sampleOnPresent.store(false);
        presented=false;
        resetLayers();
        sets.clear();
        channel=nullptr;
        syncKey.Reset();
        lab::update(0);
        syncHandle=nextTick=0;
        composite.reset();
        video.stop();
        quad.stop(); // Release the shared render size only after the worker has joined.
        history.clear();
        poseOrder={};
        count=matches=raw=invalid=dropped=stacked=regressed=0;
        systemFrames=protectedFrames=0;
        game=false;
        dashboard=false;
    }
    void CreateSwapTextureSet(uint32_t pid,const SwapTextureSetDesc_t *in,SwapTextureSet_t *out) override {
        if (!out) return;
        *out={};
        std::lock_guard<std::mutex> guard(mutex);
        if (!channel || !in || !in->nWidth || !in->nHeight) return;
        if (in->nWidth>D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION ||
            in->nHeight>D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION) {
            report("swap dimensions exceed D3D11 limit",E_INVALIDARG);
            return;
        }
        Set set{pid};
        set.system=compositorProcess(pid);
        D3D11_TEXTURE2D_DESC d{};
        d.Width=in->nWidth; d.Height=in->nHeight;
        d.Format=DXGI_FORMAT(in->nFormat);
        d.MipLevels=d.ArraySize=1;
        d.SampleDesc.Count=std::max(1u,in->nSampleCount);
        d.BindFlags=D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        quad.configure(d);
        d.MiscFlags=D3D11_RESOURCE_MISC_SHARED;
        for (int i=0;i<3;++i) {
            ComPtr<IDXGIResource> dx;
            HANDLE h{};
            HRESULT hr=video.graphicsDevice()->CreateTexture2D(&d,nullptr,&set.image[i]);
            if (FAILED(hr) || FAILED(hr=set.image[i].As(&dx)) || FAILED(hr=dx->GetSharedHandle(&h))) {
                report("swap allocation failed",hr);
                return;
            }
            set.handle[i]=reinterpret_cast<Handle>(h);
        }
        std::copy_n(set.handle,3,out->rSharedTextureHandles);
#ifdef PSVRP_TEXTURE_PROBE
        texture_probe::publish(pid,video.graphicsDevice(),d,set.handle);
#endif
        sets.push_back(std::move(set));
        char line[128];
        sprintf_s(line,"psvrp_pro: swap %ux%u format=%u samples=%u pid=%u system=%u",d.Width,d.Height,
                  unsigned(d.Format),d.SampleDesc.Count,pid,unsigned(sets.back().system));
        vr::VRDriverLog()->Log(line);
    }
    void DestroySwapTextureSet(Handle h) override {
        std::lock_guard<std::mutex> guard(mutex);
        sets.erase(std::remove_if(sets.begin(),sets.end(),[&](const Set &s){
            return std::find(s.handle,s.handle+3,h)!=s.handle+3;
        }),sets.end());
    }
    void DestroyAllSwapTextureSets(uint32_t pid) override {
        std::lock_guard<std::mutex> guard(mutex);
        sets.erase(std::remove_if(sets.begin(),sets.end(),[&](const Set &s){return s.pid==pid;}),sets.end());
    }
    void GetNextSwapTextureSetIndex(Handle[2],uint32_t (*idx)[2]) override {
        if (idx) for (auto &i:*idx) i=(i+1)%3;
    }
    void SubmitLayer(const SubmitLayerPerEye_t (&eyes)[2]) override {
        std::lock_guard<std::mutex> guard(mutex);
        if (!channel || rejected) return;
        if (layers.size()>=16) { rejected=true; return; }
        DirectLayer layer{};
        layer.systemOnly=layers.empty();
        for (int e=0;e<2;++e) {
            layer.eye[e]=eyes[e];
            layer.color[e]=find(eyes[e].hTexture,layer.systemOnly);
            if (!layer.color[e]) { rejected=true; report("missing layer texture",E_HANDLE); return; }
        }
        if (layers.empty()) {
            const auto &matrix=eyes[0].mHmdPose;
            matched=history.match(matrix,source);
            if (!matched) {
                // Runtime prediction can rotate the camera independently. Keep
                // the submitted transform and use the most recent published
                // sample as its time reference, never an invalid pose ID.
                source=video.latest();
                if (!poseFromMatrix(matrix,source)) {
                    rejected=true;
                    report("invalid layer pose",E_INVALIDARG);
                    return;
                }
            }
        }
        layers.push_back(std::move(layer));
    }
    void Present(Handle sync) override {
        std::lock_guard<std::mutex> guard(mutex);
        if (!channel) return;
        // Keyed mutex operations also touch the immediate context. Serialize
        // the entire handoff with NVENC, including ReleaseSync.
        auto context=video.lockContext();
        auto hr=acquire(sync);
        if (hr==S_OK) {
#ifdef PSVRP_TEXTURE_PROBE
            if (timing && !layers.empty() && !rejected) {
                auto& base=layers.front();
                for (const auto& set:sets)
                    if (std::find(set.handle,set.handle+3,base.eye[0].hTexture)!=set.handle+3) {
                        observer.observe(video.graphicsDevice(),set.pid,base.color[0].Get(),base.color[1].Get());
                        break;
                    }
            }
#endif
            send(context);
            if (sync && FAILED(hr=syncKey->ReleaseSync(0))) report("release failed",hr);
        } else {
            ++dropped;
            report("acquire failed",hr);
        }
        context.unlock();
        resetLayers();
        if (++count==1 || count%450==0) {
            char line[220];
            sprintf_s(line,"psvrp_pro: Direct Mode frames=%u matched=%u matrix=%u invalid=%u dropped=%u multilayer=%u regressed=%u system=%u protected=%u",
                      count,matches,raw,invalid,dropped,stacked,regressed,systemFrames,protectedFrames);
            vr::VRDriverLog()->Log(line);
            if (pvr1::video_config(*channel).aadt()) {
                sprintf_s(line,"psvrp_pro: Source poses frames=%u same=%u jump=%u pulseSame=%u pulseJump=%u",
                          count,repeats,jumps,pulseRepeats,pulseJumps);
                vr::VRDriverLog()->Log(line);
            }
        }
    }
    void PostPresent(const Throttling_t*) override {
        presented.store(true,std::memory_order_relaxed);
        const auto target=clock.count()+1;
        if (sampleOnPresent.load()) {
            // Publish in time for the next application pose query. Keep
            // the same scan deadline and reserve its one-based pulse ID.
            clock.until(target,0.001);
            onPulse(target+1);
        }
        clock.until(target);
    }
};
} // namespace pvr
