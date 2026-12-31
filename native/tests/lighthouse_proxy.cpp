#include "../lighthouse-proxy/bridge.h"
#include <cstdio>
#include <cstring>
#include <initializer_list>
#include <stdexcept>
#include <thread>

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
struct Host : IVRDriverContext, IVRServerDriverHost, IVRDriverInput {
    int legacyInput{}; // Opaque _004 token. Never cast it to _005.
    ITrackedDeviceServerDriver *controller{}, *tracker{};
    unsigned poses{}, buttons{}, axes{}, polls{};
    bool down{};
    bool inspecting{};
    DriverPose_t received{};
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
        if (inspecting) { received=p; return; }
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

void testObservation() {
    using namespace psvrp::alignment;
    const auto pid=GetCurrentProcessId();
    Writer hmd;
    Reader observer;
    // Process-local settings, not SteamVR or user settings.
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"0");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    check(!hmd.open(true),"requires managed session");
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"0");
    check(!hmd.open(true),"requires probe opt-in");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    check(hmd.open(true) && !observer.open(pid),"requires both sources");

    Host host;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    check(bridge.init(&host,&backend)==VRInitError_None && observer.open(pid),"open read-only observer");
    auto pose=backend.index.GetPose();
    hmd.publish(3,pose,sizeof(pose));
    check(!observer.read(0) && !observer.read(3) && !observer.read(k_unMaxTrackedDeviceCount),"empty slots");
    bridge.RunFrame();
    auto index=observer.read(3),foot=observer.read(7);
    check(index && foot && index->valid && foot->valid && index->sequence==1 && foot->sequence==1 &&
          index->world[2]==-.75 && index->body[0]==3./8 && foot->body[0]==7./8 &&
          index->head[3]==1 && !observer.read(0),"independent upstream poses");
    pose.result=TrackingResult_Running_OutOfRange;
    hmd.publish(0,pose,sizeof(pose));
    auto lost=observer.read(0);
    check(lost && !lost->valid && lost->sequence==1,"invalid tracking");
    pose.result=TrackingResult_Running_OK;
    auto send=[&](double sign) {
        auto p=pose;
        for (int i=1;i<=2000;++i) {
            p.vecPosition[1]=p.vecDriverFromHeadTranslation[0]=p.vecWorldFromDriverTranslation[1]=sign*i;
            hmd.publish(0,p,sizeof(p));
        }
    };
    std::thread a(send,1.),b(send,-1.);
    bool intact=true;
    for (int i=0;i<2000;++i) {
        auto sample=observer.read(0);
        if (sample && sample->valid && (sample->world[1]!=sample->body[1] ||
            sample->world[1]!=sample->head[0])) intact=false;
    }
    a.join();
    b.join();
    auto last=observer.read(0);
    check(intact && last && last->valid && last->sequence==4001,"concurrent pose publications");
    pose.deviceIsConnected=false;
    hmd.publish(0,pose,sizeof(pose));
    lost=observer.read(0);
    check(lost && !lost->valid && !lost->body[1],"disconnect clears last pose");
    hmd.close();
    check(!observer.read(0) && !observer.read(3),"HMD shutdown");
    check(hmd.open(true) && !observer.read(0),"no inherited HMD pose");
    bridge.Cleanup();
    check(!observer.read(3) && !observer.open(pid),"proxy shutdown");
}

struct TestEvent {
    HANDLE handle;
    explicit TestEvent(const wchar_t* key=L"AlignPermit") {
        wchar_t name[80]{};
        swprintf_s(name,L"Local\\PSVRP_Pro_%ls_1_%u",key,GetCurrentProcessId());
        handle=CreateEventW(nullptr,TRUE,FALSE,name);
        check(handle!=nullptr && GetLastError()!=ERROR_ALREADY_EXISTS,"unexpected existing event");
    }
    ~TestEvent() { CloseHandle(handle); }
};

struct OriginHost final : Host, IVRProperties {
    static constexpr uint32_t slot=11;
    ITrackedDeviceServerDriver* device=nullptr;
    ETrackedDeviceClass type=TrackedDeviceClass_Invalid;
    bool lighthouse=false,serial=false;
    unsigned updates=0;
    void* GetGenericInterface(const char* name,EVRInitError* err) override {
        if (!strcmp(name,IVRProperties_Version)) return static_cast<IVRProperties*>(this);
        return Host::GetGenericInterface(name,err);
    }
    PropertyContainerHandle_t TrackedDeviceToPropertyContainer(uint32_t id) override {
        check(id==slot,"origin property owner");
        return 99;
    }
    ETrackedPropertyError ReadPropertyBatch(uint64_t,PropertyRead_t*,uint32_t) override {
        return TrackedProp_UnknownProperty;
    }
    ETrackedPropertyError WritePropertyBatch(uint64_t owner,PropertyWrite_t* batch,uint32_t n) override {
        check(owner==99 && n==1,"origin property write");
        const auto value=static_cast<const char*>(batch->pvBuffer);
        if (batch->prop==Prop_TrackingSystemName_String) lighthouse=!strcmp(value,"lighthouse");
        if (batch->prop==Prop_SerialNumber_String) serial=!strcmp(value,"PSVRP-LH-ORIGIN-1");
        return batch->eError=TrackedProp_Success;
    }
    const char* GetPropErrorNameFromEnum(ETrackedPropertyError) override { return ""; }
    bool TrackedDeviceAdded(const char* name,ETrackedDeviceClass cls,ITrackedDeviceServerDriver* d) override {
        if (strcmp(name,"PSVRP-LH-ORIGIN-1")) return Host::TrackedDeviceAdded(name,cls,d);
        check(!device,"duplicate origin registration");
        device=d;
        type=cls;
        return device->Activate(slot)==VRInitError_None;
    }
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& pose,uint32_t size) override {
        if (id!=slot) return Host::TrackedDevicePoseUpdated(id,pose,size);
        check(size==sizeof(pose) && device,"invalid origin update");
        ++updates;
        received=pose;
    }
};

void testOrigin(const wchar_t* mode,bool probe,ETrackedDeviceClass expected) {
    using namespace psvrp::alignment;
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",probe ? L"1" : L"0");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_ORIGIN",mode);
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"0");
    OriginHost host;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    Writer hmd;
    Reader reader;
    check(bridge.init(&host,&backend)==VRInitError_None,"origin test init");
    if (probe) check(hmd.open(true) && reader.open(GetCurrentProcessId()),"origin observer");
    {
        TestEvent request(L"Origin"),axis(L"OriginAxis");
        bridge.RunFrame();
        check(!host.device,"registered before capture");
        check(SetEvent(request.handle),"request origin");
        bridge.RunFrame();
        check(host.type==expected,"origin gating or class");
        if (expected==TrackedDeviceClass_Invalid) {
            bridge.Cleanup();
            return;
        }
        const auto& p=host.received;
        check(host.serial && host.lighthouse && host.device && host.updates==1,"origin identity");
        check(p.poseIsValid && p.deviceIsConnected && p.result==TrackingResult_Running_OK &&
            p.qRotation.w==1 && p.qWorldFromDriverRotation.w==1 && p.qDriverFromHeadRotation.w==1 &&
            p.vecPosition[0]==0 && p.vecPosition[1]==0 && p.vecPosition[2]==0,"origin pose");
        check(SetEvent(axis.handle),"axis offset");
        bridge.RunFrame();
        check(p.vecPosition[0]==.5 && p.qRotation.w==1 && p.poseIsValid,"axis pose");
        check(ResetEvent(request.handle) && ResetEvent(axis.handle),"end acquisition");
        bridge.RunFrame();
        bridge.RunFrame();
        check(!p.poseIsValid && !p.deviceIsConnected && host.updates==3,"disconnect exactly once");
        check(SetEvent(request.handle),"request again");
        bridge.RunFrame();
        check(p.deviceIsConnected && p.vecPosition[0]==0 && host.updates==4,"reconnection");
    }
    bridge.RunFrame();
    check(!host.received.deviceIsConnected && host.updates==5,"requester exit");
    check(!reader.published(OriginHost::slot) && reader.published(3),"origin leaked into physical snapshots");
    host.device->Deactivate();
    bridge.Cleanup();
}

void testControl() {
    using namespace psvrp::alignment;
    const auto pid=GetCurrentProcessId();
    Host host;
    host.inspecting=true;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    Writer hmd;
    Reader reader;
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"0");
    Receiver disabled;
    check(!disabled.open(),"automatic activation");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"1");
    check(bridge.init(&host,&backend)==VRInitError_None && hmd.open(true) && reader.open(pid),"control init");
    Sender writer;
    writer.connect(pid);
    bool refused=false;
    try { Sender other; other.connect(pid); }
    catch (const std::runtime_error&) { refused=true; }
    check(refused,"second command owner");
    const Matrix turn{{{0,0,1,.25},{0,1,0,.5},{-1,0,0,.75}}};
    auto denied=[&] {
        try { writer.submit(1ull<<3,turn); }
        catch (const std::runtime_error&) { return true; }
        return false;
    };
    check(denied(),"absent permit");
    TestEvent permit;
    check(denied(),"unsignalled permit");
    check(SetEvent(permit.handle),"grant permit");
    writer.submit(1ull<<3,turn);
    bridge.RunFrame();
    check(writer.accepted(),"missing proxy acknowledgement");
    writer.renew();
    auto raw=backend.index.GetPose();
    raw.vecWorldFromDriverTranslation[0]=1.;
    raw.qWorldFromDriverRotation={0,1,0,0};
    raw.vecVelocity[2]=1.23;
    raw.vecAngularVelocity[0]=4.56;
    raw.vecDriverFromHeadTranslation[1]=.007;
    raw.poseTimeOffset=-.003;
    auto checkRaw=[&](uint32_t id) {
        bridge.TrackedDevicePoseUpdated(id,raw,sizeof(raw));
        check(host.received.poseIsValid==raw.poseIsValid &&
              host.received.qWorldFromDriverRotation.x==raw.qWorldFromDriverRotation.x &&
              host.received.vecWorldFromDriverTranslation[0]==raw.vecWorldFromDriverTranslation[0],
              "unexpected change to passthrough pose");
    };
    checkRaw(7);
    bridge.TrackedDevicePoseUpdated(3,raw,sizeof(raw));
    auto before=reader.read(3);
    check(before && before->world[0]==1 && before->world[2]==-.75 && before->world[4]==1,"reimported output");
    const auto& p=host.received;
    check(p.vecWorldFromDriverTranslation[0]==-.5 && p.vecWorldFromDriverTranslation[1]==.5 &&
          p.vecWorldFromDriverTranslation[2]==-.25 && p.qWorldFromDriverRotation.w==0 &&
          std::abs(p.qWorldFromDriverRotation.x-std::sqrt(.5))<1e-12 &&
          std::abs(p.qWorldFromDriverRotation.z+std::sqrt(.5))<1e-12,"world transform order");
    check(p.qRotation.w==1 && p.vecPosition[0]==3./8 && p.vecVelocity[2]==1.23 &&
          p.vecAngularVelocity[0]==4.56 && p.vecDriverFromHeadTranslation[1]==.007 &&
          p.poseTimeOffset==-.003,"local pose changed");
    raw.result=TrackingResult_Running_OutOfRange;
    bridge.TrackedDevicePoseUpdated(3,raw,sizeof(raw));
    auto hidden=reader.read(3);
    check(hidden && !hidden->valid && p.poseIsValid && p.deviceIsConnected &&
          p.result==TrackingResult_Running_OutOfRange && p.vecWorldFromDriverTranslation[0]==-.5 &&
          std::abs(p.qWorldFromDriverRotation.z+std::sqrt(.5))<1e-12,
          "occluded pose should stay in corrected space but be ineligible for sampling");
    raw.poseIsValid=false;
    checkRaw(3);
    raw.poseIsValid=true;
    raw.deviceIsConnected=false;
    checkRaw(3);
    raw.deviceIsConnected=true;
    raw.result=TrackingResult_Running_OK;
    bridge.TrackedDevicePoseUpdated(3,raw,sizeof(raw));
    check(p.vecWorldFromDriverTranslation[0]==-.5 && p.result==TrackingResult_Running_OK,
          "recovered pose left corrected space");
    check(ResetEvent(permit.handle),"cancel permit");
    bridge.RunFrame();
    check(!writer.accepted(),"revoked permit retained");
    checkRaw(3);
    check(SetEvent(permit.handle),"reopen permit");
    bridge.RunFrame();
    checkRaw(3);
    writer.submit(1ull<<3,turn);
    bridge.RunFrame();
    check(writer.accepted(),"new command after cancellation");
    check(ResetEvent(permit.handle),"cancel before renew");
    refused=false;
    try { writer.renew(); }
    catch (const std::runtime_error&) { refused=true; }
    check(refused && !writer.accepted(),"renewed a revoked permit");
    writer.reset();
    checkRaw(3);
    bridge.Cleanup();
    check(!writer.accepted(),"ended lease retained");
}

struct StationHost final : Host {
    static constexpr uint32_t slot=9,other=10;
    unsigned updates=0,otherUpdates=0;
    DriverPose_t stationPose{},otherPose{};
    IVRServerDriverHost* disconnectDuringReplay=nullptr;
    void TrackedDevicePoseUpdated(uint32_t id,const DriverPose_t& pose,uint32_t size) override {
        if (id==other) {
            ++otherUpdates;
            otherPose=pose;
            return;
        }
        if (id!=slot) return Host::TrackedDevicePoseUpdated(id,pose,size);
        check(size==sizeof(pose),"station ABI");
        if (auto* source=std::exchange(disconnectDuringReplay,nullptr)) {
            DriverPose_t lost{};
            source->TrackedDevicePoseUpdated(id,lost,sizeof(lost));
        }
        ++updates;
        stationPose=pose;
    }
};

void testStaticStation() {
    using namespace psvrp::alignment;
    constexpr auto slot=StationHost::slot;
    constexpr uint64_t controller=1ull<<3,station=1ull<<slot;
    StationHost host;
    host.inspecting=true;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"1");
    Writer hmd;
    Reader reader;
    const auto pid=GetCurrentProcessId();
    check(bridge.init(&host,&backend)==VRInitError_None && hmd.open(true) && reader.open(pid),"station init");
    TestEvent permit;
    check(SetEvent(permit.handle),"station permit");
    Sender writer;
    writer.connect(pid);
    const Matrix turn{{{0,0,1,.25},{0,1,0,.5},{-1,0,0,.75}}};
    const Matrix half{{{-1,0,0,.5},{0,1,0,0},{0,0,-1,0}}};
    auto rejects=[&](uint64_t devices,uint64_t stations) {
        try { writer.submit(devices,turn,stations); }
        catch (const std::runtime_error&) { return true; }
        return false;
    };
    check(rejects(0,station) && rejects(1,station) && rejects(controller,1) && rejects(controller,controller),
          "station-only, HMD or overlapping targets accepted");
    Device base;
    base.Activate(slot);
    auto raw=base.GetPose();
    auto emit=[&] { backend.server->TrackedDevicePoseUpdated(slot,raw,sizeof(raw)); };
    auto expect=[&](unsigned count,double x,double z) {
        const auto& p=host.stationPose;
        check(host.updates==count && p.poseIsValid && p.deviceIsConnected &&
              p.vecWorldFromDriverTranslation[0]==x && p.vecWorldFromDriverTranslation[2]==z &&
              p.vecPosition[0]==raw.vecPosition[0],"incorrect static station refresh");
    };
    emit(); // A static station's only upstream pose may precede the command.
    expect(1,0,-.75);
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    expect(2,-.5,.75);
    writer.renew();
    bridge.RunFrame();
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    expect(2,-.5,.75); // No repeat on heartbeat or equivalent submission.
    writer.submit(controller,half,station);
    bridge.RunFrame();
    expect(3,.5,.75);
    check(host.stationPose.qWorldFromDriverRotation.y==1,"station rotation was compounded");
    writer.submit(controller,half);
    bridge.RunFrame();
    expect(4,0,-.75);
    const auto before=reader.read(slot);
    check(before && before->sequence==1 && before->world[2]==-.75,"replay leaked into diagnostics");
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    raw.vecWorldFromDriverTranslation[0]=1;
    emit();
    expect(6,-.5,-.25);
    writer.reset();
    bridge.RunFrame();
    expect(7,1,-.75);
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    check(ResetEvent(permit.handle),"revoke station permit");
    bridge.RunFrame();
    expect(9,1,-.75);
    check(SetEvent(permit.handle),"grant station permit");
    host.disconnectDuringReplay=backend.server;
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    writer.reset();
    bridge.RunFrame();
    const auto lost=reader.read(slot);
    check(host.updates==11 && !host.stationPose.deviceIsConnected && lost && !lost->valid &&
          lost->sequence==3,"replay overwrote newer disconnect");
    emit();
    raw.poseIsValid=false;
    emit();
    writer.submit(controller,turn,station);
    bridge.RunFrame();
    check(host.updates==13 && !host.stationPose.poseIsValid,"replayed an invalidated station pose");
    raw.poseIsValid=true;
    emit();
    expect(14,-.5,-.25);
    raw.result=TrackingResult_Running_OutOfRange;
    emit();
    expect(15,1,-.75);
    writer.reset();
    bridge.RunFrame();
    check(host.updates==15,"replayed an out-of-range station");
    writer.monitor(station,identity);
    bridge.RunFrame();
    check(host.updates==15,"monitor resurrected a lost station");
    raw.result=TrackingResult_Running_OK;
    emit();
    const auto sequence=reader.read(slot)->sequence;
    writer.monitor(station,turn);
    check(!writer.replayed(station,false),"premature replay acknowledgement");
    bridge.RunFrame();
    bridge.RunFrame();
    expect(17,1,-.75);
    check(writer.replayed(station,false) && reader.read(slot)->sequence==sequence,
          "monitor replay changed raw observation");
    bridge.Cleanup();
}

void testLevel(bool openhouse) {
    using namespace psvrp::alignment;
    constexpr auto slot=StationHost::slot,other=StationHost::other;
    constexpr uint64_t devices=1ull<<7,stations=(1ull<<slot)|(1ull<<other);
    StationHost host;
    host.inspecting=true;
    Backend backend(host);
    psvrp::lighthouse::Bridge bridge;
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"1");
    SetEnvironmentVariableW(L"PSVRP_OPENHOUSE_ROOM",openhouse ? L"1" : L"0");
    Writer hmd;
    Reader reader;
    const auto pid=GetCurrentProcessId();
    check(bridge.init(&host,&backend)==VRInitError_None && hmd.open(true) && reader.open(pid),"level init");
    TestEvent permit;
    check(SetEvent(permit.handle),"level permit");
    Sender sender;
    sender.connect(pid);
    // Rotate about a non-zero point, with an independently rotated base
    // and a non-commuting anchor correction.
    const Matrix base{{{0,0,1,.35},{0,1,0,1.5},{-1,0,0,-.2}}};
    const Matrix command{{{0,0,-1,2},{0,1,0,-1},{1,0,0,.75}}};
    const auto tilt=[&](double angle) {
        const auto c=std::cos(angle),s=std::sin(angle);
        Matrix turn{{{1,0,0,0},{0,c,-s,0},{0,s,c,0}}};
        auto point=identity;
        for (int i=0;i<3;++i) point[i][3]=base[i][3];
        return compose(point,compose(turn,inverse(point)));
    };
    const auto make=[](const Matrix& world,const Matrix& body) {
        DriverPose_t p{};
        p.qWorldFromDriverRotation=rotation(world);
        p.qRotation=rotation(body);
        p.qDriverFromHeadRotation.w=1.;
        for (int i=0;i<3;++i) {
            p.vecWorldFromDriverTranslation[i]=world[i][3];
            p.vecPosition[i]=body[i][3];
        }
        p.poseIsValid=p.deviceIsConnected=true;
        p.result=TrackingResult_Running_OK;
        return p;
    };
    auto send=[&](uint32_t id,const DriverPose_t& pose) {
        backend.server->TrackedDevicePoseUpdated(id,pose,sizeof(pose));
    };
    auto same=[](const Matrix& a,const Matrix& b) { return closePose(a,b,1e-9,1e-7); };
    auto world=[](const DriverPose_t& p) {
        const auto& q=p.qWorldFromDriverRotation;
        const auto& t=p.vecWorldFromDriverTranslation;
        const double values[]{t[0],t[1],t[2],q.w,q.x,q.y,q.z};
        return fromPose(values);
    };
    auto effective=[&](const Matrix& expected) {
        auto actual=sender.effective();
        check(actual && same(*actual,expected),"incorrect level feedback");
    };
    for (uint32_t id : {7u,42u,64u}) {
        bool refused=false;
        try { sender.submit(devices,command,stations,{id,base}); }
        catch (const std::runtime_error&) { refused=true; }
        check(refused,"accepted origin outside the physical station mask");
    }
    const auto first=tilt(4.72*std::numbers::pi/180.);
    auto secondBase=identity;
    secondBase[2][3]=-3;
    send(slot,make(first,base));
    send(other,make(first,secondBase));
    sender.submit(devices,command,stations,{slot,base});
    check(!sender.effective(),"effective without ACK");
    bridge.RunFrame();
    if (!openhouse) {
        effective(command);
        check(same(world(host.stationPose),compose(command,first)),"levelled a stock driver");
        bridge.Cleanup();
        return;
    }
    effective(compose(command,inverse(first)));
    check(same(world(host.stationPose),command) && same(world(host.otherPose),command),
          "cached origin ignored when applying the command");
    send(7,make(first,identity));
    check(same(world(host.received),command),"tracker did not follow the levelled room");
    auto diagnostic=reader.read(slot);
    check(diagnostic && diagnostic->sequence==1 && same(fromPose(diagnostic->world),first),
          "level compensation leaked into upstream station observations");

    // The physical solver can change the body part of the transform too.
    const auto next=tilt(-.04);
    const auto corrected=compose(command,inverse(next));
    send(slot,make(identity,compose(next,base)));
    effective(corrected);
    send(7,make(next,identity));
    check(same(world(host.received),command),"did not update tilt on the pose thread");
    const auto count=host.otherUpdates;
    bridge.RunFrame();
    check(host.otherUpdates==count+1 && same(world(host.otherPose),compose(corrected,first)),
          "static secondary model did not refresh after origin update");
    secondBase[2][3]+=.12;
    send(other,make(next,secondBase));
    check(host.otherPose.vecPosition[2]==secondBase[2][3] && same(world(host.otherPose),command),
          "absorbed a relative station move");
    auto moved=base;
    moved[0][3]+=.02;
    send(slot,make(identity,moved));
    effective(corrected);
    check(host.stationPose.vecPosition[0]==moved[0][3],"origin translation hidden");
    send(slot,make(tilt(.2),base));
    effective(corrected);
    auto lost=make(identity,base);
    lost.poseIsValid=lost.deviceIsConnected=false;
    send(slot,lost);
    bridge.RunFrame();
    effective(corrected);
    check(!host.stationPose.poseIsValid,"invalid reference replayed");
    sender.submit(devices,command,stations,{slot,base});
    check(!sender.effective(),"read previous ACK during resubmission");
    bridge.RunFrame();
    effective(corrected);
    sender.submit(devices,corrected,1ull<<other);
    bridge.RunFrame();
    send(slot,make(identity,base));
    effective(corrected);
    check(same(world(host.stationPose),identity),"removed origin was still corrected");
    sender.submit(devices,command,stations,{slot,base});
    bridge.RunFrame();
    effective(command);
    // A real change of yaw must pass through unchanged.
    const double c=std::cos(.04),s=std::sin(.04);
    auto yawed=compose(Matrix{{{c,0,s,0},{0,1,0,0},{-s,0,c,0}}},base);
    for (int i=0;i<3;++i) yawed[i][3]=base[i][3];
    send(slot,make(identity,yawed));
    effective(command);
    send(slot,make(first,base));
    effective(compose(command,inverse(first)));
    sender.reset();
    bridge.RunFrame();
    check(!sender.effective() && same(world(host.stationPose),first) && same(world(host.otherPose),next),
          "reset left a static model levelled");
    bridge.Cleanup();
    SetEnvironmentVariableW(L"PSVRP_OPENHOUSE_ROOM",nullptr);
}

void testExpiry() {
    using namespace psvrp::alignment;
    Receiver target;
    Sender sender;
    check(target.open(),"open fresh command mapping");
    sender.connect(GetCurrentProcessId());
    TestEvent permit;
    check(SetEvent(permit.handle),"grant permit for expiry test");
    const Matrix half{{{-1,0,0,.5},{0,1,0,0},{0,0,-1,0}}};
    sender.submit(1ull<<7,half);
    check(ResetEvent(permit.handle),"cancel pending command");
    target.poll();
    check(SetEvent(permit.handle),"grant fresh permit");
    target.poll();
    check(!sender.accepted(),"cancelled pending command replayed");
    constexpr uint64_t station=1ull<<9;
    sender.submit(1ull<<7,half,station);
    check(target.poll()==station,"no static station on apply");
    Device d;
    d.Activate(7);
    auto input=d.GetPose(),out=input;
    check(target.corrected(7,input,sizeof(input),out) && out.qWorldFromDriverRotation.y==1,"half turn");
    check(target.poll(GetTickCount64()+leaseMs)==station,"no station restore on expiry");
    check(!target.corrected(7,input,sizeof(input),out) && !sender.accepted(),"expired lease");
    check(!target.poll(),"repeated an expired station refresh");
    check(!target.corrected(7,input,sizeof(input),out),"expired version reactivated");
}

void testManualLease() {
    using namespace psvrp::alignment;
    Receiver target;
    check(target.open(),"open manual control mapping");
    {
        Sender sender;
        sender.connect(GetCurrentProcessId());
        sender.pinPhysical(7);
        const auto first=target.physicalPin(7,true);
        check(first && !target.physicalPin(3,true) && !sender.confirmedPin(),"unconfirmed or wrong hand");
        target.publishedPin(first);
        check(sender.confirmedPin()==first && !sender.accepted(),"manual pin authorized a correction");
        sender.pinPhysical(3);
        target.publishedPin(first);
        check(!sender.confirmedPin() && !target.physicalPin(7,true),"old publication acknowledged new hand");
        target.publishedPin(target.physicalPin(3,true));
        check(sender.confirmedPin()!=0,"second pin");
        Sleep(static_cast<DWORD>(manualLeaseMs+20));
        check(!sender.confirmedPin() && !target.physicalPin(3,true),"lost heartbeat left a hand pinned");
        sender.pinPhysical(3);
        check(!sender.confirmedPin() && target.physicalPin(3,true),"expired pin reused old acknowledgement");
        sender.reset();
        check(!target.physicalPin(3,true),"reset kept manual control");
        sender.pinPhysical(3);
    }
    check(!target.physicalPin(3,true),"agent exit kept manual control");
}
} // namespace

int main() try {
    for (const auto key:psvrp::controllers::serialKeys) SetEnvironmentVariableW(key,nullptr);
    for (const auto key:psvrp::controllers::profileKeys) SetEnvironmentVariableW(key,nullptr);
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
    testObservation();
    testControl();
    testStaticStation();
    testLevel(false);
    testLevel(true);
    testExpiry();
    testManualLease();
    testOrigin(L"1",false,TrackedDeviceClass_Invalid);
    testOrigin(nullptr,true,TrackedDeviceClass_Invalid);
    testOrigin(L"1",true,TrackedDeviceClass_TrackingReference);
    testOrigin(L"tracker",true,TrackedDeviceClass_Invalid);
    std::puts("PASS Lighthouse proxy: identity, poses, input, observer, leased correction and virtual origin");
    return 0;
} catch (const std::exception& error) {
    std::fprintf(stderr,"Lighthouse proxy test: %s\n",error.what());
    return 1;
}
