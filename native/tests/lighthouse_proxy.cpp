#include "../lighthouse-proxy/bridge.h"
#include <cstdio>
#include <cstring>
#include <initializer_list>
#include <stdexcept>

namespace {
using namespace vr;
void check(bool ok,const char* message) {
    if (!ok) throw std::runtime_error(message);
}

struct Device final : ITrackedDeviceServerDriver {
    uint32_t id=k_unTrackedDeviceIndexInvalid;
    EVRInitError Activate(uint32_t index) override {
        check(id==k_unTrackedDeviceIndexInvalid,"double activation");
        id=index;
        return VRInitError_None;
    }
    void Deactivate() override { id=k_unTrackedDeviceIndexInvalid; }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return nullptr; }
    void DebugRequest(const char*,char*,uint32_t) override {}
    DriverPose_t GetPose() override {
        DriverPose_t p{};
        p.qRotation.w=p.qWorldFromDriverRotation.w=p.qDriverFromHeadRotation.w=1;
        p.vecPosition[0]=double(id)/8;
        p.vecWorldFromDriverTranslation[2]=-.75;
        p.result=TrackingResult_Running_OK;
        p.poseIsValid=p.deviceIsConnected=true;
        return p;
    }
};

constexpr PropertyContainerHandle_t hand=0x10000000aULL;
struct Host final : IVRDriverContext, IVRServerDriverHost, IVRDriverInput {
    int legacyInput{}; // Opaque _004 token. Never cast it to _005.
    ITrackedDeviceServerDriver *controller{}, *tracker{};
    unsigned poses{}, buttons{}, axes{}, polls{};
    bool down{};
    float x{};
    DriverHandle_t GetDriverHandle() override { return 0x100000021ULL; }
    void* GetGenericInterface(const char* version,EVRInitError* err) override {
        if (err) *err=VRInitError_None;
        if (!strcmp(version,IVRServerDriverHost_Version)) return static_cast<IVRServerDriverHost*>(this);
        if (!strcmp(version,"IVRDriverInput_004")) return &legacyInput;
        if (!strcmp(version,"IVRDriverInput_005")) return static_cast<IVRDriverInput*>(this);
        if (err) *err=VRInitError_Init_InterfaceNotFound;
        return nullptr;
    }
    bool TrackedDeviceAdded(const char* serial,ETrackedDeviceClass cls,ITrackedDeviceServerDriver* dev) override {
        const bool index=cls==TrackedDeviceClass_Controller && !strcmp(serial,"LHR-HAND");
        check(index || (cls==TrackedDeviceClass_GenericTracker && !strcmp(serial,"LHR-FOOT")),"identity");
        auto& slot=index ? controller : tracker;
        check(!slot && dev,"duplicate or missing registration");
        slot=dev;
        return dev->Activate(index ? 3 : 7)==VRInitError_None;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& p,uint32_t size) override {
        check(size==sizeof(p) && id==(poses%2 ? 7u : 3u) && p.poseIsValid && p.deviceIsConnected &&
            p.result==TrackingResult_Running_OK && p.vecPosition[0]==double(id)/8 &&
            p.qRotation.w==1 && p.vecWorldFromDriverTranslation[2]==-.75,"pose changed");
        ++poses;
    }
    bool PollNextEvent(VREvent_t* event,uint32_t size) override {
        check(event && size==sizeof(*event),"event ABI");
        if (polls++) return false;
        *event={};
        event->eventType=VREvent_Input_HapticVibration;
        event->trackedDeviceIndex=3;
        event->data.hapticVibration={hand,93,.02f,150.f,.5f};
        return true;
    }
    EVRInputError CreateBooleanComponent(uint64_t owner,const char* name,uint64_t* out) override {
        check(owner==hand && !strcmp(name,"/input/a/click"),"button registration");
        *out=91; return VRInputError_None;
    }
    EVRInputError UpdateBooleanComponent(uint64_t handle,bool value,double) override {
        check(handle==91,"button handle");
        ++buttons; down=value; return VRInputError_None;
    }
    EVRInputError CreateScalarComponent(uint64_t owner,const char* name,uint64_t* out,EVRScalarType type,
                                       EVRScalarUnits units) override {
        check(owner==hand && !strcmp(name,"/input/thumbstick/x") && type==VRScalarType_Absolute &&
              units==VRScalarUnits_NormalizedTwoSided,"stick registration");
        *out=92; return VRInputError_None;
    }
    EVRInputError UpdateScalarComponent(uint64_t handle,float value,double) override {
        check(handle==92,"stick handle");
        ++axes; x=value; return VRInputError_None;
    }
    EVRInputError CreateHapticComponent(uint64_t owner,const char* name,uint64_t* out) override {
        check(owner==hand && !strcmp(name,"/output/haptic"),"haptic registration");
        *out=93; return VRInputError_None;
    }
    EVRInputError CreateSkeletonComponent(uint64_t,const char*,const char*,const char*,EVRSkeletalTrackingLevel,
            const VRBoneTransform_t*,uint32_t,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError UpdateSkeletonComponent(uint64_t,EVRSkeletalMotionRange,const VRBoneTransform_t*,uint32_t) override { return VRInputError_InvalidParam; }
    EVRInputError CreatePoseComponent(uint64_t,const char*,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError UpdatePoseComponent(uint64_t,const HmdMatrix34_t*,double) override { return VRInputError_InvalidParam; }
    EVRInputError CreateEyeTrackingComponent(uint64_t,const char*,uint64_t*) override { return VRInputError_InvalidParam; }
    EVRInputError UpdateEyeTrackingComponent(uint64_t,const VREyeTrackingData_t*,double) override { return VRInputError_InvalidParam; }
    void VsyncEvent(double) override {}
    void VendorSpecificEvent(uint32_t,EVREventType,const VREvent_Data_t&,double) override {}
    bool IsExiting() override { return false; }
    void GetRawTrackedDevicePoses(float,TrackedDevicePose_t*,uint32_t) override {}
    void RequestRestart(const char*,const char*,const char*,const char*) override {}
    uint32_t GetFrameTimings(Compositor_FrameTiming*,uint32_t) override { return 0; }
    void SetDisplayEyeToHead(uint32_t,const HmdMatrix34_t&,const HmdMatrix34_t&) override {}
    void SetDisplayProjectionRaw(uint32_t,const HmdRect2_t&,const HmdRect2_t&) override {}
    void SetRecommendedRenderTargetSize(uint32_t,uint32_t,uint32_t) override {}
};

struct Backend final : IServerTrackedDeviceProvider {
    explicit Backend(Host& host):real(host) {}
    Host& real;
    Device index,foot;
    IVRServerDriverHost* server{};
    IVRDriverInput* input{};
    VRInputComponentHandle_t button{},stick{},haptic{};
    unsigned starts{}, stops{}, enters{}, leaves{}, frames{}, vibrations{};
    bool fail{};
    EVRInitError Init(IVRDriverContext* context) override {
        ++starts;
        if (fail) return VRInitError_Init_HmdNotFound;
        check(context && context!=&real && context->GetDriverHandle()==real.GetDriverHandle(),"driver context");
        server=static_cast<IVRServerDriverHost*>(context->GetGenericInterface(IVRServerDriverHost_Version));
        check(server && server!=static_cast<IVRServerDriverHost*>(&real),"host not proxied");
        check(context->GetGenericInterface("IVRDriverInput_004")==&real.legacyInput,"legacy input ABI");
        EVRInitError error=VRInitError_Driver_Failed;
        input=static_cast<IVRDriverInput*>(context->GetGenericInterface("IVRDriverInput_005",&error));
        check(input==static_cast<IVRDriverInput*>(&real) && error==VRInitError_None,"input ABI");
        check(server->TrackedDeviceAdded("LHR-HAND",TrackedDeviceClass_Controller,&index) &&
              server->TrackedDeviceAdded("LHR-FOOT",TrackedDeviceClass_GenericTracker,&foot),"activation");
        input->CreateBooleanComponent(hand,"/input/a/click",&button);
        input->CreateScalarComponent(hand,"/input/thumbstick/x",&stick,VRScalarType_Absolute,VRScalarUnits_NormalizedTwoSided);
        input->CreateHapticComponent(hand,"/output/haptic",&haptic);
        return VRInitError_None;
    }
    void RunFrame() override {
        ++frames;
        for (Device* dev : {&index,&foot}) server->TrackedDevicePoseUpdated(dev->id,dev->GetPose(),sizeof(DriverPose_t));
        input->UpdateBooleanComponent(button,frames==1,0);
        input->UpdateScalarComponent(stick,frames==1 ? -.75f : 0.f,0);
        VREvent_t event{};
        while (server->PollNextEvent(&event,sizeof(event))) {
            const auto& data=event.data.hapticVibration;
            check(event.eventType==VREvent_Input_HapticVibration && event.trackedDeviceIndex==index.id &&
                  data.containerHandle==hand && data.componentHandle==haptic && data.fDurationSeconds==.02f &&
                  data.fFrequency==150.f && data.fAmplitude==.5f && ++vibrations==1,"haptic routing");
        }
    }
    const char* const* GetInterfaceVersions() override { return k_InterfaceVersions; }
    bool ShouldBlockStandbyMode() override { return enters==leaves; }
    void EnterStandby() override { ++enters; }
    void LeaveStandby() override { ++leaves; }
    void Cleanup() override { ++stops; }
};
} // namespace

int main() try {
    Host host;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    check(bridge.init(&host,&backend)==VRInitError_None,"backend init");
    check(host.controller==&backend.index && host.tracker==&backend.foot,"device replaced");
    bridge.RunFrame();
    check(host.down && host.x==-.75f && backend.vibrations==1,"first frame");
    bridge.RunFrame();
    check(!host.down && host.x==0 && host.buttons==2 && host.axes==2 && host.poses==4 &&
          backend.frames==2 && backend.vibrations==1 && host.polls==3,"release and event ownership");
    check(bridge.ShouldBlockStandbyMode(),"standby blocked");
    bridge.EnterStandby();
    check(!bridge.ShouldBlockStandbyMode(),"standby allowed");
    bridge.LeaveStandby();
    host.controller->Deactivate();
    host.tracker->Deactivate();
    bridge.Cleanup();
    bridge.Cleanup();
    check(backend.starts==1 && backend.stops==1 && backend.enters==1 && backend.leaves==1,"lifecycle");

    Backend failed(host);
    failed.fail=true;
    psvrp::lighthouse::Bridge retry;
    check(retry.init(&host,&failed)==VRInitError_Init_HmdNotFound,"backend init error");
    retry.Cleanup();
    check(failed.starts==1 && !failed.stops,"cleanup after failed init");
    std::puts("PASS Lighthouse proxy: device identity, poses, button, stick, haptics and lifecycle");
    return 0;
} catch (const std::exception& error) {
    std::fprintf(stderr,"Lighthouse proxy test: %s\n",error.what());
    return 1;
}
