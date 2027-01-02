#include "../lighthouse-proxy/bridge.h"
#include "aadt_profile.hpp"
#include <bit>
#include <fstream>
#include <map>
#include <deque>
#include <string>

namespace {
using namespace vr;
using namespace psvrp;
void require(bool ok,const char* message) { if (!ok) throw std::runtime_error(message); }
#include "driver_host.h"

struct Server : Host {
    std::map<std::string,uint32_t> ids;
    std::map<uint32_t,ITrackedDeviceServerDriver*> devices;
    std::map<uint32_t,DriverPose_t> poses;
    std::map<std::pair<uint64_t,int>,std::string> strings;
    std::map<std::pair<uint64_t,std::string>,uint64_t> components;
    std::map<uint64_t,float> values;
    std::map<uint64_t,unsigned> presses;
    std::map<uint64_t,HmdMatrix34_t> offsets;
    std::map<uint64_t,HmdMatrix34_t> beams;
    std::deque<VREvent_t> events;
    std::map<uint64_t,std::string> nativeSerials;
    unsigned partial=0;
    void* GetGenericInterface(const char* name,EVRInitError* error) override {
        if (!std::strcmp(name,"IVRDriverInput_004")) {
            if (error) *error=VRInitError_None;
            return static_cast<IVRDriverInput*>(this);
        }
        return Host::GetGenericInterface(name,error);
    }
    ETrackedPropertyError ReadPropertyBatch(uint64_t owner,PropertyRead_t* v,uint32_t count) override {
        if (count!=1 || v->prop!=Prop_SerialNumber_String || !nativeSerials.contains(owner))
            return Host::ReadPropertyBatch(owner,v,count);
        const auto& serial=nativeSerials.at(owner);
        require(v->unBufferSize>serial.size(),"serial buffer");
        v->unTag=k_unStringPropertyTag;
        v->unRequiredBufferSize=uint32_t(serial.size()+1);
        std::memcpy(v->pvBuffer,serial.c_str(),v->unRequiredBufferSize);
        return v->eError=TrackedProp_Success;
    }
    bool TrackedDeviceAdded(const char* serial,ETrackedDeviceClass,ITrackedDeviceServerDriver* d) override {
        const uint32_t slot=uint32_t(ids.size()+1);
        require(ids.emplace(serial,slot).second,"duplicate registration");
        devices[slot]=d;
        return d->Activate(slot)==VRInitError_None;
    }
    void TrackedDevicePoseUpdated(uint32_t slot,const DriverPose_t& p,uint32_t size) override {
        require(size==sizeof(p) && slot && slot<=devices.size(),"slot");
        poses[slot]=p;
    }
    bool PollNextEvent(VREvent_t* event,uint32_t) override {
        if (events.empty()) return false;
        *event=events.front();
        events.pop_front();
        return true;
    }
    ETrackedPropertyError WritePropertyBatch(uint64_t owner,PropertyWrite_t* v,uint32_t count) override {
        for (uint32_t i=0;i<count;++i) if (v[i].prop==beam::tip) {
            require(v[i].unTag==k_unHmdMatrix34PropertyTag && v[i].unBufferSize==sizeof(HmdMatrix34_t),"beam type");
            beams[owner]=*static_cast<HmdMatrix34_t*>(v[i].pvBuffer);
        }
        for (uint32_t i=0;i<count;++i) if (v[i].unTag==k_unStringPropertyTag)
            strings[{owner,v[i].prop}]=static_cast<const char*>(v[i].pvBuffer);
        return Host::WritePropertyBatch(owner,v,count);
    }
    EVRInputError component(uint64_t owner,const char* path,uint64_t* out) {
        *out=100+components.size();
        require(components.emplace(std::make_pair(owner,path),*out).second,"component recreated");
        return VRInputError_None;
    }
    EVRInputError CreateBooleanComponent(uint64_t p,const char* s,uint64_t* h) override { return component(p,s,h); }
    EVRInputError CreateHapticComponent(uint64_t p,const char* s,uint64_t* h) override { return component(p,s,h); }
    EVRInputError CreatePoseComponent(uint64_t p,const char* s,uint64_t* h) override { return component(p,s,h); }
    EVRInputError CreateScalarComponent(uint64_t p,const char* s,uint64_t* h,EVRScalarType,EVRScalarUnits) override {
        return component(p,s,h);
    }
    EVRInputError UpdateBooleanComponent(uint64_t h,bool v,double) override {
        if (v && !values[h]) ++presses[h];
        values[h]=float(v);
        return VRInputError_None;
    }
    EVRInputError UpdateScalarComponent(uint64_t h,float v,double) override { values[h]=v; return VRInputError_None; }
    EVRInputError UpdatePoseComponent(uint64_t h,const HmdMatrix34_t* m,double) override {
        offsets[h]=*m;
        return VRInputError_None;
    }
    EVRInputError CreateSkeletonComponent(uint64_t p,const char* s,const char*,const char*,EVRSkeletalTrackingLevel level,
                                         const VRBoneTransform_t*,uint32_t,uint64_t* h) override {
        require(level==VRSkeletalTracking_Partial,"unstable fidelity");
        ++partial;
        return component(p,s,h);
    }
    EVRInputError UpdateSkeletonComponent(uint64_t h,EVRSkeletalMotionRange,const VRBoneTransform_t* b,uint32_t n) override {
        require(n==31,"bone count");
        values[h]=b[0].position.v[3];
        return VRInputError_None;
    }
};

struct Device final : ITrackedDeviceServerDriver {
    uint32_t id{},starts{},stops{};
    IVRProperties* props{};
    IVRDriverInput* input{};
    uint64_t button{},haptic{},trigger{};
    EVRInitError Activate(uint32_t slot) override {
        id=slot; ++starts;
        if (props) {
            const auto c=props->TrackedDeviceToPropertyContainer(id);
            CVRPropertyHelpers p(props);
            p.SetStringProperty(c,Prop_RenderModelName_String,"stock");
            p.SetStringProperty(c,Prop_InputProfilePath_String,"stock profile");
            p.SetStringProperty(c,Prop_ManufacturerName_String,"real device");
            require(!input->CreateBooleanComponent(c,"/input/a/click",&button),"button");
            require(!input->CreateScalarComponent(c,"/input/trigger/value",&trigger,
                VRScalarType_Absolute,VRScalarUnits_NormalizedOneSided),"trigger");
            require(!input->CreateHapticComponent(c,"/output/haptic",&haptic),"actuator");
        }
        return VRInitError_None;
    }
    void Deactivate() override { ++stops; }
    void EnterStandby() override {}
    void* GetComponent(const char*) override { return this; }
    void DebugRequest(const char*,char*,uint32_t) override {}
    DriverPose_t GetPose() override { return {}; }
};

struct Backend : IServerTrackedDeviceProvider {
    IVRServerDriverHost* server{};
    Device left,right,tracker;
    EVRInitError Init(IVRDriverContext* ctx) override {
        left.props=right.props=static_cast<IVRProperties*>(ctx->GetGenericInterface(IVRProperties_Version));
        left.input=right.input=static_cast<IVRDriverInput*>(ctx->GetGenericInterface(IVRDriverInput_Version));
        server=static_cast<IVRServerDriverHost*>(ctx->GetGenericInterface(IVRServerDriverHost_Version));
        require(server->TrackedDeviceAdded("LHR-01234567",TrackedDeviceClass_Controller,&left),"left attach");
        require(server->TrackedDeviceAdded("TRACKER",TrackedDeviceClass_GenericTracker,&tracker),"tracker attach");
        return VRInitError_None;
    }
    void Cleanup() override {}
    const char* const* GetInterfaceVersions() override { return k_InterfaceVersions; }
    void RunFrame() override {}
    bool ShouldBlockStandbyMode() override { return false; }
    void EnterStandby() override {}
    void LeaveStandby() override {}
};

void learnControllers(bool fused,bool unmatchedOnly=false) {
    namespace fs=std::filesystem;
    const auto folder=fs::temp_directory_path()/("psvrp-observe-"+std::to_string(GetCurrentProcessId())+
        (fused?"-fused":"-plain")+"-"+std::to_string(GetTickCount64()));
    require(fs::create_directory(folder),"fresh observation directory");
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEARN",folder.c_str());
    SetEnvironmentVariableW(L"PSVRP_FUSION_UNMATCHED_ONLY",unmatchedOnly?L"1":nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT",fused?L"LHR-01234567":nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT_PROFILE",fused?L"index":nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT",nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_ROUTES",nullptr);
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"0");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"0");
    Server host;
    Backend backend;
    lighthouse::Bridge proxy;
    // The fused side only has its configured mapping. Ordinary controllers
    // can be identified by a container read or by a later native write.
    if (!fused) host.nativeSerials[21]="lhr-01234567";
    require(!proxy.init(&host,&backend),"learning init");
    require(proxy.pulse(nullptr,nullptr,0,fusion::query)==unsigned(fused),"learning altered mask");
    require(host.strings.at({21,Prop_InputProfilePath_String})==
            (fused?"{indexcontroller}/input/index_controller_profile.json":"stock profile"),
            "learning changed property forwarding");
    auto* old=static_cast<IVRDriverInput*>(proxy.GetGenericInterface("IVRDriverInput_004"));
    auto& extra=backend.right;
    extra.input=old;
    require(backend.server->TrackedDeviceAdded("lhr-aabbCCdd",TrackedDeviceClass_Controller,&extra),"legacy device");
    const auto c=extra.props->TrackedDeviceToPropertyContainer(extra.id);
    CVRPropertyHelpers p(extra.props);
    p.SetStringProperty(c,Prop_SerialNumber_String,"LHR-AABBCCDD");
    p.SetStringProperty(c,Prop_ControllerType_String,"sample");
    p.SetStringProperty(c,Prop_ModelNumber_String,"sample model");
    p.SetStringProperty(c,Prop_RegisteredDeviceType_String,"example/device_LHR-AABBCCDD");
    p.SetStringProperty(c,Prop_ResourceRoot_String,"sample_root");
    p.SetInt32Property(c,Prop_ControllerRoleHint_Int32,TrackedControllerRole_RightHand);
    p.SetInt32Property(c,Prop_Axis4Type_Int32,k_eControllerAxis_Trigger);
    p.SetStringProperty(c,Prop_TrackingSystemName_String,"do-not-save");
    p.SetStringProperty(c,Prop_ModelNumber_String,"bad\tfield\n");
    uint64_t axis{},skeleton{},pose{};
    require(!old->CreateScalarComponent(c,"/input/pad/x",&axis,VRScalarType_Absolute,
            VRScalarUnits_NormalizedTwoSided) && !old->CreateSkeletonComponent(c,"/input/skeleton/right",
            "/skeleton/hand/right","/pose/raw",VRSkeletalTracking_Partial,nullptr,0,&skeleton) &&
            !old->CreatePoseComponent(c,"/pose/ignore",&pose),"legacy passthrough components");
    require(!old->UpdateScalarComponent(axis,.123456f,0) && host.values.at(axis)==.123456f,
            "legacy passthrough update");
    Device tracker;
    tracker.props=backend.left.props;
    tracker.input=backend.left.input;
    host.nativeSerials[24]="LHR-3210ABCD";
    require(backend.server->TrackedDeviceAdded("LHR-3210ABCD",TrackedDeviceClass_GenericTracker,&tracker),
            "tracker passthrough");
    p.SetStringProperty(24,Prop_SerialNumber_String,"LHR-3210ABCD");
    const auto read=[&](const char* file) {
        std::ifstream stream(folder/file,std::ios::binary);
        require(stream.good(),"missing observation");
        return std::string(std::istreambuf_iterator<char>(stream),{});
    };
    // A session need not wind down for the collector to see the device.
    // An update after the first complete file replaces, never appends.
    const auto deadline=GetTickCount64()+3000;
    while (!fs::exists(folder/(unmatchedOnly?"LHR-AABBCCDD.tsv":"LHR-01234567.tsv")) && GetTickCount64()<deadline) Sleep(10);
    if (!unmatchedOnly) require(read("LHR-01234567.tsv").find("property\tmanufacturer\treal device\n")!=std::string::npos,
            "snapshot unavailable before cleanup");
    p.SetStringProperty(21,Prop_ManufacturerName_String,"updated device");
    proxy.Cleanup();
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEARN",nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_UNMATCHED_ONLY",nullptr);
    if (unmatchedOnly) {
        require(!fs::exists(folder/"LHR-01234567.tsv"),"a preset controller entered the learning cache");
    } else {
        const auto left=read("LHR-01234567.tsv");
        require(left.starts_with("PSVRP_OBS_V1\tLHR-01234567\n") &&
                left.find("property\tprofile\tstock profile\n")!=left.npos &&
                left.find("property\trender\tstock\n")!=left.npos &&
                left.find("property\tmanufacturer\tupdated device\n")!=left.npos &&
                left.find("component\tbutton\t/input/a/click\n")!=left.npos &&
                left.find("component\tscalar\t/input/trigger/value\n")!=left.npos &&
                left.find("component\thaptic\t/output/haptic\n")!=left.npos &&
                std::count(left.begin(),left.end(),'\n')==7,"learned synthetic input or missed native metadata");
    }
    const auto right=read("LHR-AABBCCDD.tsv");
    require(right.starts_with("PSVRP_OBS_V1\tLHR-AABBCCDD\n") &&
            right.find("property\ttype\tsample\n")!=right.npos &&
            right.find("property\tmodel\tsample model\n")!=right.npos &&
            right.find("property\trole\t2\n")!=right.npos &&
            right.find("property\taxis4\t3\n")!=right.npos &&
            right.find("component\taxis\t/input/pad/x\n")!=right.npos &&
            right.find("component\tskeleton\t/input/skeleton/right\t1\n")!=right.npos &&
            right.find("do-not-save")==right.npos && right.find("bad")==right.npos &&
            right.find("ignore")==right.npos && right.find("123456")==right.npos,"legacy observation contract");
    fs::remove(folder/"LHR-01234567.tsv");
    fs::remove(folder/"LHR-AABBCCDD.tsv");
    require(fs::is_empty(folder) && fs::remove(folder),"tracker or temporary file left behind");
}

void learningUnavailable() {
    namespace fs=std::filesystem;
    const auto file=fs::temp_directory_path()/("psvrp-blocked-"+std::to_string(GetCurrentProcessId())+
        "-"+std::to_string(GetTickCount64()));
    const auto blocker=CreateFileW(file.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,
                                   FILE_ATTRIBUTE_TEMPORARY|FILE_FLAG_DELETE_ON_CLOSE,nullptr);
    require(blocker!=INVALID_HANDLE_VALUE,"temporary blocker");
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT",nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEARN",file.c_str());
    Server host;
    Backend backend;
    lighthouse::Bridge proxy;
    host.nativeSerials[21]="LHR-01234567";
    require(!proxy.init(&host,&backend),"unwritable learning directory broke initialization");
    auto& device=backend.left;
    require(!device.input->UpdateBooleanComponent(device.button,true,0) && host.values.at(device.button)==1,
            "unwritable directory broke native input");
    proxy.Cleanup();
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEARN",nullptr);
    CloseHandle(blocker);
}

void focusTransitions() {
    LaserFocus focus;
    LaserSource state[2]{};
    fusion::LaserControl control[2]{};
    uint64_t now=0;
    const auto update=[&](int visibility=fusion::unchanged) { focus.update(state,now+=20,visibility,control); };
    state[0].eye=state[1].eye=true;
    update(1);
    require(control[1].owner && !control[0].owner,"default owner");
    state[0].eye=false;
    update();
    state[0].held=true;
    update();
    require(control[1].owner,"invalid physical pose stole focus");
    state[0].tip=true;
    update();
    require(control[0].owner && control[0].claim,"pickup after initial pose");
    state[1].gesture=routes::Index;
    update();
    const auto packed=control[0].pack(0)|control[1].pack(1)|0x0102u;
    auto cmd=fusion::LaserControl::unpack(packed,1);
    const auto other=fusion::LaserControl::unpack(packed,0);
    require(other.managed && other.menu && !other.owner && !other.capture,"left mixed command leaked");
    require(cmd.managed && cmd.claim && cmd.owner && cmd.settling && cmd.capture==routes::Index,
            "ordinary right hand in a left-only fusion");
    state[0]={};
    update();
    state[0].held=state[0].tip=state[0].trigger=true;
    state[0].press=1;
    update();
    require(control[1].owner && !control[0].claim && !control[0].trigger,"trigger interrupted pinch");
    state[1].gesture=0;
    update();
    require(control[0].owner && !control[0].trigger,"delayed pickup must not replay a click");
    state[0].trigger=false;
    update();
    state[0].trigger=true;
    ++state[0].press;
    update();
    require(control[0].trigger,"trigger on current owner");
    state[1].gesture=routes::Lock;
    update();
    require(control[0].trigger && !control[1].capture,"scroll interrupted Index drag");
    update(0);
    update(1);
    require(!control[0].trigger && !control[1].capture,"stale press across Dashboard close");
}

void dualLaser(const wchar_t* name,routes::Snapshot& route) {
    // Exercise the standalone proxy path without an alignment agent.
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"0");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"0");
    Server host;
    Backend backend;
    lighthouse::Bridge proxy;
    route={0,routes::magic,1,sizeof(route),10};
    route.slots[0]={"psvrp_pinch",routes::Right,routes::Button,routes::Index,1,{}};
    route.slots[1]={"psvrp_scroll_lock",routes::Right,routes::Button,routes::Lock,1,{}};
    route.slots[2]={"psvrp_move",routes::Right,routes::Joystick,0,0,{}};
    route.slots[3]={"psvrp_left_pinch",routes::Left,routes::Button,routes::Index,1,{}};
    route.slots[4]={"psvrp_left_scroll_lock",routes::Left,routes::Button,routes::Lock,1,{}};
    route.slots[5]={"psvrp_left_move",routes::Left,routes::Joystick,0,0,{}};
    route.slots[6]={"psvrp_left_strength",routes::Left,routes::Trigger,0,1,{}};
    route.slots[7]={"psvrp_strength",routes::Right,routes::Trigger,0,1,{}};
    route.slots[8]={"psvrp_ring_pinch",routes::Right,routes::PinchTrigger,0,0,{}};
    route.slots[9]={"psvrp_index_pinch",routes::Left,routes::PinchStick,0,0,{}};
    require(route.validLayout(),"composite pinch routes");
    require(!proxy.init(&host,&backend,name),"dual laser init");
    auto& left=backend.left;
    auto& right=backend.right;
    require(backend.server->TrackedDeviceAdded("LHR-89ABCDEF",TrackedDeviceClass_Controller,&right),
            "dual laser right attach");
    const auto claimL=host.components.at({21,"/input/psvrp_claim/click"});
    const auto optical=host.components.at({22,"/input/psvrp_optical/click"});
    const auto held=host.components.at({22,"/input/psvrp_held/click"});
    const auto rawL=host.components.at({21,"/input/psvrp_index_pinch/click"});
    const auto middleL=host.components.at({21,"/input/psvrp_middle_pinch/click"});
    const auto rawR=host.components.at({22,"/input/psvrp_index_pinch/click"});
    const auto middleR=host.components.at({22,"/input/psvrp_middle_pinch/click"});
    const auto strengthL=host.components.at({21,"/input/psvrp_left_strength/value"});
    const auto strengthR=host.components.at({22,"/input/psvrp_strength/value"});
    const auto claimR=host.components.at({22,"/input/psvrp_claim/click"});
    const auto aimL=host.components.at({21,"/pose/psvrp_gaze"});
    const auto aimR=host.components.at({22,"/pose/psvrp_gaze"});
    const auto clickL=host.components.at({21,"/input/psvrp_left_pinch/click"});
    const auto clickR=host.components.at({22,"/input/psvrp_pinch/click"});
    const auto lockL=host.components.at({21,"/input/psvrp_left_scroll_lock/click"});
    const auto xL=host.components.at({21,"/input/psvrp_smooth/x"});
    const auto yL=host.components.at({21,"/input/psvrp_smooth/y"});
    const auto stepL=host.components.at({21,"/input/psvrp_steps/y"});

    hands::Snapshot frame{};
    frame.flags=hands::head_valid|hands::gaze_valid;
    frame.rotation[3]=frame.gaze_rotation[3]=1;
    frame.gaze_in_head[2]=-1;
    for (int i=0;i<2;++i) {
        frame.hands[i].valid=0x03ffffff;
        for (auto& joint:frame.hands[i].joints) joint={i ? .25f : -.25f,0,-.35f,0,0,0,1};
    }
    // Bring the synthetic optical samples up to the real backend's clock
    // before sending any physical poses. No sleeps or live hardware.
    const auto start=GetTickCount64();
    auto now=start-1800;
    const auto tick=[&](uint64_t dt=20,int visibility=fusion::unchanged) {
        now+=dt;
        frame.tick_ms=now;
        frame.sample_ns+=dt*1'000'000;
        frame.gaze_ns=frame.pose_ns=frame.sample_ns;
        route.pose_id=++frame.pose_id;
        route.pinches[0]=uint8_t(route.capture(routes::Left));
        route.pinches[1]=uint8_t(route.capture(routes::Right));
        return proxy.pulse(&frame,&route,now,frame.pose_id==1?1:visibility);
    };
    auto& pinchL=route.slots[3].values[0];
    auto& pinchR=route.slots[0].values[0];
    require(tick()==0x0101 && host.values[claimR] && !host.values[claimL] &&
            host.offsets[aimR].m[0][3]==-.25f,"default right gaze laser");
    require(!host.beams.at(21).m[2][2] && !host.beams.at(22).m[2][2],"gaze must not draw a beam");
    for (int i=0;i<4;++i) tick();
    pinchL=routes::Index;
    tick();
    require(host.values[optical] && !host.values[held] && host.values[rawL],"independent optical press");
    require(host.values[claimL] && !host.values[claimR] && !host.values[clickL] && !host.values[clickR] &&
            host.offsets[aimL].m[0][3]==.25f,"left pinch did not claim and click with the left palm");
    tick();
    tick();
    require(host.values[clickL] && host.presses[clickL]==1,"left transfer swallowed first click");
    pinchR=1;
    for (int tip:{5,10}) frame.hands[0].joints[tip].x+=.03f;
    tick();
    require(host.values[clickL] && !host.values[clickR] && host.presses[claimR]==1 &&
            std::abs(host.offsets[aimL].m[0][2])>.01f,"right pinch interrupted left drag");
    pinchL=0;
    tick();
    tick();
    require(!host.values[clickL] && !host.presses[clickR] && host.presses[claimR]==1,
            "a held losing pinch took over on drag release");
    pinchR=0;
    for (int i=0;i<4;++i) tick();
    pinchR=1;
    tick();
    require(!host.values[clickR] && host.values[claimR],"right claim must precede click");
    tick();
    tick();
    require(host.presses[claimR]==2 && host.values[clickR] && !host.values[clickL],
            "right repinch did not regain the laser");
    tick();
    pinchR=0;
    for (int i=0;i<4;++i) tick();
    auto& move=route.slots[5];
    auto& turn=route.slots[2];
    const auto moveX=host.components.at({21,"/input/thumbstick/x"});
    const auto moveY=host.components.at({21,"/input/thumbstick/y"});
    const auto turnX=host.components.at({22,"/input/thumbstick/x"});
    const auto turnY=host.components.at({22,"/input/thumbstick/y"});
    route.slots[4].values[0]=1;
    move.active=1;
    move.values[0]=.25f;
    move.values[1]=-.5f;
    tick();
    tick();
    require(host.values[lockL] && host.values[xL]==.25f*(20.f/90) && host.values[yL]==-.5f*(20.f/90) &&
            !host.values[clickL] && !host.values[clickR],"left scroll capture or axes");
    for (int i=0;i<11;++i) tick();
    require(!host.values[stepL],"unexpected early step");
    tick();
    require(host.values[stepL]==-1.f,"missing scroll step");
    require(!host.values[moveX] && !host.values[moveY],"Dashboard scroll reached the game");
    tick(20,0);
    require(!host.values[host.components.at({21,"/input/psvrp_left_move/y"})],"Dashboard close leaked held scroll into movement");
    require(host.values[middleL] && !host.values[rawL],"independent middle pinch after Dashboard close");
    route.slots[4].values[0]=0;
    move.active=0;
    tick();
    frame.flags=hands::head_valid;
    // App bindings copied from the virtual hands use the fused devices'
    // independent raw edges, even without gaze and with the Dashboard closed.
    pinchL=pinchR=1;
    route.slots[1].values[0]=1;
    route.slots[6].values[0]=.75f;
    route.slots[7].values[0]=.5f;
    tick();
    require(host.values[rawL] && host.values[rawR] && !host.values[middleL] && host.values[middleR] &&
            host.values[strengthL]==.75f && host.values[strengthR]==.5f,"game pinch components on Index");
    pinchL=pinchR=route.slots[1].values[0]=0;
    route.slots[6].values[0]=route.slots[7].values[0]=0;
    tick();
    require(!host.values[rawL] && !host.values[rawR] && !host.values[middleR] &&
            !host.values[strengthL] && !host.values[strengthR],"game pinch release");
    auto& ring=route.slots[8];
    auto& index=route.slots[9];
    ring.active=index.active=1;
    ring.values[0]=ring.values[1]=index.values[0]=index.values[1]=1;
    ring.values[2]=index.values[2]=.8f;
    index.values[3]=.6f;
    index.values[4]=-.2f;
    tick();
    const auto value=[&](int hand,const char* path){return host.values[host.components.at({hand,path})];};
    require(value(22,"/input/psvrp_right_ring_pinch/click") &&
            value(22,"/input/psvrp_right_ring_pinch/value")==.8f &&
            value(21,"/input/psvrp_left_index_pinch/click") &&
            value(21,"/input/psvrp_left_index_pinch/x")==.6f,"hand specific pinch handles");
    require(value(22,"/input/psvrp_ring_pinch/click") && value(22,"/input/psvrp_ring_pinch/touch") &&
            value(22,"/input/psvrp_ring_pinch/value")==.8f &&
            value(21,"/input/psvrp_index_pinch/force")==.8f &&
            value(21,"/input/psvrp_index_pinch/x")==.6f &&
            value(21,"/input/psvrp_index_pinch/y")==-.2f,"composite pinch values");
    ring.active=index.active=0;
    tick();
    require(!value(22,"/input/psvrp_ring_pinch/click") && !value(22,"/input/psvrp_ring_pinch/value") &&
            !value(21,"/input/psvrp_index_pinch/x"),"composite release");
    move.active=turn.active=1;
    turn.values[0]=-.8f;
    turn.values[1]=.1f;
    tick();
    const auto handX=host.components.at({21,"/input/psvrp_left_move/x"});
    const auto handY=host.components.at({21,"/input/psvrp_left_move/y"});
    const auto handTurn=host.components.at({22,"/input/psvrp_move/x"});
    require(host.values[handX]==.25f && host.values[handY]==-.5f &&
            host.values[handTurn]==-.8f,"independent gesture axes without gaze");
    require(!host.values[moveX] && !host.values[moveY] && !host.values[turnX] && !host.values[turnY],
            "hand movement must never drive the physical thumbsticks");
    frame.hands[0].valid=0;
    tick();
    require(!host.values[handX] && !host.values[handY] && host.values[handTurn]==-.8f,"lost left suppressed right");
    frame.hands[0].valid=0x03ffffff;
    tick();
    require(!host.values[handY],"tracking recovery restarted movement");
    frame.flags|=hands::gaze_valid;
    move.active=turn.active=0;
    tick(20,1);
    require(!host.values[handTurn] && !host.values[turnX] && !host.values[turnY],"turn remained active");
    for (int i=0;i<5;++i) tick();
    const auto presses=host.presses[clickR];
    pinchR=1;
    tick(10);
    pinchR=0;
    tick(10);
    require(!host.values[clickR],"short switch click came too early");
    tick(30);
    require(host.values[clickR],"short switch click lost");
    tick(30);
    require(!host.values[clickR] && host.presses[clickR]==presses+1,"short switch click repeated");
    pinchL=routes::Index;
    for (int i=0;i<4;++i) tick();
    require(host.values[clickL],"left drag before tracking loss");
    frame.hands[0].valid=0;
    tick();
    require(!host.values[clickL] && host.poses[1].poseIsValid && host.offsets[aimL].m[0][3]==.25f,
            "lost palm must release at the last pointer");
    tick();
    require(!host.poses[1].poseIsValid,"stale palm retained after mouse-up");
    frame.hands[0].valid=0x03ffffff;
    tick();
    require(!host.values[clickL],"reacquired closed hand clicked");
    pinchL=0;
    while (now<start) tick();
    require(!host.values[lockL] && !host.values[xL] && !host.values[yL] && !host.values[stepL],"left scroll did not release");

    // Both controllers sit well outside the grip radius. Only their physical
    // triggers can initiate pickup, and separation takes 100 ms from release.
    auto physical=lighthouse::FusionSelection::palm(&frame.hands[0]);
    physical.vecPosition[0]=2;
    for (auto id:{left.id,right.id}) backend.server->TrackedDevicePoseUpdated(id,physical,sizeof(physical));
    frame.hands[1].valid=0;
    require(tick(1)==0x0201 && !host.values[optical] && !host.values[held],
            "fallback to unattended controller reported a pickup");
    require(!host.beams.at(22).m[2][2],"occlusion must not light the unattended controller");
    frame.hands[1].valid=0x03ffffff;
    const auto beforeR=host.presses[claimR];
    right.input->UpdateScalarComponent(right.trigger,.9f,0);
    require(tick(10)==0x0201 && host.values[right.trigger]==.9f &&
            host.presses[claimR]>beforeR && host.offsets[aimR].m[2][3]==.020f,"right Index takeover");
    require(host.beams.at(22).m[2][3]==.020f && !host.beams.at(21).m[2][2],"right beam only");
    right.input->UpdateScalarComponent(right.trigger,0,0);
    require(!host.values[optical] && host.values[held],"physical pickup did not reach application");
    const auto beforeL=host.presses[claimL];
    left.input->UpdateScalarComponent(left.trigger,.9f,0);
    require(tick(10)==0x0202 && host.values[left.trigger]==.9f &&
            host.presses[claimL]>beforeL && host.offsets[aimL].m[2][3]==.020f,"left Index takeover");
    require(host.beams.at(21).m[2][3]==.020f && !host.beams.at(22).m[2][2],"left beam only");
    left.input->UpdateScalarComponent(left.trigger,0,0);
    tick(10);
    tick(60);
    const auto rightClaims=host.presses[claimR];
    require(tick(30)==0x0102 && host.presses[claimR]==rightClaims,
            "putting down the inactive Index stole the laser");
    require(tick(10)==0x0101 && host.presses[claimR]==rightClaims && host.offsets[aimL].m[0][3]==.25f &&
            host.values[claimL] && !host.values[claimR],"active Index did not return to same-side gaze");
    require(!host.beams.at(21).m[2][2] && !host.beams.at(22).m[2][2],"beam remained on gaze handoff");
    // First pinch during release used to disappear before the 100 ms
    // debounce expired. Only accept it after a neutral separated sample.
    const auto priorLeftClicks=host.presses[clickL];
    left.input->UpdateScalarComponent(left.trigger,.9f,0);
    require(tick(2)==0x0102,"second left Index takeover");
    left.input->UpdateScalarComponent(left.trigger,0,0);
    require(tick(2)==0x0102,"neutral sample skipped release debounce");
    pinchL=1;
    require(tick(2)==0x0101 && !host.values[clickL],"first pinch used the previous Index tip");
    tick(40);
    require(host.values[clickL] && host.presses[clickL]==priorLeftClicks+1,
            "first left pinch during Index release was lost");
    tick(2);
    require(host.presses[clickL]==priorLeftClicks+1,"handoff repeated first pinch");
    require(host.values[optical] && !host.values[held] && host.values[rawL],"return to optical input");
    proxy.Cleanup();
}

void exercise() {
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT",L"LHR-01234567");
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT",L"LHR-01234567");
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT_PROFILE",nullptr);
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT_PROFILE",L"unregistered");
    require(!controllers::requested().mask,"missing or unknown profile guessed a controller");
    SetEnvironmentVariableW(L"PSVRP_FUSION_LEFT_PROFILE",L"index");
    require(controllers::requested().mask==1,"unknown profile affected other hand");
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT_PROFILE",L"index");
    require(!controllers::requested().mask,"ambiguous serial");
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT",L"LHR-89ABCDEG");
    require(controllers::requested().mask==1,"invalid profile serial");
    SetEnvironmentVariableW(L"PSVRP_FUSION_RIGHT",L"LHR-89ABCDEF");
    require(controllers::requested().mask==3,"valid profile pair");
    SetEnvironmentVariableW(L"PSVRP_FUSION_ROUTES",L"1");
    SetEnvironmentVariableW(L"PSVRP_LIGHTHOUSE_SESSION",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_PROBE",L"1");
    SetEnvironmentVariableW(L"PSVRP_ALIGNMENT_APPLY",L"1");
    Server host;
    Backend backend;
    lighthouse::Bridge proxy;
    alignment::Writer hmd;
    require(hmd.open(true),"hmd map");
    const auto name=L"Local\\PSVRP_Test_Fusion_Routes_"+std::to_wstring(GetCurrentProcessId());
    HANDLE map=CreateFileMappingW(INVALID_HANDLE_VALUE,nullptr,PAGE_READWRITE,0,sizeof(routes::Snapshot),name.c_str());
    require(map && GetLastError()!=ERROR_ALREADY_EXISTS,"layout map");
    auto* route=static_cast<routes::Snapshot*>(MapViewOfFile(map,FILE_MAP_WRITE,0,0,sizeof(routes::Snapshot)));
    require(route!=nullptr,"route view");
    *route={0,routes::magic,1,sizeof(routes::Snapshot),1};
    route->pose_id=1;
    route->slots[0]={"psvrp_swipe_up",routes::Left,routes::Button,0,1,{1}};
    require(!proxy.init(&host,&backend,name.c_str()),"init");
    alignment::Reader reader;
    require(reader.open(GetCurrentProcessId()),"observer");
    require(proxy.pulse(nullptr,nullptr,0,fusion::query)==3 && host.ids.size()==3 && host.partial==2,"role count");
    require(host.strings[{22,Prop_ControllerType_String}]=="knuckles" &&
            host.strings[{22,Prop_ModelNumber_String}]=="Knuckles Right" &&
            host.strings[{22,Prop_RegisteredDeviceType_String}]=="valve/index_controllerLHR-89ABCDEF" &&
            host.strings[{22,Prop_RenderModelName_String}]=="{psvrp_pro}/rendermodels/psvrp_index_right",
            "persistent identity before the physical controller powers on");
    require(host.devices[3]==&backend.tracker && backend.left.id==1 && !backend.right.starts,"other device");
    require(host.strings[{21,Prop_InputProfilePath_String}]=="{psvrp_pro}/input/fusion_profile.json" &&
            host.strings[{21,Prop_ManufacturerName_String}]=="real device","property isolation");
    auto now=GetTickCount64();
    hands::Snapshot frame{};
    frame.pose_id=1; frame.tick_ms=now;
    for (auto& hand:frame.hands) {
        hand.valid=0x03ffffff;
        for (auto& j:hand.joints) { j.qw=1; j.x=.5f; }
    }
    require(proxy.pulse(&frame,route,now,1)==0x0101,"two optical sources");
    const auto swipe=host.components.at({21,"/input/psvrp_swipe_up/click"});
    require(host.values[swipe]==1 && host.poses[1].vecPosition[0]==.5 && host.poses[2].poseIsValid,"optical first");
    require(reader.fused(2) && !reader.physical(2) && !reader.published(2),"phantom calibration device");
    auto& r=backend.right;
    require(backend.server->TrackedDeviceAdded("LHR-89ABCDEF",TrackedDeviceClass_Controller,&r) &&
            r.starts==1 && r.id==2 && host.devices[2]->GetComponent("test")==&r,"late Index attach");
    auto hand=lighthouse::FusionSelection::palm(&frame.hands[0]);
    hand.vecPosition[0]=2;
    for (auto slot:{1u,2u,3u}) backend.server->TrackedDevicePoseUpdated(slot,hand,sizeof(hand));
    require(host.poses[3].vecPosition[0]==2 && host.poses[2].vecPosition[0]==.5,"tracker passthrough");
    require(reader.read(1)->body[0]==2 && !reader.selected(1) && reader.physical(1),"optical corrupted raw");
    const auto permitName=L"Local\\PSVRP_Pro_AlignPermit_1_"+std::to_wstring(GetCurrentProcessId());
    HANDLE permit=CreateEventW(nullptr,TRUE,TRUE,permitName.c_str());
    require(permit && GetLastError()!=ERROR_ALREADY_EXISTS,"permit");
    alignment::Sender sender;
    sender.connect(GetCurrentProcessId());
    const alignment::Matrix outside{{{0,0,1,.25},{0,1,0,.5},{-1,0,0,.75}}};
    sender.monitor(0,outside);
    proxy.RunFrame();
    proxy.pulse(&frame,route,now,1);
    const auto optical=host.devices[2]->GetPose();
    const auto restored=alignment::worldPose(optical,outside,alignment::rotation(outside));
    require(host.poses[2].vecWorldFromDriverTranslation[0]==.75 && restored.vecPosition[0]==.5 &&
            std::abs(restored.qWorldFromDriverRotation.w-1)<1e-10 &&
            restored.vecWorldFromDriverTranslation[0]==0 && restored.vecWorldFromDriverTranslation[2]==0,
            "external hook displaced optical palm");
    sender.monitor(0,alignment::identity);
    proxy.RunFrame();
    proxy.pulse(&frame,route,now,1);
    // A visual survey begins while optical tracking still owns both slots.
    // There is no room correction, button press or simulated pickup yet.
    sender.pinPhysical(2);
    require(!sender.confirmedPin(),"pin confirmed before publication");
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    const auto token=sender.confirmedPin();
    require(token && (token&63)==2 && reader.selected(2) && !reader.selected(1) &&
            host.poses[2].vecPosition[0]==2 && host.poses[1].vecPosition[0]==.5 &&
            !host.values[r.button] && host.values[swipe]==1,"manual selection changed the wrong hand or input");
    sender.pinPhysical(2);
    require(sender.confirmedPin()==token && proxy.pulse(&frame,route,now,0)==0x0201,
            "manual poll renewed as a different source or yielded to optical tracking");
    auto lost=hand;
    lost.poseIsValid=false;
    backend.server->TrackedDevicePoseUpdated(2,lost,sizeof(lost));
    require(!sender.confirmedPin() && !reader.selected(2) && host.poses[2].vecPosition[0]==.5,
            "invalid controller pose retained manual selection");
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    require(!reader.selected(2),"stale request pinned a reacquired pose");
    sender.pinPhysical(2);
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    require(sender.confirmedPin() && sender.confirmedPin()!=token,"reacquisition reused an old confirmation");
    auto offset=alignment::identity;
    offset[0][3]=.25;
    sender.submit((1ull<<1)|(1ull<<2),offset);
    proxy.RunFrame();
    for (auto slot:{1u,2u}) backend.server->TrackedDevicePoseUpdated(slot,hand,sizeof(hand));
    require(sender.confirmedPin() && host.poses[2].vecWorldFromDriverTranslation[0]==.25 &&
            reader.read(2)->world[0]==0,"apply dropped pin or modified upstream pose");
    sender.pinPhysical(0);
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    require(!sender.confirmedPin() && !reader.selected(2) && host.poses[2].vecPosition[0]==.5 &&
            sender.accepted(),"manual exit interrupted alignment or left the hand pinned");
    r.input->UpdateBooleanComponent(r.button,true,0);
    require(reader.selected(2) && host.values[r.button]==1 && host.poses[2].vecPosition[0]==2 &&
            host.poses[1].vecPosition[0]==.5 && host.values[swipe]==1,"pickup");
    require(host.poses[1].vecWorldFromDriverTranslation[0]==0 &&
            host.poses[2].vecWorldFromDriverTranslation[0]==.25 && reader.read(2)->world[0]==0,
            "correction must affect only the physical output and never the optical or raw poses");
    const auto aim=host.components.at({22,"/pose/psvrp_gaze"});
    require(host.offsets[aim].m[2][3]==.020f && host.strings[{22,Prop_RenderModelName_String}].ends_with("1_0_right"),
            "physical tip or model");
    for (auto* d:{&backend.left,&r}) {
        VREvent_t e{};
        e.eventType=VREvent_Input_HapticVibration;
        e.trackedDeviceIndex=d->id;
        e.data.hapticVibration.componentHandle=d->haptic;
        host.events.push_back(e);
    }
    VREvent_t rumble{};
    require(backend.server->PollNextEvent(&rumble,sizeof(rumble)) && rumble.trackedDeviceIndex==2 && host.events.empty(),
            "haptic to optical hand");
    frame.pose_id=route->pose_id=2;
    require(proxy.pulse(&frame,route,now+110,0)==0x0201,"live sources");
    require(host.poses[2].vecPosition[0]==2,"dropped held button");
    auto off=hand;
    off.deviceIsConnected=off.poseIsValid=false;
    backend.server->TrackedDevicePoseUpdated(2,off,sizeof(off));
    require(host.values[r.button]==0 && host.poses[2].deviceIsConnected && host.poses[2].vecPosition[0]==.5 &&
            !reader.physical(2) && !reader.selected(2) && !host.offsets[aim].m[2][3],"power off");
    require(proxy.pulse(nullptr,nullptr,now+111,0)==0x0302,"disconnected right hand");
    require(!host.poses[2].poseIsValid && host.poses[2].deviceIsConnected && !host.values[swipe],"source loss");
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    require(host.poses[2].poseIsValid && !host.values[r.button] && r.starts==1,"reconnect");
    r.input->UpdateBooleanComponent(r.button,true,0);
    const auto stale=GetTickCount64()+510;
    frame.tick_ms=stale;
    frame.pose_id=route->pose_id=3;
    require(proxy.pulse(&frame,route,stale,0)==0x0101 && !host.values[r.button] && !reader.physical(2),
            "missing disconnect pinned a physical button");
    // The palm is at .5. The real controller is at 2 + .25 locally, then
    // the external hook subtracts 1.75. No press is needed to pick it up.
    auto external=alignment::identity;
    external[0][3]=-1.75;
    sender.monitor(0,external);
    proxy.RunFrame();
    frame.tick_ms=GetTickCount64();
    frame.pose_id=route->pose_id=4;
    proxy.pulse(&frame,route,frame.tick_ms,0);
    backend.server->TrackedDevicePoseUpdated(2,hand,sizeof(hand));
    proxy.pulse(&frame,route,frame.tick_ms+60,0);
    require(reader.selected(2) && host.poses[2].vecWorldFromDriverTranslation[0]==.25 &&
            !host.values[r.button],"pickup ignored total or applied external twice");
    r.input->UpdateBooleanComponent(r.button,true,0);
    r.input->UpdateBooleanComponent(r.button,false,0);
    proxy.pulse(&frame,route,frame.tick_ms+125,0);
    require(reader.selected(2),"button release lost aligned grip");
    host.devices[1]->Deactivate();
    sender.reset();
    CloseHandle(permit);
    proxy.Cleanup();
    require(backend.left.stops==1 && !r.stops,"backend accessed after destruction");
    dualLaser(name.c_str(),*route);
    UnmapViewOfFile(route);
    CloseHandle(map);
}
}
int main() try {
    learnControllers(false);
    learnControllers(true);
    learnControllers(true,true);
    learningUnavailable();
    focusTransitions();
    exercise();
    std::puts("PASS Index fusion integration: stable roles, input, origins, hotplug, Dashboard, haptics, raw alignment");
    return 0;
} catch (const std::exception& e) {
    std::fprintf(stderr,"Index fusion runtime: %s\n",e.what());
    return 1;
}
