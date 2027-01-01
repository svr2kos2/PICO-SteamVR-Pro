#pragma once

#include "direct_display.h"
#include "hand_input.h"
#include "laser_focus.h"
#include "psvrp_alignment.h"
#include "psvrp_fusion.h"
#include "controllers/registry.h"
#include <bit>
#include <cmath>
#include <cstdio>

namespace pvr {
using namespace vr;

inline DriverPose_t tracked(const Pose &p) {
    DriverPose_t pose{};
    pose.qWorldFromDriverRotation.w = pose.qDriverFromHeadRotation.w = 1;
    pose.deviceIsConnected = true;
    pose.poseIsValid = fresh(p, GetTickCount64());
    pose.result = pose.poseIsValid ? TrackingResult_Running_OK : TrackingResult_Running_OutOfRange;
    pose.qRotation.w = 1;
    if (pose.poseIsValid) {
        for (int i = 0; i < 3; ++i) pose.vecPosition[i] = p.xyz[i];
        pose.qRotation = { p.xyzw[3], p.xyzw[0], p.xyzw[1], p.xyzw[2] };
    }
    // These poses already include prediction. Deliberately do not extrapolate again.
    return pose;
}

class Device : public ITrackedDeviceServerDriver {
public:
    void EnterStandby() override {}
    void DebugRequest(const char *, char *dst, uint32_t n) override {
        if (dst && n) *dst = '\0';
    }
};

class Headset final : public Device, public IVRDisplayComponent {
    friend struct HeadsetFixture; // Offline OpenVR tests activate inputs without a graphics device.
public:
    float beamScale=0;
    explicit Headset(std::function<void()> handsTick={}):publishHands(std::move(handsTick)) {}
private:
    uint32_t index = k_unTrackedDeviceIndexInvalid;
    std::mutex publisher;
    psvrp::alignment::Writer alignment;
    std::mutex mutex;
    PublishedPose submitted{};
    uint64_t firstId{};
    uint64_t lastPulse=0, epoch=0;
    unsigned reads{}, publications{}, repeated{}, skipped{}, missedPulse{};
    pvr1::Layout *channel=nullptr;
    // Both profiles are immutable after prepare(). SteamVR may ask for a
    // frustum while handling a notification, so GetProjectionRaw never locks.
    StereoProjection optics;
    std::optional<StereoProjection> calibrated;
    enum ProjectionMode : uint32_t { Native=1, Calibrated=2, Unavailable=3 };
    std::atomic<ProjectionMode> projectionMode{Native};
    pvr1::VideoConfig video=pvr1::default_video;
    uint32_t notifiedRender=0;
    uint64_t nextScaleRead=0;
    const std::function<void()> publishHands;
    DirectDisplay direct{[this](uint64_t pulse) {
        update(pulse);
        if (publishHands) publishHands();
    }};
    uint64_t lastPresent{};
    bool lastWasRepeat{};
    PosePair pair;
    uint64_t frequency{};
    unsigned carried{}, unavailable{}, late{};
    VRInputComponentHandle_t eyeHandle=k_ulInvalidInputComponentHandle;
    VRInputComponentHandle_t proximity=k_ulInvalidInputComponentHandle;
    std::optional<bool> presentLast;
    bool eyeError=false;
    HeadsetRoutes routes;

    void startEyes(PropertyContainerHandle_t props) {
        eyeHandle=k_ulInvalidInputComponentHandle;
        eyeError=false;
        if (!video.openVrGaze()) return;
        auto* input=VRDriverInput();
        if (!input) {
            VRDriverLog()->Log("psvrp_pro: eye tracking unavailable, missing driver input");
            return;
        }
        auto* properties=VRProperties();
        if (properties->SetBoolProperty(props,Prop_SupportsXrEyeGazeInteraction_Bool,true)!=TrackedProp_Success) {
            VRDriverLog()->Log("psvrp_pro: eye tracking property unavailable");
            return;
        }
        const auto err=input->CreateEyeTrackingComponent(props,"/eyetracking",&eyeHandle);
        if (err!=VRInputError_None || !eyeHandle) {
            eyeHandle=k_ulInvalidInputComponentHandle;
            properties->SetBoolProperty(props,Prop_SupportsXrEyeGazeInteraction_Bool,false);
            char message[96];
            sprintf_s(message,"psvrp_pro: CreateEyeTrackingComponent failed (%d)",int(err));
            VRDriverLog()->Log(message);
            return;
        }
        VRDriverLog()->Log("psvrp_pro: HMD /eyetracking ready");
    }

    void publishEyes(const Pose& head,uint32_t now) {
        if (!video.eyeTracking()) return;
        const auto ray=head.tick ? headGaze(channel->header,head,now) : HeadGaze{};
        direct.publishQuadGaze(ray);
        if (!eyeHandle) return;
        VREyeTrackingData_t data{};
        data.bActive=data.bValid=data.bTracked=ray.ns!=0;
        // EYE1 has a combined direction only. Its origin is the HMD centre.
        // Do not report blink, eyelid or vergence measurements.
        data.vGazeTarget={{ray.x,ray.y,ray.z}};
        const auto err=VRDriverInput()->UpdateEyeTrackingComponent(eyeHandle,&data,0.);
        if (err!=VRInputError_None && !eyeError) {
            char message[96];
            sprintf_s(message,"psvrp_pro: UpdateEyeTrackingComponent failed (%d)",int(err));
            VRDriverLog()->Log(message);
        }
        eyeError=err!=VRInputError_None;
    }

    PublishedPose latest() {
        std::lock_guard lock(mutex);
        return submitted;
    }

    void store(const PublishedPose &pose) {
        std::lock_guard lock(mutex);
        if (pose.epoch!=submitted.epoch) firstId=pose.id;
        submitted=pose;
    }

    void startInputs(PropertyContainerHandle_t props) {
        // The HMD profile declares /proximity even without hand tracking.
        routes.activate(props);
        startEyes(props);
        auto* input=VRDriverInput();
        if (input && input->CreateBooleanComponent(props,"/proximity",&proximity)==VRInputError_None && proximity) {
            VRProperties()->SetBoolProperty(props,Prop_ContainsProximitySensor_Bool,true);
        } else {
            proximity=k_ulInvalidInputComponentHandle;
            VRDriverLog()->Log("psvrp_pro: HMD /proximity unavailable");
        }
    }

    ProjectionMode requestedProjection() const {
        const auto value=pvr1::Atomic(channel->projection_request).load(std::memory_order_acquire);
        if (!value) return Native;
        return value==1 && calibrated ? Calibrated : Unavailable;
    }
    const StereoProjection& renderProjection() const {
        return projectionMode.load()==Calibrated ? *calibrated : optics;
    }
    void publishProjection(uint32_t id,bool changed) {
        const auto& render=renderProjection();
        auto* host=VRServerDriverHost();
        VRProperties()->SetFloatProperty(VRProperties()->TrackedDeviceToPropertyContainer(id),
                                         Prop_UserIpdMeters_Float,render.separation());
        host->SetDisplayEyeToHead(id,render.eyes[0].eyeToHead(),render.eyes[1].eyeToHead());
        if (changed) {
            host->SetDisplayProjectionRaw(id,render.eyes[0].rawRect(),render.eyes[1].rawRect());
            // vrserver updates the API readback immediately, but the default
            // space keeps the startup frusta until the compositor is notified.
            host->VendorSpecificEvent(id,VREvent_LensDistortionChanged,{},0.);
        }
        char line[160];
        sprintf_s(line,"psvrp_pro: render projection=%s separation=%.3f mm",
                  projectionMode.load()==Calibrated ? "B3110" : "native",render.separation()*1000.f);
        VRDriverLog()->Log(line);
    }
    void updateProjection() {
        const auto next=requestedProjection();
        if (next==projectionMode.load()) return;
        projectionMode.store(next);
        direct.selectProjection(renderProjection());
        publishProjection(index,true);
        pvr1::Atomic(channel->projection_mode).store(next,std::memory_order_release);
    }

    void updateResolutionScale() {
        const auto now=GetTickCount64();
        if (now<nextScaleRead) return;
        nextScaleRead=now+500;
        auto* settings=VRSettings();
        constexpr auto section=k_pch_SteamVR_Section;
        constexpr auto manualKey=k_pch_SteamVR_SupersampleManualOverride_Bool;
        constexpr auto scaleKey=k_pch_SteamVR_SupersampleScale_Float;
        EVRSettingsError error{};
        const bool manual=settings->GetBool(section,manualKey,&error);
        float scale=0;
        if (!error) scale=manual ? settings->GetFloat(section,scaleKey,&error)
                                 : settings->GetFloat("GpuSpeed","gpuSpeedRenderTargetScale",&error);
        if (error || !std::isfinite(scale) || scale<=0) scale=0;
        pvr1::Atomic(channel->steamvr_scale).store(std::bit_cast<uint32_t>(scale),std::memory_order_release);
    }

    void refreshResolutionLabel() const {
        // SteamVR 2.19.7 caches the base size in Settings until an HMD
        // frequency change. Equal writes are ignored. Use one atomic batch
        // so observers re-query the size but still read the exact same Hz.
        auto* props=VRPropertiesRaw();
        const auto hmd=props->TrackedDeviceToPropertyContainer(index);
        float hz=float(refresh), adjacent=std::nextafter(hz,hz+1);
        PropertyWrite_t writes[]{
            {Prop_DisplayFrequency_Float,PropertyWrite_Set,{},&adjacent,sizeof(float),k_unFloatPropertyTag,{}},
            {Prop_DisplayFrequency_Float,PropertyWrite_Set,{},&hz,sizeof(float),k_unFloatPropertyTag,{}}
        };
        if (props->WritePropertyBatch(hmd,writes,2)!=TrackedProp_Success ||
            writes[0].eError!=TrackedProp_Success || writes[1].eError!=TrackedProp_Success) {
            VRProperties()->SetFloatProperty(hmd,Prop_DisplayFrequency_Float,hz);
            VRDriverLog()->Log("psvrp_pro: SteamVR Settings resolution refresh failed");
        }
    }

    HRESULT configure(uint32_t id) {
        auto *v=VRProperties();
        const auto props=v->TrackedDeviceToPropertyContainer(id);
        v->SetStringProperty(props,Prop_ManufacturerName_String,"PSVRP");
        v->SetStringProperty(props,Prop_ModelNumber_String,"PSVRP Pro HMD");
        v->SetStringProperty(props,Prop_SerialNumber_String,serial);
        if (beamScale>0) v->SetFloatProperty(props,psvrp::beam::width,beamScale);
        // Only bootstrap a new PSVRP universe. Never attach another HMD's
        // standing transform to poses expressed in the PICO floor space.
        char room[512]{};
        const auto size=GetEnvironmentVariableA("PSVRP_BOOTSTRAP_ROOM",room,sizeof(room));
        if (size && size<sizeof(room))
            v->SetStringProperty(props,Prop_DriverProvidedChaperoneJson_String,room);
        v->SetUint64Property(props,Prop_CurrentUniverseId_Uint64,0x50565231);
        v->SetFloatProperty(props,Prop_DisplayFrequency_Float,float(refresh));
        v->SetFloatProperty(props,Prop_SecondsFromVsyncToPhotons_Float,.05f);
        v->SetFloatProperty(props,Prop_UserHeadToEyeDepthMeters_Float,0);
        v->SetBoolProperty(props,Prop_IsOnDesktop_Bool,false);
        v->SetBoolProperty(props,Prop_HasDisplayComponent_Bool,true);

        auto hr=direct.start(*channel,renderProjection(),channel->header.tan_half,props,[this]{return latest();});
        if (FAILED(hr)) return hr;
        publishProjection(id,false);
        // Only acknowledge after activation and successful encoder startup.
        const auto projection=pvr1::requested_optics(*channel);
        const auto pid=GetCurrentProcessId();
        if (!projection) return E_INVALIDARG;
        if (!pvr1::report_optics(*channel,*projection,pid)) {
            // A reactivation during the same server lifetime keeps its projection.
            if (pvr1::Atomic(channel->applied.tag).load()!=pvr1::xrf1 ||
                channel->owner!=pid || channel->applied.eyes!=*projection) return E_FAIL;
        }
        startInputs(props);
        return S_OK;
    }

public:
    void sceneChanged(uint32_t pid) { direct.sceneChanged(pid); }
    void dashboardChanged(bool visible) { direct.dashboardChanged(visible); }
    bool prepare(pvr1::Layout &slot,const psvrp::routes::Snapshot* layout) {
        routes.configure(layout);
        const auto request=pvr1::requested_optics(slot);
        if (!request) return false;
        channel=&slot;
        video=pvr1::video_config(slot);
        optics=StereoProjection::from(*request);
        calibrated=video.aadt() ? calibratedProjection(optics) : std::nullopt;
        projectionMode.store(requestedProjection());
        return true;
    }

    EVRInitError Activate(uint32_t id) override {
        std::lock_guard guard(publisher);
        HRESULT hr=E_FAIL;
        try { hr=configure(id); }
        catch (...) { hr=E_FAIL; }
        if (FAILED(hr)) {
            direct.stop();
            char text[128];
            sprintf_s(text,"psvrp_pro: HMD setup failed (0x%08lx)",static_cast<unsigned long>(hr));
            VRDriverLog()->Log(text);
            return VRInitError_Driver_Failed;
        }
        index=id;
        pvr1::Atomic(channel->projection_mode).store(projectionMode.load(),std::memory_order_release);
        if (id==k_unTrackedDeviceIndex_Hmd) alignment.open(true);
        notifiedRender=video.render_width;
        nextScaleRead=0;
        if (video.aadt()) pvr1::Atomic(channel->video_control.capability).fetch_or(3,std::memory_order_release);
        LARGE_INTEGER hz{};
        QueryPerformanceFrequency(&hz);
        frequency=hz.QuadPart;
        char line[208];
        sprintf_s(line,"psvrp_pro: HMD activated (XRF1, render %ux%u per eye, %s %ux%u, %sdensity %u/%u, P%u, %u Mbps)",
                  video.render_width,video.render_height,
                  video.planar()?(video.av1()?(video.tenBit()?"AADT planar AV1 10-bit":"AADT planar AV1"):
                                  (video.tenBit()?"AADT planar HEVC10":"AADT planar HEVC")):video.tenBit()?(video.av1()?"AADT dual AV1 10-bit":"AADT dual HEVC10"):
                  video.av1()?"AADT dual AV1 per eye":video.aadt()?(video.avc()?"AADT dual AVC per eye":"AADT dual HEVC per eye"):"HEVC",
                  video.video_width,video.video_height,
                  video.narrow() ? "narrow focus 1/6, base " : "",
                  video.inner_permille,video.outer_permille,video.preset,channel->header.mbps);
        VRDriverLog()->Log(line);
        return VRInitError_None;
    }

    void Deactivate() override {
        std::lock_guard guard(publisher);
        alignment.close();
        if (index!=k_unTrackedDeviceIndexInvalid)
            pvr1::Atomic(channel->projection_mode).store(0,std::memory_order_release);
        if (index!=k_unTrackedDeviceIndexInvalid && video.aadt()) {
            pvr1::Atomic(channel->steamvr_scale).store(0,std::memory_order_release);
            pvr1::Atomic(channel->video_control.capability).store(0,std::memory_order_release);
        }
        index=k_unTrackedDeviceIndexInvalid;
        eyeHandle=k_ulInvalidInputComponentHandle;
        proximity=k_ulInvalidInputComponentHandle;
        presentLast.reset();
        routes.deactivate();
        direct.stop();
        lastPulse=0;
        lastPresent=0;
        lastWasRepeat=false;
        pair={};
        store({});
    }

    void updateRoutes(const psvrp::hands::Snapshot* frame,const psvrp::routes::Snapshot* sample) {
        std::lock_guard guard(publisher);
        routes.update(frame,sample);
    }

    uint64_t firstActiveId() {
        std::lock_guard lock(mutex);
        return fresh(submitted,GetTickCount64()) && !poseCleared(channel->header) ? firstId : 0;
    }
    bool hasPresented() const { return direct.hasPresented(); }

    void update(uint64_t scheduled=0) {
        const bool present=scheduled!=0;
        std::lock_guard guard(publisher);
        if (index==k_unTrackedDeviceIndexInvalid) return;
        if (present && !video.aadt()) return;
        // Notify from RunFrame, outside the NVENC and Direct Mode locks.
        if (!present && video.aadt()) {
            updateProjection();
            const auto render=direct.currentRenderSide();
            updateResolutionScale();
            if (render && render!=notifiedRender) {
                notifiedRender=render;
                VRServerDriverHost()->SetRecommendedRenderTargetSize(index,render,render);
                refreshResolutionLabel();
            }
        }
        ++reads;
        const auto pulse=(std::max)(direct.refreshTick()+1,scheduled);
        pvr1::Sample previous{};
        auto sample=pvr1::read_pose(*channel,present ? &previous : nullptr);
        const auto now=GetTickCount64();
        const auto old=latest();
        if (!sample && fresh(old,now) && !poseCleared(channel->header)) return;
        // RunFrame keeps polling while the compositor is asleep. Publish
        // presence edges immediately, even inside the last PostPresent pulse.
        const bool active=sample && pvr1::fresh(*sample,now);
        routes.buttons(active ? pvr1::Atomic(channel->headset_input).load(std::memory_order_acquire) : 0);
        const bool transition=active ? (!fresh(old,now) || sample->pose.id<old.id) : old.tick!=0;
        if (transition) pair={};
        if (video.aadt() && active) {
            pair.observe(*sample);
            if (previous.pose.id) pair.older=previous;
        }
        if (present) lastPresent=pulse;
        if (!transition && (pulse<=lastPulse || (!present && lastPresent && pulse<=lastPresent+1))) return;
        lastPulse=(std::max)(lastPulse,pulse);
        if (present && active && !transition && pair.carry(old.id,qpcNow(),frequency,lastWasRepeat)) {
            sample=pair.older;
            ++carried;
        } else if (present && active && !transition && sample->pose.id>old.id+1) {
            if (pair.older.pose.id!=old.id+1 && !(lastWasRepeat && pair.older.pose.id==old.id+2)) ++unavailable;
            else ++late;
        }
        PublishedPose p{};
        if (sample && pvr1::fresh(*sample,now)) {
            const auto &v=sample->pose.values;
            p.tick=sample->pose.tick_ms;
            p.id=sample->pose.id;
            std::copy_n(v.data(),3,p.xyz);
            const float q=1.f/std::sqrt(v[3]*v[3]+v[4]*v[4]+v[5]*v[5]+v[6]*v[6]);
            for (int i=0;i<4;++i) p.xyzw[i]=v[i+3]*q;
            p.ipd=v[7];
            p.receivedQpc=sample->arrival_qpc;
            if (transition) ++epoch;
            p.epoch=epoch;
            p.pulse=pulse;
            if (video.aadt() && old.tick && old.epoch==p.epoch) {
                repeated += p.id==old.id;
                skipped += p.id>old.id+1;
                missedPulse += pulse>old.pulse+1;
                if (++publications%450==0) {
                    char line[180];
                    sprintf_s(line,"psvrp_pro: POS1 reads=%u published=%u same=%u jump=%u missedPulse=%u carried=%u unavailable=%u late=%u",
                              reads,publications,repeated,skipped,missedPulse,carried,unavailable,late);
                    VRDriverLog()->Log(line);
                }
            }
            p.publishedQpc=qpcNow();
            direct.history.push(p);
        } else if (old.tick) {
            direct.history.clear();
        }
        lastWasRepeat=present && old.tick && old.epoch==p.epoch && old.id==p.id;
        store(p);
        const auto pose=tracked(p);
        alignment.publish(index,pose,sizeof(pose));
        VRServerDriverHost()->TrackedDevicePoseUpdated(index,pose,sizeof(pose));
        if (proximity && pose.poseIsValid!=presentLast &&
            VRDriverInput()->UpdateBooleanComponent(proximity,pose.poseIsValid,0.)==VRInputError_None)
            presentLast=pose.poseIsValid;
        publishEyes(p,uint32_t(now));
        if (p.tick && !old.tick) VRDriverLog()->Log("psvrp_pro: first valid HMD pose");
        if (!p.tick && old.tick) VRDriverLog()->Log("psvrp_pro: HMD idle, awaiting fresh tracking");
    }

    DriverPose_t GetPose() override { return tracked(latest()); }
    void *GetComponent(const char *name) override {
        if (!name) return nullptr;
        if (!strcmp(name,IVRDriverDirectModeComponent_Version))
            return static_cast<IVRDriverDirectModeComponent*>(&direct);
        return !strcmp(name,IVRDisplayComponent_Version) ? static_cast<IVRDisplayComponent*>(this) : nullptr;
    }
    void GetWindowBounds(int32_t *x, int32_t *y, uint32_t *w, uint32_t *h) override {
        GetRecommendedRenderTargetSize(w,h);
        *x = *y = 0; *w *= 2;
    }
    bool IsDisplayOnDesktop() override { return false; }
    bool IsDisplayRealDisplay() override { return false; }
    void GetRecommendedRenderTargetSize(uint32_t *w, uint32_t *h) override {
        const auto render=direct.currentRenderSide();
        *w = render ? render : video.render_width;
        *h = render ? render : video.render_height;
    }
    void GetEyeOutputViewport(EVREye eye, uint32_t *x, uint32_t *y, uint32_t *w, uint32_t *h) override {
        GetRecommendedRenderTargetSize(w, h);
        *x = eye == Eye_Left ? 0 : *w;
        *y = 0;
    }
    void GetProjectionRaw(EVREye eye, float *l, float *r, float *t, float *b) override {
        renderProjection().eyes[eye==Eye_Right].raw(l,r,t,b);
    }
    DistortionCoordinates_t ComputeDistortion(EVREye, float u, float v) override {
        return {{u,v},{u,v},{u,v}};
    }
    bool ComputeInverseDistortion(HmdVector2_t *out, EVREye, uint32_t, float u, float v) override {
        *out = {{u,v}};
        return true;
    }
};

// SteamVR 2.19 samples the beam width once, when creating LaserMouse.
// Restore the preference as soon as that compositor starts presenting.
// Only the server thread touches settings, never the present callback.
struct BeamWidth {
    static constexpr auto key="laserRayWidthScale";
    float original=0;
    bool implicit=false, pending=false;
    float start(IVRSettings& settings,bool missing) {
        EVRSettingsError error{};
        original=settings.GetFloat("dashboard",key,&error);
        if (error || !std::isfinite(original) || original<0) return 0;
        implicit=missing;
        if (original>0) {
            settings.SetFloat("dashboard",key,0,&error);
            if (error) return 0;
            pending=true;
        }
        return original>0 ? original : 1.f;
    }
    void restore(IVRSettings& settings) {
        if (!pending) return;
        EVRSettingsError error{};
        const auto current=settings.GetFloat("dashboard",key,&error);
        if (error) return;
        if (current==0) {
            if (implicit) settings.RemoveKeyInSection("dashboard",key,&error);
            else settings.SetFloat("dashboard",key,original,&error);
        }
        pending=error!=VRSettingsError_None;
    }
};

class Provider final : public IServerTrackedDeviceProvider {
    BeamWidth beamWidth;
    const wchar_t *name,*handsName,*routesName;
    std::unique_ptr<pvr1::ProducerMapping> mapping;
    using Steady=std::chrono::steady_clock;
    std::mutex handPublisher;
    Steady::time_point lastHandPulse{};
    Headset hmd{[this]{ updateHands(true); }};
    std::optional<psvrp::hands::Reader> reader;
    HandController left{true},right{false};
    psvrp::LaserFocus focus;
    std::optional<psvrp::routes::Reader> routeReader;
    std::optional<psvrp::routes::Snapshot> layout;
    uint64_t retryAt=0,lastTick=0;
    HMODULE proxy=nullptr;
    psvrp::fusion::Pulse pulse=nullptr;
    using Buttons=unsigned (*)();
    Buttons buttons=nullptr;
    bool pendingHands=false;
    unsigned ordinary=0,fallback=0;
    std::atomic<unsigned> rejected{};
    int visibility=psvrp::fusion::unchanged;

    void registerHands(unsigned sides) {
        auto* host=VRServerDriverHost();
        sides&=~ordinary;
        ordinary|=sides;
        if ((sides&1) && !host->TrackedDeviceAdded("PSVRP-PRO-LEFT-1",TrackedDeviceClass_Controller,&left))
            VRDriverLog()->Log("psvrp_pro: left hand registration failed");
        if ((sides&2) && !host->TrackedDeviceAdded("PSVRP-PRO-RIGHT-1",TrackedDeviceClass_Controller,&right))
            VRDriverLog()->Log("psvrp_pro: right hand registration failed");
    }

    void finishHands() {
        // The providers can initialize in either order. Ask the loaded
        // proxy on the first server frame before adding any fallback hands.
        pendingHands=false;
        unsigned owned=0;
        if (GetModuleHandleExW(0,L"driver_psvrp_lighthouse.dll",&proxy)) {
            auto callback=reinterpret_cast<psvrp::fusion::Pulse>(GetProcAddress(proxy,"PSVRPFusionPulseV1"));
            if (callback) {
                owned=callback(nullptr,nullptr,0,psvrp::fusion::query);
                if (owned) {
                    std::lock_guard guard(handPublisher);
                    pulse=callback;
                    buttons=reinterpret_cast<Buttons>(GetProcAddress(proxy,"PSVRPFusionButtonsV1"));
                }
            }
        }
        {
            std::lock_guard guard(handPublisher);
            fallback=psvrp::fusion::fallback(psvrp::controllers::requested().mask&~owned);
            if (fallback) VRDriverLog()->Log("psvrp_pro: fusion unavailable on requested side, using ordinary hand");
        }
        registerHands(3u&~owned);
    }

    void configureRoutes() {
        routeReader.emplace();
        if (routeReader->open(routesName)) {
            for (int i=0;i<8;++i) {
                bool busy=false;
                layout=routeReader->poll(busy);
                if (!busy) break;
                Sleep(1);
            }
        }
        if (!layout || !layout->validLayout()) {
            VRDriverLog()->Log("psvrp_pro: PRT1 unavailable or invalid, keeping skeletons only");
            layout.reset();
            routeReader.reset();
        }
        left.configure(layout ? &*layout : nullptr);
        right.configure(layout ? &*layout : nullptr);
    }

    bool pollVisibility() {
        bool visibilityEvent=false;
        VREvent_t event{};
        auto* host=VRServerDriverHost();
        for (int i=0;i<128 && host->PollNextEvent(&event,sizeof(event));++i) {
            if (event.eventType==VREvent_SceneApplicationChanged)
                hmd.sceneChanged(event.data.process.pid);
            if (event.eventType==VREvent_DashboardActivated || event.eventType==VREvent_DashboardDeactivated) {
                const bool visible=event.eventType==VREvent_DashboardActivated;
                hmd.dashboardChanged(visible);
                if (!reader) continue;
                visibility=int(visible);
                left.visibilityChanged(visible);
                right.visibilityChanged(visible);
                visibilityEvent=true;
                VRDriverLog()->Log(visible?"psvrp_pro: Dashboard activated":"psvrp_pro: Dashboard deactivated");
            }
        }
        return visibilityEvent;
    }
    void updateHands(bool present) {
        std::lock_guard guard(handPublisher);
        // Direct Mode needs scene changes even with hand tracking disabled.
        const bool visibilityEvent=!present && pollVisibility();
        if (!reader) return;
        // Raw palm pose and laser offset use separate OpenVR calls. Keep the
        // pair out of the compositor's input sampling phase by publishing on
        // the same pulse as the HMD. RunFrame covers startup and missed pulses.
        const auto firstId=hmd.firstActiveId();
        const auto now=GetTickCount64();
        auto stamp=Steady::now();
        if (!firstId) lastHandPulse={};
        else if (present) lastHandPulse=stamp;
        else if (!visibilityEvent && stamp-lastHandPulse<std::chrono::milliseconds(24)) return;
        if (now>=retryAt && !reader->open(handsName)) retryAt=now+250;
        bool busy=false,routeBusy=false;
        // The host offsets POS1 and PHN1 ids across reconnects. Clear gestures
        // even if their producer is still draining the previous connection.
        auto sample=firstId ? reader->poll(&busy) : std::nullopt;
        if (sample && sample->pose_id<firstId) sample.reset();
        const auto snapshot=sample && routeReader ? routeReader->poll(routeBusy) : std::nullopt;
        // PRT1 is published immediately before PHN1. Never mix a new gesture
        // with old joints. Keep the last press briefly through a racing write,
        // but never through a cleared stream or a Dashboard close.
        const bool mismatch=sample && snapshot && snapshot->pose_id &&
                            snapshot->pose_id!=sample->pose_id;
        const bool race=busy || routeBusy || mismatch;
        if (race && !visibilityEvent && lastTick && now-lastTick<=25) return;
        const auto* frame=sample ? &*sample : nullptr;
        const auto* values=snapshot && snapshot->pose_id && !mismatch && snapshot->matches(*layout)
                           ? &*snapshot : nullptr;
        lastTick=frame && !race ? frame->tick_ms : 0;
        psvrp::fusion::LaserControl command[2]{};
        if (pulse || fallback) {
            const auto result=pulse?pulse(frame,values,now,visibility):0u;
            for (int i=0;i<2;++i) command[i]=psvrp::fusion::LaserControl::unpack(result,i);
            const auto sources=fallback | (result&0xffffu);
            const auto held=buttons ? buttons() : 0u;
            pvr1::Atomic(mapping->slot().controller_buttons).store(held,std::memory_order_release);
            pvr1::Atomic(mapping->slot().fusion_sources).store(sources,std::memory_order_release);
            // Registration may have been accepted before a deferred Activate
            // failed. Add the ordinary fallback only on the server thread.
            if (pulse) {
                const unsigned failed=((sources&255)==psvrp::fusion::Fallback?1u:0u) |
                    ((sources>>8)==psvrp::fusion::Fallback?2u:0u);
                if (failed) rejected.store(failed);
            }
        }
        // When no proxy manages the laser, use the same arbitration for two
        // ordinary hands. In a mixed session the proxy already chose a side.
        const bool local=!pulse;
        if (local) {
            psvrp::LaserSource state[2]{};
            if (frame && values) for (int i=0;i<2;++i) state[i].optical(*frame,*values,i);
            focus.update(state,now,visibility,command);
        }
        visibility=psvrp::fusion::unchanged;
        const bool captured[]={left.update(frame,values,now,command[0]),right.update(frame,values,now,command[1])};
        for (int i=0;i<2;++i) if (local && command[i].capture && !captured[i]) focus.rejected(i);
        hmd.updateRoutes(frame,values);
    }
public:
    explicit Provider(const wchar_t *mappingName=pvr1::mapping_name,
                      const wchar_t *handMapping=psvrp::hands::driver_name,
                      const wchar_t *routeMapping=psvrp::routes::name)
        : name(mappingName),handsName(handMapping),routesName(routeMapping) {}

    EVRInitError Init(IVRDriverContext *ctx) override {
        if (!ctx) return VRInitError_Init_InterfaceNotFound;
        VR_INIT_SERVER_DRIVER_CONTEXT(ctx);
        try {
            mapping=std::make_unique<pvr1::ProducerMapping>(name);
        } catch (...) {
            VRDriverLog()->Log("psvrp_pro: no exclusive configured host mapping");
            VR_CLEANUP_SERVER_DRIVER_CONTEXT();
            return VRInitError_Init_HmdNotFound;
        }
        const bool hands=VRSettings()->GetBool("driver_psvrp_pro","hands") && VRDriverInput();
        if (hands) configureRoutes();
        if (!hmd.prepare(mapping->slot(),layout ? &*layout : nullptr)) {
            VRDriverLog()->Log("psvrp_pro: no valid XRF1 request");
            Cleanup();
            return VRInitError_Driver_Failed;
        }
        wchar_t mode[2]{};
        if (hands && GetEnvironmentVariableW(L"PSVRP_BEAM_WIDTH",mode,2)==1) {
            hmd.beamScale=beamWidth.start(*VRSettings(),mode[0]==L'0');
            if (hmd.beamScale>0) VRDriverLog()->Log("psvrp_pro: Dashboard beam follows physical laser owner");
        }
        if (!VRServerDriverHost()->TrackedDeviceAdded(serial,TrackedDeviceClass_HMD,&hmd)) {
            Cleanup();
            return VRInitError_Driver_Failed;
        }
        if (hands) {
            { std::lock_guard guard(handPublisher); reader.emplace(); }
            pendingHands=psvrp::controllers::requested().mask!=0;
            if (!pendingHands) registerHands(3);
        }
        return VRInitError_None;
    }

    void Cleanup() override {
        if (beamWidth.pending) beamWidth.restore(*VRSettings());
        beamWidth={};
        {
            std::lock_guard guard(handPublisher);
            reader.reset();
            pulse=nullptr;
            buttons=nullptr;
            fallback=ordinary=0;
            rejected=0;
            visibility=psvrp::fusion::unchanged;
            focus={};
            lastHandPulse={};
        }
        pendingHands=false;
        if (proxy) { FreeLibrary(proxy); proxy=nullptr; }
        left.Deactivate();
        right.Deactivate();
        retryAt=lastTick=0;
        hmd.Deactivate();
        hmd.beamScale=0;
        layout.reset();
        routeReader.reset();
        mapping.reset();
        VR_CLEANUP_SERVER_DRIVER_CONTEXT();
    }
    const char *const *GetInterfaceVersions() override { return k_InterfaceVersions; }
    void RunFrame() override {
        if (!mapping) return;
        if (beamWidth.pending && hmd.hasPresented()) beamWidth.restore(*VRSettings());
        if (pendingHands) finishHands();
        if (const auto failed=rejected.exchange(0)) registerHands(failed);
        auto quit=pvr1::Atomic(mapping->slot().quit_pid);
        if (quit.load(std::memory_order_acquire)==GetCurrentProcessId()) {
            quit.store(0,std::memory_order_relaxed);
            VRDriverLog()->Log("psvrp_pro: requesting SteamVR shutdown");
            VRServerDriverHost()->VendorSpecificEvent(k_unTrackedDeviceIndex_Hmd,VREvent_DriverRequestedQuit,{},0.);
            return;
        }
        hmd.update();
        updateHands(false);
    }
    bool ShouldBlockStandbyMode() override { return false; }
    // SteamVR owns the standby timeout. Keep the mapping and registered
    // devices alive so the next POS1 can wake the runtime through RunFrame.
    void EnterStandby() override { VRDriverLog()->Log("psvrp_pro: SteamVR entered standby"); }
    void LeaveStandby() override { VRDriverLog()->Log("psvrp_pro: SteamVR left standby"); }
};
} // namespace pvr
