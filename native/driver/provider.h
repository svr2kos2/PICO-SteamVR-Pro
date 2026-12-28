#pragma once

#include "direct_display.h"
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
    uint32_t index = k_unTrackedDeviceIndexInvalid;
    std::mutex publisher;
    std::mutex mutex;
    PublishedPose submitted{};
    uint64_t lastPulse=0, epoch=0;
    unsigned reads{}, publications{}, repeated{}, skipped{}, missedPulse{};
    pvr1::Layout *channel=nullptr;
    StereoProjection optics;
    pvr1::VideoConfig video=pvr1::default_video;
    uint32_t notifiedRender=0;
    DirectDisplay direct{[this](uint64_t pulse) { update(pulse); }};
    uint64_t lastPresent{};
    bool lastWasRepeat{};
    PosePair pair;
    uint64_t frequency{};
    unsigned carried{}, unavailable{}, late{};
    VRInputComponentHandle_t eyeHandle=k_ulInvalidInputComponentHandle;
    bool eyeError=false;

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
        submitted=pose;
    }

    HRESULT configure(uint32_t id) {
        auto *v=VRProperties();
        const auto props=v->TrackedDeviceToPropertyContainer(id);
        v->SetStringProperty(props,Prop_ManufacturerName_String,"PSVRP");
        v->SetStringProperty(props,Prop_ModelNumber_String,"PSVRP Pro HMD");
        v->SetStringProperty(props,Prop_SerialNumber_String,serial);
        v->SetUint64Property(props,Prop_CurrentUniverseId_Uint64,0x50565231);
        v->SetFloatProperty(props,Prop_DisplayFrequency_Float,float(refresh));
        v->SetFloatProperty(props,Prop_SecondsFromVsyncToPhotons_Float,.05f);
        v->SetFloatProperty(props,Prop_UserHeadToEyeDepthMeters_Float,0);
        v->SetBoolProperty(props,Prop_IsOnDesktop_Bool,false);
        v->SetBoolProperty(props,Prop_HasDisplayComponent_Bool,true);

        auto hr=direct.start(*channel,optics,channel->header.tan_half,props,[this]{return latest();});
        if (FAILED(hr)) return hr;
        v->SetFloatProperty(props,Prop_UserIpdMeters_Float,optics.separation());
        VRServerDriverHost()->SetDisplayEyeToHead(id,optics.eyes[0].eyeToHead(),optics.eyes[1].eyeToHead());
        // Only acknowledge after activation and successful encoder startup.
        const auto projection=pvr1::requested_optics(*channel);
        const auto pid=GetCurrentProcessId();
        if (!projection) return E_INVALIDARG;
        if (!pvr1::report_optics(*channel,*projection,pid)) {
            // A reactivation during the same server lifetime keeps its projection.
            if (pvr1::Atomic(channel->applied.tag).load()!=pvr1::xrf1 ||
                channel->owner!=pid || channel->applied.eyes!=*projection) return E_FAIL;
        }
        startEyes(props);
        return S_OK;
    }

public:
    bool prepare(pvr1::Layout &slot) {
        const auto request=pvr1::requested_optics(slot);
        if (!request) return false;
        channel=&slot;
        video=pvr1::video_config(slot);
        optics=StereoProjection::from(*request);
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
        notifiedRender=video.render_width;
        if (video.aadt()) pvr1::Atomic(channel->video_control.capability).store(3,std::memory_order_release);
        LARGE_INTEGER hz{};
        QueryPerformanceFrequency(&hz);
        frequency=hz.QuadPart;
        char line[208];
        sprintf_s(line,"psvrp_pro: HMD activated (XRF1, render %ux%u per eye, %s %ux%u, %sdensity %u/%u, P%u, %u Mbps)",
                  video.render_width,video.render_height,
                  video.aadt()?(video.avc()?"AADT dual AVC per eye":"AADT dual HEVC per eye"):"HEVC",
                  video.video_width,video.video_height,
                  video.narrow() ? "narrow focus 1/6, base " : "",
                  video.inner_permille,video.outer_permille,video.preset,channel->header.mbps);
        VRDriverLog()->Log(line);
        return VRInitError_None;
    }

    void Deactivate() override {
        std::lock_guard guard(publisher);
        if (index!=k_unTrackedDeviceIndexInvalid && video.aadt())
            pvr1::Atomic(channel->video_control.capability).store(0,std::memory_order_release);
        index=k_unTrackedDeviceIndexInvalid;
        eyeHandle=k_ulInvalidInputComponentHandle;
        direct.stop();
        lastPulse=0;
        lastPresent=0;
        lastWasRepeat=false;
        pair={};
        store({});
    }

    void update(uint64_t scheduled=0) {
        const bool present=scheduled!=0;
        std::lock_guard guard(publisher);
        if (index==k_unTrackedDeviceIndexInvalid) return;
        if (present && !video.aadt()) return;
        // Notify from RunFrame, outside the NVENC and Direct Mode locks.
        if (!present && video.aadt()) {
            const auto render=direct.currentRenderSide();
            if (render && render!=notifiedRender) {
                notifiedRender=render;
                VRServerDriverHost()->SetRecommendedRenderTargetSize(index,render,render);
            }
        }
        ++reads;
        const auto pulse=(std::max)(direct.refreshTick()+1,scheduled);
        pvr1::Sample previous{};
        auto sample=pvr1::read_pose(*channel,present ? &previous : nullptr);
        if (video.aadt() && sample) {
            pair.observe(*sample);
            if (previous.pose.id) pair.older=previous;
        }
        if (present) lastPresent=pulse;
        else if (lastPresent && pulse<=lastPresent+1) return;
        if (pulse<=lastPulse) return;
        lastPulse=pulse;
        const auto now=GetTickCount64();
        const auto old=latest();
        if (present && sample && old.tick && pair.carry(old.id,qpcNow(),frequency,lastWasRepeat)) {
            sample=pair.older;
            ++carried;
        } else if (present && sample && old.tick && sample->pose.id>old.id+1) {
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
            if (!old.tick || p.id<old.id) ++epoch;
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
        } else if (!sample && fresh(old,now)) {
            // A concurrent publication can invalidate a single seqlock read.
            return;
        } else if (old.tick) {
            direct.history.clear();
        }
        lastWasRepeat=present && old.tick && old.epoch==p.epoch && old.id==p.id;
        store(p);
        const auto pose=tracked(p);
        VRServerDriverHost()->TrackedDevicePoseUpdated(index,pose,sizeof(pose));
        publishEyes(p,uint32_t(now));
        if (p.tick && !old.tick) VRDriverLog()->Log("psvrp_pro: first valid HMD pose");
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
        optics.eyes[eye==Eye_Right].raw(l,r,t,b);
    }
    DistortionCoordinates_t ComputeDistortion(EVREye, float u, float v) override {
        return {{u,v},{u,v},{u,v}};
    }
    bool ComputeInverseDistortion(HmdVector2_t *out, EVREye, uint32_t, float u, float v) override {
        *out = {{u,v}};
        return true;
    }
};

class Provider final : public IServerTrackedDeviceProvider {
    const wchar_t *name;
    std::unique_ptr<pvr1::ProducerMapping> mapping;
    Headset hmd;
public:
    explicit Provider(const wchar_t *mappingName=pvr1::mapping_name) : name(mappingName) {}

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
        if (!hmd.prepare(mapping->slot())) {
            VRDriverLog()->Log("psvrp_pro: no valid XRF1 request");
            Cleanup();
            return VRInitError_Driver_Failed;
        }
        if (!VRServerDriverHost()->TrackedDeviceAdded(serial,TrackedDeviceClass_HMD,&hmd)) {
            Cleanup();
            return VRInitError_Driver_Failed;
        }
        return VRInitError_None;
    }

    void Cleanup() override {
        hmd.Deactivate();
        mapping.reset();
        VR_CLEANUP_SERVER_DRIVER_CONTEXT();
    }
    const char *const *GetInterfaceVersions() override { return k_InterfaceVersions; }
    void RunFrame() override { if (mapping) hmd.update(); }
    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {}
    void LeaveStandby() override {}
};
} // namespace pvr
